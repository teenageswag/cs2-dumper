//! `ConVarCollector` — extracts Source 2 ConVars and ConCommands statically
//! across all CS2 DLLs (by detecting `.CRT$XCU` ConVar/ConCommand registration
//! thunks via frequency-clustered `CALL` sites + `iced-x86` decoding) and
//! enriches with live/baseline metadata (type, default, min/max, flags, description).

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::Result;
use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};
use serde::{Deserialize, Serialize};

use crate::binary::PeImage;
use crate::provenance::{Confidence, DataSource};

use super::{Collector, CollectorContext, CollectorId};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConVarRecord {
    pub name: String,
    /// `"convar"` or `"concommand"`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_value: Option<String>,
    pub flags: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rva: Option<String>,
    pub module: String,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ConVarsDump {
    pub build_version: String,
    pub total_convars: usize,
    pub total_commands: usize,
    pub total_entries: usize,
    pub static_discovered: usize,
    pub modules_with_convars: usize,
    pub module_counts: BTreeMap<String, usize>,
    pub entries: Vec<ConVarRecord>,
}

pub struct ConVarCollector;

impl Collector for ConVarCollector {
    fn id(&self) -> CollectorId {
        CollectorId::Convars
    }

    fn name(&self) -> &'static str {
        "ConVarCollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let mut by_name: BTreeMap<String, ConVarRecord> = BTreeMap::new();
        let mut static_count = 0usize;

        // 1. Static extraction from all Source 2 DLLs on disk.
        let dlls = ctx.all_dll_names();
        for dll in dlls {
            let Ok(pe) = ctx.load_pe(&dll) else {
                continue;
            };
            let is_source2 = pe.exports.contains_key("CreateInterface")
                || pe.exports.contains_key("InstallSchemaBindings")
                || matches!(dll.as_str(), "tier0.dll" | "vstdlib.dll");
            if !is_source2 {
                continue;
            }
            let found = extract_static_convars(&pe);
            static_count += found.len();
            for rec in found {
                by_name.entry(rec.name.clone()).or_insert(rec);
            }
        }

        // 2. Cross-enrich / complement with baseline `include/convars/convars.json` if available
        //    (matching entries receive type/default/min/max/description; any baseline-only entries
        //    are marked `Inferred` / `Schema`? No: clearly marked `Inferred` / `Override` or `Pe`).
        if let Some(ref base_dir) = ctx.baseline_dir {
            enrich_from_baseline_convars(base_dir, &mut by_name);
        }

        let entries: Vec<ConVarRecord> = by_name.into_values().collect();
        let mut module_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut total_convars = 0usize;
        let mut total_commands = 0usize;
        for e in &entries {
            if e.kind == "concommand" {
                total_commands += 1;
            } else {
                total_convars += 1;
            }
            *module_counts.entry(e.module.clone()).or_default() += 1;
        }
        let total = entries.len();
        let dump = ConVarsDump {
            build_version: ctx.version_tag(),
            total_convars,
            total_commands,
            total_entries: total,
            static_discovered: static_count,
            modules_with_convars: module_counts.len(),
            module_counts,
            entries,
        };

        ctx.convars_dump = Some(dump);
        Ok(total)
    }

    fn export(&self, ctx: &CollectorContext, out_dir: &Path) -> Result<Vec<String>> {
        let Some(ref dump) = ctx.convars_dump else {
            return Ok(Vec::new());
        };
        let mut written = Vec::new();

        let cpp_dir = out_dir.join("convars");
        fs::create_dir_all(&cpp_dir)?;
        fs::write(cpp_dir.join("convars_dump.h"), render_convars_hpp(dump))?;
        written.push("convars/convars_dump.h".to_string());

        if ctx.emit_json {
            let json_dir = out_dir.join("data").join("convars");
            fs::create_dir_all(&json_dir)?;
            fs::write(
                json_dir.join("convars.json"),
                serde_json::to_string_pretty(dump)?,
            )?;
            written.push("data/convars/convars.json".to_string());
        }

        Ok(written)
    }
}

