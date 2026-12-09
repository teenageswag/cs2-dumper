//! `VTableCollector` — resolves virtual function tables for every discovered
//! Source 2 interface, recovering method indices, RVAs, symbolic/pattern/override
//! names, calling conventions, return/arg types, and provenance (`confidence`, `source`).
//!
//! Never fabricates method names: unidentified slots are recorded as `"unknown"`
//! with their verified index and implementation RVA.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::Result;
use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};
use serde::{Deserialize, Serialize};

use crate::binary::PeImage;
use crate::provenance::{Confidence, DataSource};

use super::rtti::RttiClass;
use super::{Collector, CollectorContext, CollectorId};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VTableMethodEntry {
    pub index: usize,
    pub module: String,
    pub rva: String,
    #[serde(skip)]
    pub rva_num: u64,
    /// Confirmed/recovered method name, or `"unknown"` when unidentified.
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prototype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arg_types: Vec<String>,
    pub calling_convention: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub string_hint: Option<String>,
    pub confidence: Confidence,
    pub source: DataSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InterfaceVTableRecord {
    pub module: String,
    pub interface_name: String,
    pub base_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_rva: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_instance_va: Option<String>,
    pub vtable_module: String,
    pub vtable_rva: String,
    #[serde(skip)]
    pub vtable_rva_num: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtti_class: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_classes: Vec<String>,
    pub method_count: usize,
    pub named_method_count: usize,
    pub prototype_count: usize,
    pub binding_confidence: Confidence,
    pub binding_source: DataSource,
    pub methods: Vec<VTableMethodEntry>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VTablesDump {
    pub build_version: String,
    pub total_interfaces_with_vtables: usize,
    pub total_virtual_methods: usize,
    pub named_methods: usize,
    pub confirmed_named_methods: usize,
    pub methods_with_prototypes: usize,
    pub by_module: BTreeMap<String, Vec<InterfaceVTableRecord>>,
}

pub struct VTableCollector;

impl Collector for VTableCollector {
    fn id(&self) -> CollectorId {
        CollectorId::Vtables
    }

    fn name(&self) -> &'static str {
        "VTableCollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let mut dump = VTablesDump {
            build_version: ctx.version_tag(),
            ..Default::default()
        };

        // Build lookup index of known pattern hits `(module_lower, rva) -> (name, prototype)`
        let mut pattern_lookup: HashMap<(String, u64), (String, Option<String>)> = HashMap::new();
        if let Some(ref hits) = ctx.live_patterns {
            for h in &hits.hits {
                if h.found
                    && let Some(rva) = h.rva
                {
                    pattern_lookup.insert(
                        (h.module.to_ascii_lowercase(), rva),
                        (h.name.clone(), h.prototype.clone()),
                    );
                }
            }
        }
        // Also scan static patterns if live patterns weren't loaded yet, so VTableCollector
        // always gets full pattern-name cross-referencing even when run before FunctionCollector!
        if pattern_lookup.is_empty() && ctx.install.is_some() {
            let static_hits = scan_patterns_for_vtable_lookup(ctx);
            for (k, v) in static_hits {
                pattern_lookup.insert(k, v);
            }
        }

        // Snapshot interfaces list so we can mutably borrow `ctx` for `load_pe`.
        let interfaces_by_mod = match ctx.interfaces_dump.as_ref() {
            Some(d) => d.by_module.clone(),
            None => BTreeMap::new(),
        };

        // Snapshot RTTI by module for fast lookups.
        let rtti_by_mod: BTreeMap<String, Vec<RttiClass>> = ctx
            .rtti_dump
            .as_ref()
            .map(|r| r.by_module.clone())
            .unwrap_or_default();

        for (mod_name, ifaces) in interfaces_by_mod {
            let pe_opt = ctx.load_pe(&mod_name).ok();
            let rtti_classes = rtti_by_mod.get(&mod_name).cloned().unwrap_or_default();

            // Index RTTI primary vtables by vtable_rva and by lowercase class name
            let mut rtti_by_vtable: HashMap<u64, &RttiClass> = HashMap::new();
            for rc in &rtti_classes {
                if let Some(vrva) = rc.primary_vtable_rva_num {
                    rtti_by_vtable.insert(vrva, rc);
                }
            }

            // Pre-index RIP-relative xrefs to all interface instance RVAs in ONE pass over `.text`.
            let inst_targets: std::collections::HashSet<u64> = ifaces
                .iter()
                .filter_map(|i| i.instance_rva_num)
                .collect();
            let inst_xrefs = pe_opt
                .as_deref()
                .map(|p| p.index_rip_xrefs(&inst_targets, 16))
                .unwrap_or_default();

            let mut records = Vec::new();
            for iface in ifaces {
                // 1. Check live vtable data first (highest fidelity when attached to cs2.exe).
                if let Some(live_vt) = ctx
                    .live_analysis
                    .as_ref()
                    .and_then(|a| a.vtables.get(&mod_name))
                    .and_then(|m| m.get(&iface.full_name))
                    .cloned()
                {
                    let (base_classes, inherits_app_system) = rtti_by_vtable
                        .get(&live_vt.vtable_rva)
                        .map(|rc| {
                            let is_app = rc
                                .bases
                                .iter()
                                .any(|b| b.name == "IAppSystem" && b.offset == 0);
                            (rc.direct_bases.clone(), is_app)
                        })
                        .unwrap_or_default();
                    let pe_for_vt = ctx.load_pe(&live_vt.vtable_module).ok();
                    let methods = build_method_entries(
                        &live_vt.vtable_module,
                        &iface.full_name,
                        live_vt.rtti_class.as_deref(),
                        inherits_app_system,
                        &live_vt
                            .methods
                            .iter()
                            .map(|m| (m.module.clone(), m.rva))
                            .collect::<Vec<_>>(),
                        pe_for_vt.as_deref(),
                        &pattern_lookup,
                        &ctx.overrides,
                    );
                    let named = methods.iter().filter(|m| m.name != "unknown").count();
                    let protos = methods.iter().filter(|m| m.prototype.is_some()).count();
                    records.push(InterfaceVTableRecord {
                        module: mod_name.clone(),
                        interface_name: iface.full_name.clone(),
                        base_name: iface.base_name.clone(),
                        version: iface.version.clone(),
                        instance_rva: iface.instance_rva.clone(),
                        live_instance_va: iface.live_instance_va.clone(),
                        vtable_module: live_vt.vtable_module.clone(),
                        vtable_rva: format!("0x{:X}", live_vt.vtable_rva),
                        vtable_rva_num: live_vt.vtable_rva,
                        rtti_class: live_vt.rtti_class.clone(),
                        base_classes,
                        method_count: methods.len(),
                        named_method_count: named,
                        prototype_count: protos,
                        binding_confidence: Confidence::Confirmed,
                        binding_source: DataSource::Rtti,
                        methods,
                    });
                    continue;
                }

                // 2. Static resolution using PE + RTTI
                let Some(ref pe) = pe_opt else {
                    continue;
                };
                if let Some((rc, vt_rva, method_rvas, conf, src)) = resolve_static_interface_vtable(
                    pe,
                    &iface.full_name,
                    &iface.base_name,
                    iface.instance_rva_num,
                    iface.needs_deref,
                    &inst_xrefs,
                    &rtti_classes,
                    &rtti_by_vtable,
                ) {
                    let inherits_app_system = rc
                        .bases
                        .iter()
                        .any(|b| b.name == "IAppSystem" && b.offset == 0);
                    let method_pairs: Vec<(String, u64)> = method_rvas
                        .iter()
                        .map(|&r| (mod_name.clone(), r))
                        .collect();
                    let methods = build_method_entries(
                        &mod_name,
                        &iface.full_name,
                        Some(&rc.name),
                        inherits_app_system,
                        &method_pairs,
                        Some(pe),
                        &pattern_lookup,
                        &ctx.overrides,
                    );
                    let named = methods.iter().filter(|m| m.name != "unknown").count();
                    let protos = methods.iter().filter(|m| m.prototype.is_some()).count();
                    records.push(InterfaceVTableRecord {
                        module: mod_name.clone(),
                        interface_name: iface.full_name.clone(),
                        base_name: iface.base_name.clone(),
                        version: iface.version.clone(),
                        instance_rva: iface.instance_rva.clone(),
                        live_instance_va: iface.live_instance_va.clone(),
                        vtable_module: mod_name.clone(),
                        vtable_rva: format!("0x{:X}", vt_rva),
                        vtable_rva_num: vt_rva,
                        rtti_class: Some(rc.name.clone()),
                        base_classes: rc.direct_bases.clone(),
                        method_count: methods.len(),
                        named_method_count: named,
                        prototype_count: protos,
                        binding_confidence: conf,
                        binding_source: src,
                        methods,
                    });
                }
            }

            if !records.is_empty() {
                records.sort_by(|a, b| a.interface_name.cmp(&b.interface_name));
                for rec in &records {
                    dump.total_interfaces_with_vtables += 1;
                    dump.total_virtual_methods += rec.method_count;
                    dump.named_methods += rec.named_method_count;
                    dump.confirmed_named_methods += rec
                        .methods
                        .iter()
                        .filter(|m| m.name != "unknown" && m.confidence == Confidence::Confirmed)
                        .count();
                    dump.methods_with_prototypes += rec.prototype_count;
                }
                dump.by_module.insert(mod_name, records);
            }
        }

        let count = dump.total_interfaces_with_vtables;
        ctx.vtables_dump = Some(dump);
        Ok(count)
    }

    fn export(&self, ctx: &CollectorContext, out_dir: &Path) -> Result<Vec<String>> {
        let Some(ref dump) = ctx.vtables_dump else {
            return Ok(Vec::new());
        };
        let mut written = Vec::new();

        let iface_dir = out_dir.join("interfaces");
        fs::create_dir_all(&iface_dir)?;
        fs::write(iface_dir.join("vtables.h"), render_vtables_hpp(dump))?;
        written.push("interfaces/vtables.h".to_string());

        if ctx.emit_json {
            let json_dir = out_dir.join("data").join("vtables");
            fs::create_dir_all(&json_dir)?;
            fs::write(
                json_dir.join("vtables.json"),
                serde_json::to_string_pretty(dump)?,
            )?;
            written.push("data/vtables/vtables.json".to_string());
        }

        Ok(written)
    }
}

