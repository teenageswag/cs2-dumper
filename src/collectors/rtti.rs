//! `RTTICollector` — full MSVC x64 RTTI discovery across Source 2 DLLs.
//!
//! Scans every Source 2 DLL's `.rdata` for valid `RTTICompleteObjectLocator`
//! structures (`signature == 1 && self_rva == col_rva`), decodes:
//! - `TypeDescriptor` (with namespace & template demangling)
//! - `RTTIClassHierarchyDescriptor` (MI/VI flags, base class array)
//! - `RTTIBaseClassDescriptor` (`num_contained_bases`, `mdisp`, `pdisp`, `vdisp`)
//! - Primary (`offset == 0`) and secondary (`offset > 0`) vtables and virtual
//!   method counts
//! - Exact direct base class reconstruction from pre-order `num_contained_bases`

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::binary::PeImage;
use crate::provenance::{Confidence, DataSource};

use super::{Collector, CollectorContext, CollectorId};

const MAX_VTABLE_METHODS: usize = 320;
const MAX_BASE_CLASSES: usize = 128;

/// Third-party / non-Source-2 runtime DLL prefixes skipped during full RTTI scan
/// unless they export `CreateInterface` or `InstallSchemaBindings`.
const SKIP_THIRDPARTY_PREFIXES: &[&str] = &[
    "qt5",
    "qtadvanceddocking",
    "libav",
    "libsw",
    "libfbx",
    "libfontconfig",
    "libfreetype",
    "libglib",
    "libgmodule",
    "libgobject",
    "libgthread",
    "libmpg123",
    "libpango",
    "openimagedenoise",
    "v8",
    "tbb",
    "sycl",
    "pi_level_zero",
    "pi_win_proxy",
    "cairo",
    "embree3",
    "sdl3",
    "d3dcompiler",
    "dbghelp",
    "symsrv",
    "amd_ags",
    "ati_compress",
    "bc7e",
    "ispc_texcomp",
    "gfsdk_aftermath",
    "phonon",
    "steam_api64",
    "steamnetworkingsockets",
    "gameoverlayrenderer64",
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RttiBaseClass {
    pub name: String,
    pub mangled: String,
    /// Byte offset of this base subobject inside the derived class (`mdisp`).
    pub offset: i32,
    /// Virtual base table displacement (`-1` for non-virtual inheritance).
    pub pdisp: i32,
    pub vdisp: i32,
    pub num_contained_bases: u32,
    /// `true` when this is an immediate (direct) parent of the class.
    pub is_direct: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RttiVTable {
    /// RVA of the vftable (`vftable[0]`).
    pub vtable_rva: String,
    #[serde(skip)]
    pub vtable_rva_num: u64,
    pub col_rva: String,
    /// Offset of this vftable inside the complete object (`0` = primary, `>0` = secondary MI).
    pub offset: u32,
    pub cd_offset: u32,
    pub method_count: usize,
    pub method_rvas: Vec<String>,
    #[serde(skip)]
    pub method_rva_nums: Vec<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RttiClass {
    pub name: String,
    pub mangled: String,
    pub kind: String, // "class" | "struct" | "enum" | "unknown"
    pub module: String,
    pub subsystem: String,
    pub multiple_inheritance: bool,
    pub virtual_inheritance: bool,
    pub direct_bases: Vec<String>,
    pub bases: Vec<RttiBaseClass>,
    pub primary_vtable_rva: Option<String>,
    #[serde(skip)]
    pub primary_vtable_rva_num: Option<u64>,
    pub vtables: Vec<RttiVTable>,
    pub total_virtual_methods: usize,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RttiDump {
    pub build_version: String,
    pub total_modules_scanned: usize,
    pub total_classes: usize,
    pub total_vtables: usize,
    pub total_virtual_methods: usize,
    pub subsystem_counts: BTreeMap<String, usize>,
    pub module_counts: BTreeMap<String, usize>,
    /// Keyed by module name (sorted).
    #[serde(skip)]
    pub by_module: BTreeMap<String, Vec<RttiClass>>,
}

pub struct RTTICollector;

impl Collector for RTTICollector {
    fn id(&self) -> CollectorId {
        CollectorId::Rtti
    }

    fn name(&self) -> &'static str {
        "RTTICollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let mut dump = RttiDump {
            build_version: ctx.version_tag(),
            ..Default::default()
        };

        let dlls = ctx.all_dll_names();
        for dll in dlls {
            if is_skipped_thirdparty(&dll) {
                continue;
            }
            let Ok(pe) = ctx.load_pe(&dll) else {
                continue;
            };
            // Only scan Source 2 DLLs (CreateInterface / InstallSchemaBindings / core tier0/vstdlib)
            let is_source2 = pe.exports.contains_key("CreateInterface")
                || pe.exports.contains_key("InstallSchemaBindings")
                || matches!(dll.as_str(), "tier0.dll" | "vstdlib.dll" | "vfx_dx11.dll");
            if !is_source2 {
                continue;
            }

            let classes = scan_pe_rtti(&pe);
            if classes.is_empty() {
                continue;
            }
            dump.total_modules_scanned += 1;
            dump.module_counts.insert(pe.name.clone(), classes.len());
            for c in &classes {
                dump.total_classes += 1;
                dump.total_vtables += c.vtables.len();
                dump.total_virtual_methods += c.total_virtual_methods;
                *dump.subsystem_counts.entry(c.subsystem.clone()).or_default() += 1;
            }
            dump.by_module.insert(pe.name.clone(), classes);
        }

        let total = dump.total_classes;
        ctx.rtti_dump = Some(dump);
        Ok(total)
    }

    fn export(&self, ctx: &CollectorContext, out_dir: &Path) -> Result<Vec<String>> {
        let Some(ref dump) = ctx.rtti_dump else {
            return Ok(Vec::new());
        };
        let mut written = Vec::new();

        // C++ forward-declaration & hierarchy overview header (`rtti/hierarchy.h`)
        let cpp_dir = out_dir.join("rtti");
        fs::create_dir_all(&cpp_dir)?;
        let hpp = render_rtti_hierarchy_hpp(dump);
        fs::write(cpp_dir.join("hierarchy.h"), hpp)?;
        written.push("rtti/hierarchy.h".to_string());

        if ctx.emit_json {
            let json_dir = out_dir.join("data").join("rtti");
            let mod_dir = json_dir.join("modules");
            fs::create_dir_all(&mod_dir)?;

            fs::write(
                json_dir.join("rtti_summary.json"),
                serde_json::to_string_pretty(dump)?,
            )?;
            written.push("data/rtti/rtti_summary.json".to_string());

            for (mod_name, classes) in &dump.by_module {
                let safe = mod_name.replace('.', "_").to_ascii_lowercase();
                let rel = format!("data/rtti/modules/{safe}.json");
                let payload = serde_json::json!({
                    "build_version": dump.build_version,
                    "module": mod_name,
                    "class_count": classes.len(),
                    "classes": classes,
                });
                fs::write(out_dir.join(&rel), serde_json::to_string_pretty(&payload)?)?;
                written.push(rel);
            }
        }

        Ok(written)
    }
}

fn is_skipped_thirdparty(lower_dll: &str) -> bool {
    SKIP_THIRDPARTY_PREFIXES
        .iter()
        .any(|p| lower_dll.starts_with(p))
}

struct RawCol {
    col_rva: u64,
    offset: u32,
    cd_offset: u32,
    mangled: String,
    demangled: String,
    kind: String,
    multiple_inheritance: bool,
    virtual_inheritance: bool,
    bases: Vec<RttiBaseClass>,
}

/// Scan a single mapped [`PeImage`] for all MSVC x64 RTTI COLs, hierarchies, and vtables.
pub fn scan_pe_rtti(pe: &PeImage) -> Vec<RttiClass> {
    let Some((rd_rva, rd_bytes)) = pe.rdata_section() else {
        return Vec::new();
    };
    if rd_bytes.len() < 24 {
        return Vec::new();
    }

    // Pass 1: find every valid x64 RTTICompleteObjectLocator in .rdata (4-byte aligned).
    let mut cols_by_va: BTreeMap<u64, RawCol> = BTreeMap::new();
    let img_len = pe.image.len() as u64;
    let mut off = 0usize;
    while off + 24 <= rd_bytes.len() {
        let sig = u32::from_le_bytes(rd_bytes[off..off + 4].try_into().unwrap());
        if sig == 1 {
            let col_rva = rd_rva as u64 + off as u64;
            let self_rva = u32::from_le_bytes(rd_bytes[off + 20..off + 24].try_into().unwrap()) as u64;
            if self_rva == col_rva {
                let vt_offset = u32::from_le_bytes(rd_bytes[off + 4..off + 8].try_into().unwrap());
                let cd_offset = u32::from_le_bytes(rd_bytes[off + 8..off + 12].try_into().unwrap());
                let td_rva = u32::from_le_bytes(rd_bytes[off + 12..off + 16].try_into().unwrap()) as u64;
                let chd_rva = u32::from_le_bytes(rd_bytes[off + 16..off + 20].try_into().unwrap()) as u64;

                if td_rva > 0
                    && td_rva + 0x14 < img_len
                    && chd_rva > 0
                    && chd_rva + 16 <= img_len
                    && let Some(mangled) = pe.read_cstr(td_rva + 0x10, 512)
                    && mangled.starts_with(".?A")
                {
                    let (kind, demangled) = demangle_msvc_rtti(&mangled);
                    let (mi, vi, bases) = parse_chd(pe, chd_rva);
                    let col_va = pe.image_base + col_rva;
                    cols_by_va.insert(
                        col_va,
                        RawCol {
                            col_rva,
                            offset: vt_offset,
                            cd_offset,
                            mangled,
                            demangled,
                            kind: kind.to_string(),
                            multiple_inheritance: mi,
                            virtual_inheritance: vi,
                            bases,
                        },
                    );
                }
            }
        }
        off += 4;
    }

    if cols_by_va.is_empty() {
        return Vec::new();
    }

    // Pass 2: scan 8-byte aligned slots in .rdata for pointers to COLs -> vftable is at +8.
    let mut classes_by_key: BTreeMap<String, RttiClass> = BTreeMap::new();
    let mut p = 0usize;
    while p + 16 <= rd_bytes.len() {
        let slot_val = u64::from_le_bytes(rd_bytes[p..p + 8].try_into().unwrap());
        if let Some(col) = cols_by_va.get(&slot_val) {
            let vt_rva = rd_rva as u64 + p as u64 + 8;
            let mut method_rva_nums = Vec::new();
            let mut idx = 0usize;
            while idx < MAX_VTABLE_METHODS {
                let entry_rva = vt_rva + (idx as u64) * 8;
                let Some(fn_va) = pe.read_u64(entry_rva) else {
                    break;
                };
                if cols_by_va.contains_key(&fn_va) {
                    break;
                }
                let Some(fn_rva) = pe.va_to_rva(fn_va) else {
                    break;
                };
                if !pe.is_code_rva(fn_rva) {
                    break;
                }
                method_rva_nums.push(fn_rva);
                idx += 1;
            }

            if !method_rva_nums.is_empty() {
                let method_rvas: Vec<String> = method_rva_nums
                    .iter()
                    .map(|r| format!("0x{:X}", r))
                    .collect();
                let vt = RttiVTable {
                    vtable_rva: format!("0x{:X}", vt_rva),
                    vtable_rva_num: vt_rva,
                    col_rva: format!("0x{:X}", col.col_rva),
                    offset: col.offset,
                    cd_offset: col.cd_offset,
                    method_count: method_rva_nums.len(),
                    method_rvas,
                    method_rva_nums,
                };

                let key = col.mangled.clone();
                let entry = classes_by_key.entry(key).or_insert_with(|| {
                    let direct_bases: Vec<String> = col
                        .bases
                        .iter()
                        .filter(|b| b.is_direct)
                        .map(|b| b.name.clone())
                        .collect();
                    let subsystem = classify_subsystem(&pe.name, &col.demangled);
                    RttiClass {
                        name: col.demangled.clone(),
                        mangled: col.mangled.clone(),
                        kind: col.kind.clone(),
                        module: pe.name.clone(),
                        subsystem,
                        multiple_inheritance: col.multiple_inheritance,
                        virtual_inheritance: col.virtual_inheritance,
                        direct_bases,
                        bases: col.bases.clone(),
                        primary_vtable_rva: None,
                        primary_vtable_rva_num: None,
                        vtables: Vec::new(),
                        total_virtual_methods: 0,
                        confidence: Confidence::Confirmed,
                        source: DataSource::Rtti,
                    }
                });

                if vt.offset == 0 && entry.primary_vtable_rva.is_none() {
                    entry.primary_vtable_rva = Some(vt.vtable_rva.clone());
                    entry.primary_vtable_rva_num = Some(vt.vtable_rva_num);
                }
                if !entry.vtables.iter().any(|existing| existing.vtable_rva_num == vt.vtable_rva_num) {
                    entry.vtables.push(vt);
                }
            }
        }
        p += 8;
    }

    // Normalize: sort vtables by (offset, vtable_rva), compute totals, sort classes by (name, mangled).
    let mut out: Vec<RttiClass> = classes_by_key.into_values().collect();
    for c in &mut out {
        c.vtables.sort_by_key(|v| (v.offset, v.vtable_rva_num));
        c.total_virtual_methods = c.vtables.iter().map(|v| v.method_count).sum();
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.mangled.cmp(&b.mangled)));
    out
}

fn parse_chd(pe: &PeImage, chd_rva: u64) -> (bool, bool, Vec<RttiBaseClass>) {
    let Some(sig) = pe.read_u32(chd_rva) else {
        return (false, false, Vec::new());
    };
    if sig != 0 {
        return (false, false, Vec::new());
    }
    let attrs = pe.read_u32(chd_rva + 4).unwrap_or(0);
    let num_bases = pe.read_u32(chd_rva + 8).unwrap_or(0) as usize;
    let bca_rva = pe.read_u32(chd_rva + 12).unwrap_or(0) as u64;
    let mi = (attrs & 1) != 0;
    let vi = (attrs & 2) != 0;

    if num_bases == 0 || num_bases > MAX_BASE_CLASSES || bca_rva == 0 {
        return (mi, vi, Vec::new());
    }

    let mut raw_bases = Vec::with_capacity(num_bases);
    for i in 0..num_bases {
        let Some(bcd_rva) = pe.read_u32(bca_rva + (i as u64) * 4).map(|v| v as u64) else {
            break;
        };
        let Some(td_rva) = pe.read_u32(bcd_rva).map(|v| v as u64) else {
            break;
        };
        let num_contained = pe.read_u32(bcd_rva + 4).unwrap_or(0);
        let mdisp = pe.read_i32(bcd_rva + 8).unwrap_or(0);
        let pdisp = pe.read_i32(bcd_rva + 12).unwrap_or(-1);
        let vdisp = pe.read_i32(bcd_rva + 16).unwrap_or(0);
        let mangled = pe.read_cstr(td_rva + 0x10, 512).unwrap_or_default();
        if mangled.is_empty() {
            continue;
        }
        let (_, name) = demangle_msvc_rtti(&mangled);
        raw_bases.push(RttiBaseClass {
            name,
            mangled,
            offset: mdisp,
            pdisp,
            vdisp,
            num_contained_bases: num_contained,
            is_direct: false,
        });
    }

    // In MSVC pre-order base class array:
    // entry[0] is the class itself (`num_contained_bases = N-1`).
    // Starting at i = 1, entry[i] is a direct base, and its own subtree spans
    // `entry[i].num_contained_bases` subsequent entries, so the next direct base
    // is at `i + 1 + entry[i].num_contained_bases`!
    let mut cursor = 1usize;
    while cursor < raw_bases.len() {
        raw_bases[cursor].is_direct = true;
        let skip = raw_bases[cursor].num_contained_bases as usize;
        cursor = cursor.saturating_add(1).saturating_add(skip);
    }

    // Drop entry[0] (the class itself) from `bases` so `bases` holds strictly ancestors.
    if !raw_bases.is_empty() {
        raw_bases.remove(0);
    }

    (mi, vi, raw_bases)
}

/// Classify a class into its primary Source 2 subsystem for modular exports.
pub fn classify_subsystem(module_name: &str, class_name: &str) -> String {
    let m = module_name.to_ascii_lowercase();
    if m.contains("panorama") || class_name.contains("CUIEngine") || class_name.contains("CUIPanel")
    {
        return "panorama".to_string();
    }
    if m.contains("scenesystem") || class_name.starts_with("CScene") {
        return "scenesystem".to_string();
    }
    if m.contains("rendersystem") || m.contains("vfx_") || class_name.contains("Dx11") {
        return "rendersystemdx11".to_string();
    }
    if m.contains("inputsystem") || class_name.contains("InputSystem") {
        return "inputsystem".to_string();
    }
    if class_name.contains("EntitySystem")
        || class_name.contains("EntityIdentity")
        || class_name.contains("EntityInstance")
    {
        return "entitysystem".to_string();
    }
    if m.contains("resourcesystem") || class_name.contains("ResourceSystem") {
        return "resourcesystem".to_string();
    }
    if m.contains("materialsystem") || class_name.contains("Material") {
        return "materialsystem".to_string();
    }
    if m.contains("animationsystem") || class_name.contains("Anim") {
        return "animationsystem".to_string();
    }
    if m.contains("networksystem") {
        return "networksystem".to_string();
    }
    if m.contains("soundsystem") || m.contains("steamaudio") {
        return "soundsystem".to_string();
    }
    if m.contains("schemasystem") {
        return "schemasystem".to_string();
    }
    if m.contains("particles") {
        return "particles".to_string();
    }
    if m.contains("vphysics2") {
        return "vphysics2".to_string();
    }
    if m.contains("engine2") {
        return "engine2".to_string();
    }
    if m.contains("client") {
        return "client".to_string();
    }
    if m.contains("server") {
        return "server".to_string();
    }
    if m.contains("tier0") {
        return "tier0".to_string();
    }
    if m.contains("localize") {
        return "localize".to_string();
    }
    if m.contains("filesystem") {
        return "filesystem".to_string();
    }
    m.trim_end_matches(".dll").to_string()
}

/// MSVC RTTI type descriptor demangler supporting classes, structs, enums,
/// nested namespaces, and templates (`?$Name@args@`).
pub fn demangle_msvc_rtti(mangled: &str) -> (&'static str, String) {
    let Some(rest) = mangled.strip_prefix(".?A") else {
        return ("unknown", mangled.to_string());
    };
    if rest.len() < 2 {
        return ("unknown", mangled.to_string());
    }
    let kind = match rest.as_bytes()[0] {
        b'V' => "class",
        b'U' => "struct",
        b'W' => "enum",
        _ => return ("unknown", mangled.to_string()),
    };

    let body = &rest[1..];
    // For enum `.?AW4Foo@Bar@@`, strip the underlying-type digit after W.
    let body = if kind == "enum" && body.as_bytes().first().is_some_and(|b| b.is_ascii_digit()) {
        &body[1..]
    } else {
        body
    };

    if let Some(demangled) = demangle_qualified_name(body) {
        (kind, demangled)
    } else {
        (kind, mangled.to_string())
    }
}

fn demangle_qualified_name(s: &str) -> Option<String> {
    let mut pos = 0usize;
    let bytes = s.as_bytes();
    let mut parts: Vec<String> = Vec::new();

    while pos < bytes.len() {
        if bytes[pos] == b'@' {
            // Double `@` terminates the qualified name.
            break;
        }
        if s[pos..].starts_with("?$") {
            let (tpl, next_pos) = parse_template_segment(s, pos + 2)?;
            parts.push(tpl);
            pos = next_pos;
        } else {
            let next_at = s[pos..].find('@')?;
            let seg = &s[pos..pos + next_at];
            if seg.is_empty() {
                break;
            }
            // Anonymous namespace `?A0x...`
            if seg.starts_with("?A0x") {
                parts.push("`anonymous namespace'".to_string());
            } else {
                parts.push(seg.to_string());
            }
            pos += next_at + 1;
        }
    }

    if parts.is_empty() {
        return None;
    }
    parts.reverse();
    Some(parts.join("::"))
}

fn parse_template_segment(s: &str, start: usize) -> Option<(String, usize)> {
    let name_end = s[start..].find('@')? + start;
    let base_name = &s[start..name_end];
    let mut pos = name_end + 1;
    let mut args = Vec::new();

    while pos < s.len() {
        if s.as_bytes()[pos] == b'@' {
            return Some((format!("{}<{}>", base_name, args.join(", ")), pos + 1));
        }
        let (arg, next) = parse_template_arg(s, pos)?;
        args.push(arg);
        pos = next;
    }
    None
}

fn parse_template_arg(s: &str, pos: usize) -> Option<(String, usize)> {
    let rest = &s[pos..];
    // Constant integer template parameter: `$0<encoded>` (e.g. `$0A@` = 0, `$00` = 1)
    if let Some(after) = rest.strip_prefix("$0") {
        if let Some(b) = after.as_bytes().first() {
            if b.is_ascii_digit() {
                return Some((((b - b'0') + 1).to_string(), pos + 3));
            }
            if let Some(end_at) = after.find('@') {
                let digits = &after[..end_at];
                let mut val: u64 = 0;
                for ch in digits.bytes() {
                    if (b'A'..=b'P').contains(&ch) {
                        val = (val << 4) | ((ch - b'A') as u64);
                    }
                }
                return Some((val.to_string(), pos + 2 + end_at + 1));
            }
        }
        return None;
    }
    // Pointer: `PEAV...@@` / `PEBV...@@` / `PEAU...@@` / `PEAX`
    if rest.starts_with("PEA") || rest.starts_with("PEB") {
        let is_const = rest.starts_with("PEB");
        let (inner, next) = parse_template_arg(s, pos + 3)?;
        let formatted = if is_const {
            format!("const {inner}*")
        } else {
            format!("{inner}*")
        };
        return Some((formatted, next));
    }
    // Reference: `AEAV...@@` / `AEBV...@@`
    if rest.starts_with("AEA") || rest.starts_with("AEB") {
        let is_const = rest.starts_with("AEB");
        let (inner, next) = parse_template_arg(s, pos + 3)?;
        let formatted = if is_const {
            format!("const {inner}&")
        } else {
            format!("{inner}&")
        };
        return Some((formatted, next));
    }
    // Class/struct/enum type argument: `V...@@`, `U...@@`, `W4...@@`
    if matches!(rest.as_bytes().first(), Some(b'V' | b'U')) {
        let (name, end) = parse_nested_type_name(s, pos + 1)?;
        return Some((name, end));
    }
    if rest.starts_with("W4") {
        let (name, end) = parse_nested_type_name(s, pos + 2)?;
        return Some((name, end));
    }
    // Primitive MSVC type codes
    if let Some(prim) = rest.as_bytes().first() {
        let ty = match prim {
            b'X' => Some(("void", 1)),
            b'C' => Some(("signed char", 1)),
            b'D' => Some(("char", 1)),
            b'E' => Some(("unsigned char", 1)),
            b'F' => Some(("short", 1)),
            b'G' => Some(("unsigned short", 1)),
            b'H' => Some(("int", 1)),
            b'I' => Some(("unsigned int", 1)),
            b'J' => Some(("long", 1)),
            b'K' => Some(("unsigned long", 1)),
            b'M' => Some(("float", 1)),
            b'N' => Some(("double", 1)),
            b'_' => match rest.as_bytes().get(1) {
                Some(b'N') => Some(("bool", 2)),
                Some(b'J') => Some(("int64_t", 2)),
                Some(b'K') => Some(("uint64_t", 2)),
                Some(b'W') => Some(("wchar_t", 2)),
                _ => None,
            },
            _ => None,
        };
        if let Some((t, len)) = ty {
            return Some((t.to_string(), pos + len));
        }
    }
    None
}

fn parse_nested_type_name(s: &str, start: usize) -> Option<(String, usize)> {
    let mut pos = start;
    let mut parts = Vec::new();
    while pos < s.len() {
        if s.as_bytes()[pos] == b'@' {
            parts.reverse();
            return Some((parts.join("::"), pos + 1));
        }
        if s[pos..].starts_with("?$") {
            let (tpl, next) = parse_template_segment(s, pos + 2)?;
            parts.push(tpl);
            pos = next;
        } else {
            let next_at = s[pos..].find('@')?;
            parts.push(s[pos..pos + next_at].to_string());
            pos += next_at + 1;
        }
    }
    None
}

fn render_rtti_hierarchy_hpp(dump: &RttiDump) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "// Generated by cs2-sdk RTTICollector (build {})", dump.build_version);
    let _ = writeln!(
        out,
        "// {} classes, {} vtables, {} virtual slots across {} modules",
        dump.total_classes,
        dump.total_vtables,
        dump.total_virtual_methods,
        dump.total_modules_scanned
    );
    let _ = writeln!(out, "#pragma once\n");
    let _ = writeln!(out, "#include <cstdint>\n");
    let _ = writeln!(out, "namespace cs2_research::rtti {{\n");

    for (mod_name, classes) in &dump.by_module {
        let ns = mod_name
            .trim_end_matches(".dll")
            .replace(['.', '-'], "_")
            .to_ascii_lowercase();
        let _ = writeln!(out, "namespace {ns} {{");
        let mut emitted = BTreeSet::new();
        for c in classes {
            // Emit clean C++ declarations only for simple non-template, non-anonymous identifiers.
            if c.name.contains('<') || c.name.contains('`') || c.name.contains(':') || c.name.contains(' ') {
                continue;
            }
            if !is_valid_cpp_ident(&c.name) || !emitted.insert(c.name.clone()) {
                continue;
            }
            let vt = c.primary_vtable_rva.as_deref().unwrap_or("none");
            let bases = if c.direct_bases.is_empty() {
                String::new()
            } else {
                format!(" // bases: {}", c.direct_bases.join(", "))
            };
            let _ = writeln!(
                out,
                "    struct {}; // vtable={} methods={} subsystem={}{}",
                c.name, vt, c.total_virtual_methods, c.subsystem, bases
            );
        }
        let _ = writeln!(out, "}} // namespace {ns}\n");
    }

    let _ = writeln!(out, "}} // namespace cs2_research::rtti");
    out
}

pub fn is_valid_cpp_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demangles_classes_namespaces_and_templates() {
        assert_eq!(demangle_msvc_rtti(".?AVCCSPlayerPawn@@"), ("class", "CCSPlayerPawn".into()));
        assert_eq!(demangle_msvc_rtti(".?AUCTextureDx11@@"), ("struct", "CTextureDx11".into()));
        assert_eq!(demangle_msvc_rtti(".?AVCUIPanel@panorama@@"), ("class", "panorama::CUIPanel".into()));
        assert_eq!(
            demangle_msvc_rtti(".?AV?$CTier2AppSystem@VIInputStackSystem@@$0A@@@"),
            ("class", "CTier2AppSystem<IInputStackSystem, 0>".into())
        );
        assert_eq!(
            demangle_msvc_rtti(".?AV?$CUtlVector@PEAVCSceneObject@@H@@"),
            ("class", "CUtlVector<CSceneObject*, int>".into())
        );
    }
}