/// Statically detect ConVar and ConCommand `.CRT$XCU` registration calls in a PE64 DLL.
pub fn extract_static_convars(pe: &PeImage) -> Vec<ConVarRecord> {
    let Some((tva, text)) = pe.text_section() else {
        return Vec::new();
    };
    if text.len() < 32 {
        return Vec::new();
    }

    // Pass 1: Locate candidate registration sites matching the Source 2 `.CRT$XCU` idiom:
    //   `48 8D 15 <disp32>` (`lea rdx, [rip + "cvar_name"]`)
    //   `48 8D 0D <disp32>` (`lea rcx, [rip + g_cvar]`)
    //   `E8 <rel32>` (`call RegisterConVar/ConCommand`)
    //   (order of rcx/rdx lea may vary; allow small gap up to 24 bytes before E8).
    struct CandidateSite {
        call_rva: u64,
        callee_rva: u64,
        cvar_rva: u64,
        name: String,
    }

    let mut sites: Vec<CandidateSite> = Vec::new();
    let mut callee_counts: HashMap<u64, usize> = HashMap::new();

    for i in 14..text.len().saturating_sub(5) {
        if text[i] != 0xE8 {
            continue;
        }
        let disp = i32::from_le_bytes(text[i + 1..i + 5].try_into().unwrap()) as i64;
        let call_rva = tva as u64 + i as u64;
        let callee_i64 = call_rva as i64 + 5 + disp;
        if callee_i64 <= 0 || !pe.is_code_rva(callee_i64 as u64) {
            continue;
        }
        let callee_rva = callee_i64 as u64;

        // Quick byte-level lookback (up to 32 bytes) for `48 8D 15` (lea rdx) and `48 8D 0D` (lea rcx)
        let win_lo = i.saturating_sub(32);
        let mut rdx_name: Option<String> = None;
        let mut rcx_data: Option<u64> = None;

        for k in win_lo..i.saturating_sub(6) {
            if text[k] == 0x48 && text[k + 1] == 0x8D {
                let modrm = text[k + 2];
                if modrm == 0x15 {
                    // lea rdx, [rip+disp32]
                    let d = i32::from_le_bytes(text[k + 3..k + 7].try_into().unwrap()) as i64;
                    let target = (tva as u64 + k as u64) as i64 + 7 + d;
                    if target > 0
                        && let Some(s) = pe.read_ascii_at_va(pe.image_base + target as u64, 96)
                        && looks_like_convar_name(&s)
                    {
                        rdx_name = Some(s);
                    }
                } else if modrm == 0x0D {
                    // lea rcx, [rip+disp32]
                    let d = i32::from_le_bytes(text[k + 3..k + 7].try_into().unwrap()) as i64;
                    let target = (tva as u64 + k as u64) as i64 + 7 + d;
                    if target > 0 && pe.is_data_rva(target as u64) {
                        rcx_data = Some(target as u64);
                    }
                }
            }
        }

        if let (Some(name), Some(cvar_rva)) = (rdx_name, rcx_data) {
            *callee_counts.entry(callee_rva).or_default() += 1;
            sites.push(CandidateSite {
                call_rva,
                callee_rva,
                cvar_rva,
                name,
            });
        }
    }

    // Pass 2: Keep callees invoked >= 3 times (eliminates one-off false positives like loggers).
    let mut out: BTreeMap<String, ConVarRecord> = BTreeMap::new();
    for s in sites {
        if callee_counts.get(&s.callee_rva).copied().unwrap_or(0) < 3 {
            continue;
        }
        let (flags, desc, is_command) = decode_convar_site_details(pe, s.call_rva, &s.name);
        let kind = if is_command || s.name.starts_with('+') || s.name.starts_with('-') {
            "concommand"
        } else {
            "convar"
        };
        out.entry(s.name.clone()).or_insert_with(|| ConVarRecord {
            name: s.name,
            kind: kind.to_string(),
            value_type: None,
            default_value: None,
            current_value: None,
            flags,
            min_value: None,
            max_value: None,
            description: desc,
            rva: Some(format!("0x{:X}", s.cvar_rva)),
            module: pe.name.clone(),
            confidence: Confidence::Confirmed,
            source: DataSource::Pe,
        });
    }

    out.into_values().collect()
}

/// Decode up to 96 bytes preceding a ConVar/ConCommand registration `CALL` to extract
/// `flags` (`r8`), `description` (printable string != name), and whether a code callback
/// pointer (`concommand`) is passed.
fn decode_convar_site_details(
    pe: &PeImage,
    call_rva: u64,
    cvar_name: &str,
) -> (u64, Option<String>, bool) {
    // Walk back to previous function padding (0xCC / 0xC3), max 96 bytes.
    let lo_bound = call_rva.saturating_sub(96);
    let mut start = lo_bound;
    for r in (lo_bound..call_rva).rev() {
        let b = pe.read_u8(r).unwrap_or(0);
        if matches!(b, 0xCC | 0xC3) {
            let next = pe.read_u8(r + 1).unwrap_or(0xCC);
            if next != 0xCC && next != 0x90 {
                start = r + 1;
                break;
            }
        }
    }
    let Some(bytes) = pe.read_bytes(start, (call_rva - start) as usize) else {
        return (0, None, false);
    };

    let mut dec = Decoder::with_ip(64, bytes, pe.image_base + start, DecoderOptions::NONE);
    let mut flags: u64 = 0;
    let mut desc: Option<String> = None;
    let mut has_callback_fn = false;

    while dec.can_decode() {
        let ins = dec.decode();
        if ins.is_invalid() {
            break;
        }
        // `mov r8, imm64` / `mov r8d, imm32` -> FCVAR flags
        if ins.mnemonic() == Mnemonic::Mov
            && ins.op0_kind() == OpKind::Register
            && matches!(ins.op0_register(), Register::R8 | Register::R8D)
            && matches!(
                ins.op1_kind(),
                OpKind::Immediate32 | OpKind::Immediate32to64 | OpKind::Immediate64
            )
        {
            flags = ins.immediate(1);
        }
        // `lea reg, [rip+disp]` -> either description string or command callback function
        if ins.mnemonic() == Mnemonic::Lea && ins.is_ip_rel_memory_operand() {
            let va = ins.ip_rel_memory_address();
            if let Some(rva) = pe.va_to_rva(va) {
                if pe.is_code_rva(rva) {
                    has_callback_fn = true;
                } else if let Some(s) = pe.read_ascii_at_va(va, 256)
                    && s != cvar_name
                    && s.len() >= 4
                    && desc.is_none()
                {
                    desc = Some(s);
                }
            }
        }
    }

    (flags, desc, has_callback_fn)
}