/// Resolve an interface's primary vtable statically from PE image + RTTI table.
#[allow(clippy::too_many_arguments)]
fn resolve_static_interface_vtable<'a>(
    pe: &PeImage,
    full_name: &str,
    base_name: &str,
    instance_rva: Option<u64>,
    needs_deref: bool,
    inst_xrefs: &HashMap<u64, Vec<u64>>,
    rtti_classes: &'a [RttiClass],
    rtti_by_vtable: &HashMap<u64, &'a RttiClass>,
) -> Option<(&'a RttiClass, u64, Vec<u64>, Confidence, DataSource)> {
    // Strategy 1: If `!needs_deref` and static `.data` at `instance_rva` already holds a vtable VA.
    if let Some(inst_rva) = instance_rva
        && !needs_deref
        && let Some(first_qword) = pe.read_u64(inst_rva)
        && let Some(vt_rva) = pe.va_to_rva(first_qword)
        && let Some(&rc) = rtti_by_vtable.get(&vt_rva)
        && let Some(vt) = rc.vtables.iter().find(|v| v.vtable_rva_num == vt_rva)
    {
        return Some((
            rc,
            vt_rva,
            vt.method_rva_nums.clone(),
            Confidence::Confirmed,
            DataSource::Rtti,
        ));
    }

    // Strategy 2: Scan `.text` RIP-relative xrefs to `instance_rva` (pre-indexed in 1 pass!)
    // Collect and score all nearby vtable loads so stack-local helper/filter objects inside
    // caller functions (e.g. `CDefaultTypedEntityInstanceFilter<...>`) never shadow the
    // real singleton class vtable (e.g. `CPrediction` or `CAsyncFileSystem2`).
    let expected_rtti = match_interface_to_rtti_class(full_name, base_name, rtti_classes);
    if let Some(inst_rva) = instance_rva
        && let Some(xrefs) = inst_xrefs.get(&inst_rva)
    {
        let mut best: Option<(i32, &'a RttiClass, u64, Vec<u64>)> = None;
        for xref in xrefs {
            for vt_rva in find_nearby_vtable_loads(pe, *xref, rtti_by_vtable) {
                let Some(&rc) = rtti_by_vtable.get(&vt_rva) else {
                    continue;
                };
                let Some(vt) = rc.vtables.iter().find(|v| v.vtable_rva_num == vt_rva) else {
                    continue;
                };
                let mut score: i32 = 0;
                if let Some(exp) = expected_rtti
                    && exp.name == rc.name
                {
                    score += 200;
                }
                if vt.offset == 0 {
                    score += 40;
                }
                if rc.bases.iter().any(|b| b.name == "IAppSystem" && b.offset == 0) {
                    score += 30;
                }
                if !rc.name.contains('<') && !rc.name.starts_with('I') {
                    score += 20;
                }
                if rc.name.contains('<') && vt.method_count <= 2 {
                    score -= 100;
                }
                score += vt.method_count.min(32) as i32;

                if best.as_ref().is_none_or(|(bs, _, _, _)| score > *bs) {
                    best = Some((score, rc, vt_rva, vt.method_rva_nums.clone()));
                }
            }
        }
        // Only accept Strategy 2 when the winning candidate is credible (or matches expected RTTI).
        if let Some((score, rc, vt_rva, methods)) = best
            && (score >= 40 || expected_rtti.is_none())
        {
            // If we have an exact/alias RTTI class match and Strategy 2 only found a tiny
            // unrelated helper (< 100 score), fall through to Strategy 3 instead.
            if expected_rtti.is_none() || score >= 100 {
                return Some((rc, vt_rva, methods, Confidence::Confirmed, DataSource::Rtti));
            }
        }
    }

    // Strategy 3: Deterministic RTTI class-name correlation (tagged `Inferred`).
    if let Some(rc) = expected_rtti
        && let Some(vt) = rc.vtables.iter().find(|v| v.offset == 0).or_else(|| rc.vtables.first())
    {
        return Some((
            rc,
            vt.vtable_rva_num,
            vt.method_rva_nums.clone(),
            Confidence::Inferred,
            DataSource::Rtti,
        ));
    }

    None
}

/// Inspect a ±96 byte window around an xref to `instance_rva` for all `lea reg, [rip+vt_rva]`
/// where `vt_rva` is a known RTTI vtable.
fn find_nearby_vtable_loads(
    pe: &PeImage,
    xref_rva: u64,
    rtti_by_vtable: &HashMap<u64, &RttiClass>,
) -> Vec<u64> {
    let mut found = Vec::new();
    let lo = xref_rva.saturating_sub(64);
    let hi = (xref_rva + 96).min(pe.image.len() as u64);
    let Some(bytes) = pe.read_bytes(lo, (hi - lo) as usize) else {
        return found;
    };
    if bytes.len() < 7 {
        return found;
    }
    for i in 0..=bytes.len() - 7 {
        let b0 = bytes[i];
        let b1 = bytes[i + 1];
        let b2 = bytes[i + 2];
        if matches!(b0, 0x48 | 0x4C) && b1 == 0x8D && (b2 & 0xC7) == 0x05 {
            let disp = i32::from_le_bytes(bytes[i + 3..i + 7].try_into().unwrap()) as i64;
            let site = lo + i as u64;
            let target = (site as i64 + 7 + disp) as u64;
            if rtti_by_vtable.contains_key(&target) && !found.contains(&target) {
                found.push(target);
            }
        }
    }
    found
}

/// Match well-known Source 2 interface naming conventions to an RTTI class in the same DLL.
fn match_interface_to_rtti_class<'a>(
    full_name: &str,
    base_name: &str,
    rtti_classes: &'a [RttiClass],
) -> Option<&'a RttiClass> {
    let norm = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase()
    };

    // Strip common `Version` / `V` / `Source2` prefixes for fuzzy matching
    let base_clean = base_name
        .strip_suffix("Version")
        .or_else(|| base_name.strip_suffix("Interface"))
        .unwrap_or(base_name);
    let bn = norm(base_clean);
    let fn_norm = norm(full_name);

    // Exact C-prefixed match (e.g. `Source2Client` -> `CSource2Client`, `InputSystem` -> `CInputSystem`)
    let exact_c = format!("c{bn}");
    if let Some(rc) = rtti_classes.iter().find(|c| {
        let cn = norm(&c.name);
        cn == exact_c || cn == bn || cn == format!("c{fn_norm}")
    }) {
        return Some(rc);
    }

    // Well-known Source 2 mappings where interface name differs from implementation class name
    let known_alias: Option<&str> = match base_clean {
        "Source2EngineToClient" => Some("CEngineClient"),
        "Source2EngineToServer" => Some("CEngineServer"),
        "VEngineCvar" => Some("CCvar"),
        "VFileSystem" => Some("CFileSystem_Stdio"),
        "VAsyncFileSystem2_" | "VAsyncFileSystem2" => Some("CAsyncFileSystem2"),
        "PanoramaUIEngine" => Some("CUIEngineSource2"),
        "RenderDeviceMgr" => Some("CRenderDeviceMgrDx11"),
        "GameEventSystemClientV" => Some("CGameEventSystem"),
        "GameEventSystemServerV" => Some("CGameEventSystem"),
        "GameResourceServiceClientV" => Some("CGameResourceService"),
        "GameResourceServiceServerV" => Some("CGameResourceService"),
        "Source2ClientPrediction" => Some("CPrediction"),
        "Source2GameEntities" => Some("CSource2GameEntities"),
        "Source2GameClients" => Some("CSource2GameClients"),
        "Source2Server" => Some("CSource2Server"),
        "NetworkClientService_" => Some("CNetworkClientService"),
        "NetworkServerService_" => Some("CNetworkServerService"),
        "VMaterialSystem2_" | "VMaterialSystem2" => Some("CMaterialSystem2"),
        _ => None,
    };

    if let Some(alias) = known_alias
        && let Some(rc) = rtti_classes.iter().find(|c| c.name == alias)
    {
        return Some(rc);
    }

    // Suffix match: e.g. `CFileSystem_Stdio` vs `FileSystem` or `CRenderDeviceMgrDx11` vs `RenderDeviceMgr`
    if bn.len() >= 6 {
        let stripped = bn.strip_prefix('v').unwrap_or(&bn);
        let target = format!("c{stripped}");
        let matches: Vec<&RttiClass> = rtti_classes
            .iter()
            .filter(|c| !c.name.contains('<') && norm(&c.name).starts_with(&target))
            .collect();
        if matches.len() == 1 {
            return Some(matches[0]);
        }
    }

    None
}

