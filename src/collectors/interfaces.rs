//! `InterfaceCollector` — discovers all Source 2 `CreateInterface` modules
//! and enumerates registered interfaces both statically (via `InterfaceReg`
//! constructor xref decoding with `iced-x86`) and dynamically (via live
//! `memflow` walk when attached to `cs2.exe`).

use std::collections::{BTreeMap, BTreeSet};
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
pub struct DiscoveredInterface {
    pub module: String,
    pub full_name: String,
    pub base_name: String,
    pub version: Option<String>,
    /// RVA of the `CreateInterface` factory function (`create_fn`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_fn_rva: Option<String>,
    #[serde(skip)]
    pub create_fn_rva_num: Option<u64>,
    /// RVA of the interface singleton (or pointer-to-singleton when `needs_deref` is true).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_rva: Option<String>,
    #[serde(skip)]
    pub instance_rva_num: Option<u64>,
    /// Live virtual address of the interface instance when captured from a running process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_instance_va: Option<String>,
    pub needs_deref: bool,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InterfacesDump {
    pub build_version: String,
    pub total_create_interface_modules: usize,
    pub total_interfaces: usize,
    pub modules_with_create_interface: Vec<String>,
    /// `module_name -> list of DiscoveredInterface` (sorted deterministically).
    pub by_module: BTreeMap<String, Vec<DiscoveredInterface>>,
}

pub struct InterfaceCollector;

impl Collector for InterfaceCollector {
    fn id(&self) -> CollectorId {
        CollectorId::Interfaces
    }

    fn name(&self) -> &'static str {
        "InterfaceCollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let mut dump = InterfacesDump {
            build_version: ctx.version_tag(),
            ..Default::default()
        };

        let mut mod_set: BTreeSet<String> = BTreeSet::new();
        let mut by_mod: BTreeMap<String, BTreeMap<String, DiscoveredInterface>> = BTreeMap::new();

        // 1. Static discovery across EVERY DLL exporting `CreateInterface` on disk.
        let dlls = ctx.all_dll_names();
        for dll in dlls {
            let Ok(pe) = ctx.load_pe(&dll) else {
                continue;
            };
            let Some(&ci_rva) = pe.exports.get("CreateInterface") else {
                continue;
            };
            mod_set.insert(pe.name.clone());
            let entries = extract_static_interfaces(&pe, ci_rva as u64);
            let slot = by_mod.entry(pe.name.clone()).or_default();
            for entry in entries {
                slot.insert(entry.full_name.clone(), entry);
            }
        }

        // 2. Merge live `InterfaceMap` if we attached to a running `cs2.exe`.
        if let Some(ref live) = ctx.live_analysis {
            for (mod_name, ifaces) in &live.interfaces {
                mod_set.insert(mod_name.clone());
                let live_base = ctx
                    .live_module_bases
                    .get(&mod_name.to_ascii_lowercase())
                    .copied();
                let slot = by_mod.entry(mod_name.clone()).or_default();
                for (full_name, entry) in ifaces {
                    let (base_name, version) = split_interface_version(full_name);
                    let live_va = live_base.map(|b| format!("0x{:X}", b + entry.rva));
                    slot.entry(full_name.clone())
                        .and_modify(|existing| {
                            existing.instance_rva = Some(format!("0x{:X}", entry.rva));
                            existing.instance_rva_num = Some(entry.rva);
                            existing.needs_deref = entry.needs_deref;
                            existing.live_instance_va = live_va.clone();
                            existing.confidence = Confidence::Confirmed;
                        })
                        .or_insert_with(|| DiscoveredInterface {
                            module: mod_name.clone(),
                            full_name: full_name.clone(),
                            base_name,
                            version,
                            create_fn_rva: None,
                            create_fn_rva_num: None,
                            instance_rva: Some(format!("0x{:X}", entry.rva)),
                            instance_rva_num: Some(entry.rva),
                            live_instance_va: live_va,
                            needs_deref: entry.needs_deref,
                            confidence: Confidence::Confirmed,
                            source: DataSource::Pe,
                        });
                }
            }
        }

        dump.modules_with_create_interface = mod_set.into_iter().collect();
        dump.total_create_interface_modules = dump.modules_with_create_interface.len();

        for (mod_name, map) in by_mod {
            let list: Vec<DiscoveredInterface> = map.into_values().collect();
            dump.total_interfaces += list.len();
            dump.by_module.insert(mod_name, list);
        }