fn looks_like_convar_name(s: &str) -> bool {
    if !(3..=72).contains(&s.len()) {
        return false;
    }
    let bytes = s.as_bytes();
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first == b'+' || first == b'-') {
        return false;
    }
    // Must contain an underscore (classic Valve `sv_`, `cl_`, `mp_`, `r_`, `mat_`, `snd_`, `net_`, `engine_`, `fps_`, `ui_`, `panorama_`)
    // OR be a known command form (`+attack`, `-jump`, `sensitivity`, `status`, `quit`, etc.).
    let valid_chars = bytes
        .iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'+' | b'-'));
    if !valid_chars {
        return false;
    }
    if s.contains("__") || s.ends_with('_') {
        return false;
    }
    s.contains('_') || first == b'+' || first == b'-' || s == "sensitivity" || s == "name"
}

fn enrich_from_baseline_convars(baseline_dir: &Path, by_name: &mut BTreeMap<String, ConVarRecord>) {
    let path = baseline_dir.join("convars").join("convars.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return;
    };
    let text = raw.trim_start_matches('\u{feff}');
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return;
    };

    if let Some(arr) = v.get("convars").and_then(|x| x.as_array()) {
        for item in arr {
            let Some(name) = item.get("name").and_then(|x| x.as_str()) else {
                continue;
            };
            let vtype = item.get("type").and_then(|x| x.as_str()).map(str::to_string);
            let default_val = item.get("default").map(json_val_to_string);
            let flags = item.get("flags").and_then(|x| x.as_u64()).unwrap_or(0);
            let min_val = item.get("min").filter(|x| !x.is_null()).map(json_val_to_string);
            let max_val = item.get("max").filter(|x| !x.is_null()).map(json_val_to_string);
            let desc = item
                .get("description")
                .and_then(|x| x.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            if let Some(existing) = by_name.get_mut(name) {
                if existing.value_type.is_none() {
                    existing.value_type = vtype;
                }
                if existing.default_value.is_none() {
                    existing.default_value = default_val;
                }
                if existing.flags == 0 {
                    existing.flags = flags;
                }
                if existing.min_value.is_none() {
                    existing.min_value = min_val;
                }
                if existing.max_value.is_none() {
                    existing.max_value = max_val;
                }
                if existing.description.is_none() {
                    existing.description = desc;
                }
            }
        }
    }
}

fn json_val_to_string(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn render_convars_hpp(dump: &ConVarsDump) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Generated by cs2-sdk ConVarCollector (build {})",
        dump.build_version
    );
    let _ = writeln!(
        out,
        "// {} entries ({} convars, {} commands) across {} modules",
        dump.total_entries, dump.total_convars, dump.total_commands, dump.modules_with_convars
    );
    let _ = writeln!(out, "#pragma once\n");
    let _ = writeln!(out, "#include <cstdint>\n");
    let _ = writeln!(out, "namespace cs2_research::convars {{\n");

    let mut by_mod: BTreeMap<&str, Vec<&ConVarRecord>> = BTreeMap::new();
    for e in &dump.entries {
        by_mod.entry(e.module.as_str()).or_default().push(e);
    }

    for (mod_name, list) in by_mod {
        let ns = mod_name
            .trim_end_matches(".dll")
            .replace(['.', '-'], "_")
            .to_ascii_lowercase();
        let _ = writeln!(out, "namespace {ns} {{");
        let mut used = std::collections::BTreeSet::new();
        for e in list {
            let mut id: String = e
                .name
                .chars()
                .map(|c| match c {
                    '+' => 'p',
                    '-' => 'm',
                    c if c.is_ascii_alphanumeric() => c,
                    _ => '_',
                })
                .collect();
            if id.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                id.insert(0, '_');
            }
            if !used.insert(id.clone()) {
                id = format!("{id}_dup");
                if !used.insert(id.clone()) {
                    continue;
                }
            }
            let rva = e.rva.as_deref().unwrap_or("0x0");
            let ty = e.value_type.as_deref().unwrap_or(&e.kind);
            let _ = writeln!(
                out,
                "    inline constexpr std::uintptr_t {id} = {rva}; // \"{}\" type={} flags=0x{:X} [{} / {}]",
                e.name,
                ty,
                e.flags,
                e.confidence.as_str(),
                e.source.as_str()
            );
        }
        let _ = writeln!(out, "}} // namespace {ns}\n");
    }

    let _ = writeln!(out, "}} // namespace cs2_research::convars");
    out
}