/// Canonical Valve Source 2 `IAppSystem` vtable slots 0..=10 (verified by MSVC RTTI
/// `IAppSystem` base at offset 0 + Hex-Rays decompilation on CS2 build 2000952).
const IAPPSYSTEM_METHODS: &[(&str, &str, &str, &[&str])] = &[
    (
        "Connect",
        "bool __fastcall Connect(IAppSystem* this, CreateInterfaceFn factory)",
        "bool",
        &["CreateInterfaceFn factory"],
    ),
    (
        "Disconnect",
        "void __fastcall Disconnect(IAppSystem* this)",
        "void",
        &[],
    ),
    (
        "QueryInterface",
        "void* __fastcall QueryInterface(IAppSystem* this, const char* pInterfaceName)",
        "void*",
        &["const char* pInterfaceName"],
    ),
    (
        "Init",
        "InitReturnVal_t __fastcall Init(IAppSystem* this)",
        "InitReturnVal_t",
        &[],
    ),
    (
        "Shutdown",
        "void __fastcall Shutdown(IAppSystem* this)",
        "void",
        &[],
    ),
    (
        "PreShutdown",
        "void __fastcall PreShutdown(IAppSystem* this)",
        "void",
        &[],
    ),
    (
        "GetDependencies",
        "const AppSystemInfo_t* __fastcall GetDependencies(IAppSystem* this)",
        "const AppSystemInfo_t*",
        &[],
    ),
    (
        "GetTier",
        "AppSystemTier_t __fastcall GetTier(IAppSystem* this)",
        "AppSystemTier_t",
        &[],
    ),
    (
        "Reconnect",
        "void __fastcall Reconnect(IAppSystem* this, CreateInterfaceFn factory, const char* pInterfaceName)",
        "void",
        &["CreateInterfaceFn factory", "const char* pInterfaceName"],
    ),
    (
        "IsSingleton",
        "bool __fastcall IsSingleton(IAppSystem* this)",
        "bool",
        &[],
    ),
    (
        "GetBuildType",
        "AppSystemBuildType_t __fastcall GetBuildType(IAppSystem* this)",
        "AppSystemBuildType_t",
        &[],
    ),
];