        let count = dump.total_interfaces;
        ctx.interfaces_dump = Some(dump);
        Ok(count)
    }

    fn export(&self, ctx: &CollectorContext, out_dir: &Path) -> Result<Vec<String>> {
        let Some(ref dump) = ctx.interfaces_dump else {
            return Ok(Vec::new());
        };
        let mut written = Vec::new();
        // C++ interface bindings & vtable indices are exported directly into `interfaces/all_interfaces.h`
        // and `interfaces/vtables.h` to avoid duplicate headers. Emit raw JSON only when `--json` is enabled.
        if ctx.emit_json {
            let dir = out_dir.join("data").join("interfaces");
            fs::create_dir_all(&dir)?;
            fs::write(
                dir.join("interfaces.json"),
                serde_json::to_string_pretty(dump)?,
            )?;
            written.push("data/interfaces/interfaces.json".to_string());
        }
        Ok(written)
    }
}

/// Extract all `InterfaceReg` registrations statically from a Source 2 PE64 DLL.
pub fn extract_static_interfaces(pe: &PeImage, ci_rva: u64) -> Vec<DiscoveredInterface> {
    let Some(s_reg_rva) = find_interface_regs_head(pe, ci_rva) else {
        return Vec::new();
    };

    // Locate all RIP-relative references to `s_pInterfaceRegs` in `.text`.
    let xrefs = pe.find_rip_xrefs(s_reg_rva);
    let mut ctor_rvas: BTreeSet<u64> = BTreeSet::new();
    let mut inline_sites: Vec<u64> = Vec::new();

    for xref in xrefs {
        // Skip the reference inside CreateInterface itself.
        if xref >= ci_rva && xref < ci_rva + 0x40 {
            continue;
        }
        // Check if this xref sits inside the tiny `InterfaceReg::InterfaceReg` helper
        // (typically starts with `4C 89 41 08 48 89 11` / `mov [rcx+8], r8; mov [rcx], rdx`).
        if let Some(ctor_start) = find_interfacereg_ctor_start(pe, xref) {
            ctor_rvas.insert(ctor_start);
        } else {
            inline_sites.push(xref);
        }
    }

    let mut found: BTreeMap<String, DiscoveredInterface> = BTreeMap::new();

    // Case A: callers of `InterfaceReg::InterfaceReg(rcx=&reg, rdx=create_fn, r8=name)`
    for ctor_rva in ctor_rvas {
        for call_site in pe.find_call_xrefs(ctor_rva) {
            if let Some(iface) = decode_registration_site(pe, call_site, false) {
                found.entry(iface.full_name.clone()).or_insert(iface);
            }
        }
    }

    // Case B: inlined `.CRT$XCU` initializers directly updating `s_pInterfaceRegs`
    for site in inline_sites {
        if let Some(iface) = decode_registration_site(pe, site, true) {
            found.entry(iface.full_name.clone()).or_insert(iface);
        }
    }

    found.into_values().collect()
}

/// Decode the beginning of `CreateInterface` to locate `s_pInterfaceRegs` RVA.
fn find_interface_regs_head(pe: &PeImage, ci_rva: u64) -> Option<u64> {
    let bytes = pe.read_bytes(ci_rva, 64)?;
    let mut dec = Decoder::with_ip(64, bytes, pe.image_base + ci_rva, DecoderOptions::NONE);
    for _ in 0..16 {
        if !dec.can_decode() {
            break;
        }
        let ins = dec.decode();
        if ins.is_invalid() {
            break;
        }
        // Follow an initial JMP thunk if CreateInterface is a wrapper jump.
        if ins.mnemonic() == Mnemonic::Jmp
            && ins.op0_kind() == OpKind::NearBranch64
            && let Some(target_rva) = pe.va_to_rva(ins.near_branch64())
            && target_rva != ci_rva
        {
            return find_interface_regs_head(pe, target_rva);
        }
        if ins.is_ip_rel_memory_operand() {
            let target_va = ins.ip_rel_memory_address();
            if let Some(target_rva) = pe.va_to_rva(target_va)
                && pe.is_data_rva(target_rva)
            {
                return Some(target_rva);
            }
        }
    }
    None
}