#[allow(clippy::too_many_arguments)]
fn build_method_entries(
    vtable_module: &str,
    iface_name: &str,
    rtti_class: Option<&str>,
    inherits_app_system: bool,
    methods: &[(String, u64)],
    pe: Option<&PeImage>,
    pattern_lookup: &HashMap<(String, u64), (String, Option<String>)>,
    overrides: &crate::provenance::VersionedOverrides,
) -> Vec<VTableMethodEntry> {
    methods
        .iter()
        .enumerate()
        .map(|(idx, (meth_mod, rva))| {
            let ov = overrides.find_interface_method(vtable_module, iface_name, rtti_class, idx, *rva);

            // 1. Named versioned override (highest precedence)
            if let Some(ov) = ov
                && ov.name != "unknown"
            {
                return VTableMethodEntry {
                    index: idx,
                    module: meth_mod.clone(),
                    rva: format!("0x{:X}", rva),
                    rva_num: *rva,
                    name: ov.name.clone(),
                    prototype: ov.prototype.clone(),
                    return_type: ov.return_type.clone(),
                    arg_types: ov.args.clone(),
                    calling_convention: ov
                        .calling_convention
                        .clone()
                        .unwrap_or_else(|| "__fastcall".to_string()),
                    string_hint: pe.and_then(|p| find_first_method_string(p, *rva)),
                    confidence: ov.confidence,
                    source: ov.source,
                };
            }

            // 2. Exact RVA match against pattern database (preserve Hex-Rays prototype if present)
            if let Some((pat_name, pat_proto)) =
                pattern_lookup.get(&(meth_mod.to_ascii_lowercase(), *rva))
            {
                let proto = pat_proto
                    .clone()
                    .or_else(|| ov.and_then(|o| o.prototype.clone()));
                let (ret, args) = proto
                    .as_deref()
                    .map(parse_proto_parts)
                    .unwrap_or((None, Vec::new()));
                return VTableMethodEntry {
                    index: idx,
                    module: meth_mod.clone(),
                    rva: format!("0x{:X}", rva),
                    rva_num: *rva,
                    name: pat_name.clone(),
                    prototype: proto,
                    return_type: ret,
                    arg_types: args,
                    calling_convention: "__fastcall".to_string(),
                    string_hint: pe.and_then(|p| find_first_method_string(p, *rva)),
                    confidence: Confidence::Confirmed,
                    source: DataSource::Pattern,
                };
            }

            // 3. Verified Source 2 `IAppSystem` base interface slots 0..=10 when RTTI confirms `IAppSystem` at offset 0
            if inherits_app_system && idx < IAPPSYSTEM_METHODS.len() {
                let (name, proto, ret, args) = IAPPSYSTEM_METHODS[idx];
                return VTableMethodEntry {
                    index: idx,
                    module: meth_mod.clone(),
                    rva: format!("0x{:X}", rva),
                    rva_num: *rva,
                    name: name.to_string(),
                    prototype: Some(proto.to_string()),
                    return_type: Some(ret.to_string()),
                    arg_types: args.iter().map(|a| (*a).to_string()).collect(),
                    calling_convention: "__fastcall".to_string(),
                    string_hint: pe.and_then(|p| find_first_method_string(p, *rva)),
                    confidence: Confidence::Confirmed,
                    source: DataSource::Rtti,
                };
            }

            // 4. PE export symbol at exact RVA
            if let Some(p) = pe
                && let Some(exp) = p.export_name_at(*rva)
            {
                return VTableMethodEntry {
                    index: idx,
                    module: meth_mod.clone(),
                    rva: format!("0x{:X}", rva),
                    rva_num: *rva,
                    name: exp.to_string(),
                    prototype: ov.and_then(|o| o.prototype.clone()),
                    return_type: ov.and_then(|o| o.return_type.clone()),
                    arg_types: ov.map(|o| o.args.clone()).unwrap_or_default(),
                    calling_convention: "__fastcall".to_string(),
                    string_hint: find_first_method_string(p, *rva),
                    confidence: Confidence::Confirmed,
                    source: DataSource::Pe,
                };
            }

            // 5. Unnamed Hex-Rays prototype override (keeps name = "unknown", attaches decompiled prototype!)
            if let Some(ov) = ov {
                return VTableMethodEntry {
                    index: idx,
                    module: meth_mod.clone(),
                    rva: format!("0x{:X}", rva),
                    rva_num: *rva,
                    name: "unknown".to_string(),
                    prototype: ov.prototype.clone(),
                    return_type: ov.return_type.clone(),
                    arg_types: ov.args.clone(),
                    calling_convention: ov
                        .calling_convention
                        .clone()
                        .unwrap_or_else(|| "__fastcall".to_string()),
                    string_hint: pe.and_then(|p| find_first_method_string(p, *rva)),
                    confidence: ov.confidence,
                    source: ov.source,
                };
            }

            // 6. Static stub / return-type inference via iced-x86 (name stays "unknown"!)
            let (inferred_ret, string_hint) = pe
                .map(|p| inspect_method_stub(p, *rva))
                .unwrap_or((None, None));
            let confidence = if inferred_ret.is_some() {
                Confidence::Inferred
            } else {
                Confidence::Unknown
            };
            let source = if inferred_ret.is_some() {
                DataSource::Pe
            } else {
                DataSource::Rtti
            };

            VTableMethodEntry {
                index: idx,
                module: meth_mod.clone(),
                rva: format!("0x{:X}", rva),
                rva_num: *rva,
                name: "unknown".to_string(),
                prototype: None,
                return_type: inferred_ret,
                arg_types: Vec::new(),
                calling_convention: "__fastcall".to_string(),
                string_hint,
                confidence,
                source,
            }
        })
        .collect()
}

/// Inspect a tiny method body via `iced-x86` to infer return type for trivial getters/stubs
/// (`ret` -> `void`, `xor eax, eax; ret` -> `bool/int`, `lea rax, [rip+cstr]; ret` -> `const char*`).
fn inspect_method_stub(pe: &PeImage, rva: u64) -> (Option<String>, Option<String>) {
    let Some(bytes) = pe.read_bytes(rva, 64) else {
        return (None, None);
    };
    let mut dec = Decoder::with_ip(64, bytes, pe.image_base + rva, DecoderOptions::NONE);
    let mut insns = Vec::new();
    let mut string_hint = None;
    for _ in 0..16 {
        if !dec.can_decode() {
            break;
        }
        let ins = dec.decode();
        if ins.is_invalid() {
            break;
        }
        if ins.mnemonic() == Mnemonic::Lea
            && ins.is_ip_rel_memory_operand()
            && string_hint.is_none()
            && let Some(s) = pe.read_ascii_at_va(ins.ip_rel_memory_address(), 96)
            && s.len() >= 3
        {
            string_hint = Some(s);
        }
        let is_ret = ins.mnemonic() == Mnemonic::Ret;
        insns.push(ins);
        if is_ret {
            break;
        }
    }

    if insns.is_empty() {
        return (None, string_hint);
    }

    // `ret` only -> void
    if insns.len() == 1 && insns[0].mnemonic() == Mnemonic::Ret {
        return (Some("void".to_string()), string_hint);
    }

    // 2-instruction trivial getters (`xor eax, eax; ret`, `mov eax, imm; ret`, `mov al, imm; ret`, `lea rax, [rip+str]; ret`)
    if insns.len() == 2 && insns[1].mnemonic() == Mnemonic::Ret {
        let first = &insns[0];
        if first.mnemonic() == Mnemonic::Xor
            && first.op0_register() == Register::EAX
            && first.op1_register() == Register::EAX
        {
            return (Some("int".to_string()), string_hint);
        }
        if first.mnemonic() == Mnemonic::Mov {
            match first.op0_register() {
                Register::AL => return (Some("bool".to_string()), string_hint),
                Register::EAX => return (Some("int".to_string()), string_hint),
                Register::RAX => return (Some("void*".to_string()), string_hint),
                Register::XMM0 => return (Some("float".to_string()), string_hint),
                _ => {}
            }
        }
        if first.mnemonic() == Mnemonic::Lea
            && first.op0_register() == Register::RAX
            && first.is_ip_rel_memory_operand()
        {
            if string_hint.is_some() {
                return (Some("const char*".to_string()), string_hint);
            }
            return (Some("void*".to_string()), string_hint);
        }
    }

    (None, string_hint)
}