/// Walk backwards up to 32 bytes from an xref to `s_pInterfaceRegs` to see if it lives
/// inside the `InterfaceReg::InterfaceReg(rcx, rdx, r8)` helper function.
fn find_interfacereg_ctor_start(pe: &PeImage, xref_rva: u64) -> Option<u64> {
    let lo = xref_rva.saturating_sub(32);
    let hi = (xref_rva + 24).min(pe.image.len() as u64);
    let slice = pe.read_bytes(lo, (hi - lo) as usize)?;

    // Look for standard prologue after padding (CC/C3/90) within 32 bytes before xref.
    let mut best_start = None;
    for off in (0..=(xref_rva - lo) as usize).rev() {
        let abs = lo + off as u64;
        let prev = pe.read_u8(abs.saturating_sub(1)).unwrap_or(0xCC);
        if matches!(prev, 0xCC | 0xC3 | 0x90) {
            // Confirm this tiny function stores rdx/r8 into [rcx] / [rcx+8] and returns shortly.
            let win = &slice[off..];
            let mut dec = Decoder::with_ip(64, win, pe.image_base + abs, DecoderOptions::NONE);
            let mut saw_rcx_store = false;
            let mut saw_ret = false;
            for _ in 0..12 {
                if !dec.can_decode() {
                    break;
                }
                let ins = dec.decode();
                if ins.is_invalid() {
                    break;
                }
                if ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_kind() == OpKind::Memory
                    && ins.memory_base() == Register::RCX
                    && matches!(ins.op1_register(), Register::RDX | Register::R8)
                {
                    saw_rcx_store = true;
                }
                if ins.mnemonic() == Mnemonic::Ret {
                    saw_ret = true;
                    break;
                }
            }
            if saw_rcx_store && saw_ret {
                best_start = Some(abs);
                break;
            }
        }
    }
    best_start
}

/// Decode a `.CRT$XCU` registration site to recover `(interface_name, create_fn_rva, instance_rva)`.
fn decode_registration_site(
    pe: &PeImage,
    site_rva: u64,
    inlined: bool,
) -> Option<DiscoveredInterface> {
    // Find the start of the tiny `.CRT$XCU` function (walk back to padding, max 96 bytes).
    let mut fn_start = site_rva;
    let search_lo = site_rva.saturating_sub(96);
    for r in (search_lo..site_rva).rev() {
        let b = pe.read_u8(r).unwrap_or(0);
        if matches!(b, 0xCC | 0xC3) {
            // Ensure next byte isn't also padding
            let next = pe.read_u8(r + 1).unwrap_or(0xCC);
            if next != 0xCC && next != 0x90 {
                fn_start = r + 1;
                break;
            }
        }
    }
    if fn_start == site_rva {
        fn_start = search_lo;
    }

    let end = if inlined {
        (site_rva + 32).min(pe.image.len() as u64)
    } else {
        (site_rva + 6).min(pe.image.len() as u64)
    };
    let bytes = pe.read_bytes(fn_start, (end - fn_start) as usize)?;

    let mut dec = Decoder::with_ip(64, bytes, pe.image_base + fn_start, DecoderOptions::NONE);
    let mut reg_rva: BTreeMap<Register, u64> = BTreeMap::new();
    let mut name_candidates: Vec<String> = Vec::new();
    let mut fn_candidates: Vec<u64> = Vec::new();

    while dec.can_decode() {
        let ins = dec.decode();
        if ins.is_invalid() {
            break;
        }
        let ins_rva = ins.ip() - pe.image_base;
        if !inlined && ins_rva >= site_rva {
            break;
        }
        if ins.mnemonic() == Mnemonic::Lea
            && ins.op0_kind() == OpKind::Register
            && ins.is_ip_rel_memory_operand()
        {
            let target_va = ins.ip_rel_memory_address();
            if let Some(target_rva) = pe.va_to_rva(target_va) {
                reg_rva.insert(ins.op0_register(), target_rva);
                if pe.is_code_rva(target_rva) {
                    fn_candidates.push(target_rva);
                } else if let Some(s) = pe.read_ascii_at_va(target_va, 128)
                    && looks_like_interface_name(&s)
                {
                    name_candidates.push(s);
                }
            }
        }
        if ins.mnemonic() == Mnemonic::Ret {
            break;
        }
    }

    let full_name = if let Some(&r8_rva) = reg_rva.get(&Register::R8)
        && let Some(s) = pe.read_ascii_at_va(pe.image_base + r8_rva, 128)
        && looks_like_interface_name(&s)
    {
        s
    } else {
        name_candidates.into_iter().next()?
    };

    let create_fn_rva = reg_rva
        .get(&Register::RDX)
        .copied()
        .filter(|&r| pe.is_code_rva(r))
        .or_else(|| fn_candidates.into_iter().next());

    let (instance_rva, needs_deref) = create_fn_rva
        .and_then(|cf| decode_create_fn(pe, cf, 0))
        .map(|(r, d)| (Some(r), d))
        .unwrap_or((None, false));

    let (base_name, version) = split_interface_version(&full_name);

    Some(DiscoveredInterface {
        module: pe.name.clone(),
        full_name,
        base_name,
        version,
        create_fn_rva: create_fn_rva.map(|r| format!("0x{:X}", r)),
        create_fn_rva_num: create_fn_rva,
        instance_rva: instance_rva.map(|r| format!("0x{:X}", r)),
        instance_rva_num: instance_rva,
        live_instance_va: None,
        needs_deref,
        confidence: Confidence::Confirmed,
        source: DataSource::Pe,
    })
}