fn find_first_method_string(pe: &PeImage, rva: u64) -> Option<String> {
    let bytes = pe.read_bytes(rva, 160)?;
    let mut dec = Decoder::with_ip(64, bytes, pe.image_base + rva, DecoderOptions::NONE);
    for _ in 0..32 {
        if !dec.can_decode() {
            break;
        }
        let ins = dec.decode();
        if ins.is_invalid() || ins.mnemonic() == Mnemonic::Ret {
            break;
        }
        if ins.mnemonic() == Mnemonic::Lea
            && ins.is_ip_rel_memory_operand()
            && let Some(s) = pe.read_ascii_at_va(ins.ip_rel_memory_address(), 96)
            && s.len() >= 4
        {
            return Some(s);
        }
    }
    None
}

fn parse_proto_parts(proto: &str) -> (Option<String>, Vec<String>) {
    let Some(open) = proto.find('(') else {
        return (None, Vec::new());
    };
    let Some(close) = proto.rfind(')') else {
        return (None, Vec::new());
    };
    let prefix = proto[..open].trim();
    // Strip calling convention & function name from prefix to get return type
    let cleaned = prefix
        .replace("__fastcall", "")
        .replace("__stdcall", "")
        .replace("__cdecl", "")
        .replace("__thiscall", "");
    let tokens: Vec<&str> = cleaned.split_whitespace().collect();
    let ret = if tokens.len() >= 2 {
        Some(tokens[..tokens.len() - 1].join(" "))
    } else {
        None
    };
    let arg_str = proto[open + 1..close].trim();
    let args = if arg_str.is_empty() || arg_str == "void" {
        Vec::new()
    } else {
        arg_str.split(',').map(|a| a.trim().to_string()).collect()
    };
    (ret, args)
}

type PatternLookupEntry = ((String, u64), (String, Option<String>));

/// Lightweight static pattern scan of `CS2_PATTERNS` so `VTableCollector` can recover
/// confirmed method names even in pure static mode.
fn scan_patterns_for_vtable_lookup(ctx: &mut CollectorContext) -> Vec<PatternLookupEntry> {
    let cached = ctx.get_static_pattern_hits();
    let mut out = Vec::new();
    for (sig, hit) in crate::patterns::database::CS2_PATTERNS.iter().zip(cached.iter()) {
        if let Some((rva, _)) = hit {
            let name = crate::patterns::display_name(sig.name);
            let proto = if sig.prototype.is_empty() {
                None
            } else {
                Some(sig.prototype.to_string())
            };
            out.push(((sig.module.to_ascii_lowercase(), *rva), (name, proto)));
        }
    }
    out
}

fn render_vtables_hpp(dump: &VTablesDump) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "// Generated by cs2-sdk VTableCollector (build {})", dump.build_version);
    let _ = writeln!(
        out,
        "// {} interfaces, {} virtual slots, {} named ({} confirmed), {} prototypes",
        dump.total_interfaces_with_vtables,
        dump.total_virtual_methods,
        dump.named_methods,
        dump.confirmed_named_methods,
        dump.methods_with_prototypes
    );
    let _ = writeln!(out, "#pragma once\n");
    let _ = writeln!(out, "#include <cstddef>");
    let _ = writeln!(out, "#include <cstdint>\n");
    let _ = writeln!(out, "namespace cs2_research::vtables {{\n");

    for (mod_name, records) in &dump.by_module {
        let ns = mod_name
            .trim_end_matches(".dll")
            .replace(['.', '-'], "_")
            .to_ascii_lowercase();
        let _ = writeln!(out, "namespace {ns} {{");
        for rec in records {
            let ident: String = rec
                .interface_name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let rtti = rec.rtti_class.as_deref().unwrap_or("unknown");
            let _ = writeln!(
                out,
                "    // {} (RTTI: {}, vtable={}, binding={}/{})",
                rec.interface_name,
                rtti,
                rec.vtable_rva,
                rec.binding_confidence.as_str(),
                rec.binding_source.as_str()
            );
            let _ = writeln!(out, "    namespace {ident} {{");
            let _ = writeln!(
                out,
                "        inline constexpr std::uintptr_t kVTableRva = {};",
                rec.vtable_rva
            );
            let _ = writeln!(
                out,
                "        inline constexpr std::size_t kMethodCount = {};",
                rec.method_count
            );
            let mut used_names = std::collections::BTreeSet::new();
            for m in &rec.methods {
                let const_name = if m.name == "unknown" {
                    format!("kSlot_{}", m.index)
                } else {
                    let clean: String = m
                        .name
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                        .collect();
                    let cand = format!("kIndex_{clean}");
                    if used_names.insert(cand.clone()) {
                        cand
                    } else {
                        format!("kIndex_{clean}_{}", m.index)
                    }
                };
                let proto_note = m
                    .prototype
                    .as_deref()
                    .map(|p| format!(" | proto: {p}"))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "        inline constexpr std::size_t {const_name} = {}; // rva={} [{} / {}]{proto_note}",
                    m.index,
                    m.rva,
                    m.confidence.as_str(),
                    m.source.as_str()
                );
            }
            let _ = writeln!(out, "    }} // namespace {ident}\n");
        }
        let _ = writeln!(out, "}} // namespace {ns}\n");
    }

    let _ = writeln!(out, "}} // namespace cs2_research::vtables");
    out
}