/// Decode a `create_fn` factory (`lea rax, [rip+inst]; ret` or `mov rax, [rip+ptr]; ret`,
/// or a single-hop thunk / lazy initializer) to obtain `(instance_rva, needs_deref)`.
fn decode_create_fn(pe: &PeImage, fn_rva: u64, depth: u8) -> Option<(u64, bool)> {
    if depth > 2 {
        return None;
    }
    let bytes = pe.read_bytes(fn_rva, 64)?;
    let mut dec = Decoder::with_ip(64, bytes, pe.image_base + fn_rva, DecoderOptions::NONE);
    for _ in 0..12 {
        if !dec.can_decode() {
            break;
        }
        let ins = dec.decode();
        if ins.is_invalid() {
            break;
        }
        if ins.mnemonic() == Mnemonic::Jmp
            && ins.op0_kind() == OpKind::NearBranch64
            && let Some(target_rva) = pe.va_to_rva(ins.near_branch64())
        {
            return decode_create_fn(pe, target_rva, depth + 1);
        }
        if ins.op0_kind() == OpKind::Register
            && ins.op0_register() == Register::RAX
            && ins.is_ip_rel_memory_operand()
            && let Some(target_rva) = pe.va_to_rva(ins.ip_rel_memory_address())
            && pe.is_data_rva(target_rva)
        {
            let needs_deref = ins.mnemonic() == Mnemonic::Mov;
            return Some((target_rva, needs_deref));
        }
        if ins.mnemonic() == Mnemonic::Ret {
            break;
        }
    }
    None
}

pub fn looks_like_interface_name(s: &str) -> bool {
    if s.len() < 4 || s.len() > 96 {
        return false;
    }
    if !s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.')) {
        return false;
    }
    // Must start with an ASCII letter and typically contain at least one digit (version suffix)
    // or classic Valve prefix (`Source2`, `VEngine`, `VClient`, `Panorama`, `Schema`, `Render`, `Input`, `Sound`, etc.).
    let first = s.as_bytes()[0];
    if !first.is_ascii_alphabetic() {
        return false;
    }
    s.bytes().any(|b| b.is_ascii_digit())
}

pub fn split_interface_version(full: &str) -> (String, Option<String>) {
    let digits_start = full
        .rfind(|c: char| !c.is_ascii_digit())
        .map(|i| i + 1)
        .unwrap_or(0);
    if digits_start > 0 && digits_start < full.len() {
        let base = full[..digits_start].trim_end_matches('_').to_string();
        let ver = full[digits_start..].to_string();
        (base, Some(ver))
    } else {
        (full.to_string(), None)
    }
}

pub fn render_interfaces_hpp(dump: &InterfacesDump) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "// Generated by cs2-sdk InterfaceCollector (build {})", dump.build_version);
    let _ = writeln!(
        out,
        "// {} interfaces across {} CreateInterface modules",
        dump.total_interfaces, dump.total_create_interface_modules
    );
    let _ = writeln!(out, "#pragma once\n");
    let _ = writeln!(out, "#include <cstddef>");
    let _ = writeln!(out, "#include <cstdint>\n");
    let _ = writeln!(out, "namespace cs2_research::interfaces {{\n");

    for (mod_name, ifaces) in &dump.by_module {
        if ifaces.is_empty() {
            continue;
        }
        let ns = mod_name
            .trim_end_matches(".dll")
            .replace(['.', '-'], "_")
            .to_ascii_lowercase();
        let _ = writeln!(out, "namespace {ns} {{");
        for iface in ifaces {
            let ident: String = iface
                .full_name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let rva = iface.instance_rva.as_deref().unwrap_or("0x0");
            let deref = if iface.needs_deref { "true" } else { "false" };
            let _ = writeln!(
                out,
                "    inline constexpr const char* kName_{ident} = \"{}\"; // confidence={}, source={}",
                iface.full_name,
                iface.confidence.as_str(),
                iface.source.as_str()
            );
            let _ = writeln!(
                out,
                "    inline constexpr std::uintptr_t kRva_{ident} = {rva}; // needs_deref={deref}"
            );
        }
        let _ = writeln!(out, "}} // namespace {ns}\n");
    }

    let _ = writeln!(out, "}} // namespace cs2_research::interfaces");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_interface_versions() {
        assert_eq!(
            split_interface_version("Source2Client002"),
            ("Source2Client".into(), Some("002".into()))
        );
        assert_eq!(
            split_interface_version("SchemaSystem_001"),
            ("SchemaSystem".into(), Some("001".into()))
        );
        assert_eq!(
            split_interface_version("MaterialSystem2_001"),
            ("MaterialSystem2".into(), Some("001".into()))
        );
    }
}