impl VTablesDump {
    /// Convert all resolved interface vtables (with confirmed/Hex-Rays names) into
    /// the [`crate::analysis::VTableMap`] consumed by [`crate::sdk::build_model`]
    /// so `interfaces/all_interfaces.h` includes all 135+ bound interfaces.
    pub fn to_vtable_map(&self) -> crate::analysis::VTableMap {
        let mut map = crate::analysis::VTableMap::new();
        self.merge_into_vtable_map(&mut map);
        map
    }

    /// Convert all resolved interface vtables into [`crate::analysis::IfaceClass`] entries
    /// so `sdk::build_model` emits `interfaces/all_interfaces.h` and `interfaces/interfaces.{h,cpp}`
    /// with all 135+ discovered interfaces and confirmed method names even in static mode.
    pub fn to_iface_classes(&self) -> Vec<crate::analysis::IfaceClass> {
        let mut out = Vec::new();
        for (mod_name, ifaces) in &self.by_module {
            for rec in ifaces {
                let methods = rec
                    .methods
                    .iter()
                    .map(|m| crate::analysis::IfaceMethod {
                        index: m.index,
                        name: if m.name != "unknown" {
                            Some(m.name.clone())
                        } else {
                            None
                        },
                    })
                    .collect();
                out.push(crate::analysis::IfaceClass {
                    module: mod_name.clone(),
                    iface_name: rec.interface_name.clone(),
                    rtti_class: rec.rtti_class.clone(),
                    methods,
                    manual: false,
                });
            }
        }
        out
    }

    /// Merge resolved vtables & confirmed method names into an existing [`VTableMap`]
    /// (enriching live dumps with static/IDA interface bindings and method names).
    pub fn merge_into_vtable_map(&self, target: &mut crate::analysis::VTableMap) {
        for (mod_name, ifaces) in &self.by_module {
            let mod_entry = target.entry(mod_name.clone()).or_default();
            for rec in ifaces {
                let methods: Vec<crate::analysis::VTableMethod> = rec
                    .methods
                    .iter()
                    .map(|m| crate::analysis::VTableMethod {
                        module: m.module.clone(),
                        rva: m.rva_num,
                        name: if m.name != "unknown" {
                            Some(m.name.clone())
                        } else {
                            None
                        },
                    })
                    .collect();

                mod_entry
                    .entry(rec.interface_name.clone())
                    .and_modify(|existing| {
                        if existing.rtti_class.is_none() {
                            existing.rtti_class = rec.rtti_class.clone();
                        }
                        for (dst, src) in existing.methods.iter_mut().zip(methods.iter()) {
                            if dst.name.is_none() && src.name.is_some() {
                                dst.name = src.name.clone();
                            }
                        }
                    })
                    .or_insert_with(|| crate::analysis::VTableInfo {
                        vtable_rva: rec.vtable_rva_num,
                        vtable_module: rec.vtable_module.clone(),
                        rtti_class: rec.rtti_class.clone(),
                        methods,
                    });
            }
        }
    }
}
