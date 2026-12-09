//! `FunctionCollector` — structured catalog of Source 2 engine functions and
//! extension/hook points (`CreateMove`, `FrameStageNotify`, `OverrideView`,
//! `GetMatricesForView`, `Present`, `ResizeBuffers`, ray tracing, bones,
//! hitboxes, models, game events, etc.), cross-linked with vtable slots,
//! prototypes, provenance, and build version.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::patterns::{Pattern, ResolveKind};
use crate::provenance::{Confidence, DataSource, parse_rva_str};

use super::{Collector, CollectorContext, CollectorId};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FunctionCatalogEntry {
    pub name: String,
    pub raw_name: String,
    pub category: String,
    pub module: String,
    pub rva: String,
    #[serde(skip)]
    pub rva_num: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vtable_index: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owning_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prototype: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_type: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arg_types: Vec<String>,
    pub calling_convention: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    pub match_count: u32,
    pub confidence: Confidence,
    pub source: DataSource,
    pub build_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_number: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FunctionsDump {
    pub build_version: String,
    pub build_number: Option<u32>,
    pub total_patterns_scanned: usize,
    pub total_functions_resolved: usize,
    pub missing_patterns: usize,
    pub ambiguous_patterns: usize,
    pub with_prototypes: usize,
    pub with_vtable_index: usize,
    pub category_counts: BTreeMap<String, usize>,
    pub missing_names: Vec<String>,
    pub functions: Vec<FunctionCatalogEntry>,
}

pub struct FunctionCollector;

impl Collector for FunctionCollector {
    fn id(&self) -> CollectorId {
        CollectorId::Functions
    }

    fn name(&self) -> &'static str {
        "FunctionCollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let build_version = ctx.version_tag();
        let build_number = ctx
            .build_metadata
            .as_ref()
            .and_then(|m| m.build_number)
            .or(ctx.live_build_number);

        // Build reverse vtable map `(module_lower, method_rva) -> (class_name, slot_index)`
        // from both VTableCollector and RTTICollector so every virtual function gets its exact slot!
        let mut vtable_index_map: HashMap<(String, u64), (String, usize)> = HashMap::new();
        if let Some(ref rtti) = ctx.rtti_dump {
            for (mod_name, classes) in &rtti.by_module {
                let ml = mod_name.to_ascii_lowercase();
                for c in classes {
                    if let Some(vt) = c.vtables.iter().find(|v| v.offset == 0) {
                        for (idx, &mrva) in vt.method_rva_nums.iter().enumerate() {
                            vtable_index_map
                                .entry((ml.clone(), mrva))
                                .or_insert_with(|| (c.name.clone(), idx));
                        }
                    }
                }
            }
        }
        if let Some(ref vtd) = ctx.vtables_dump {
            for (mod_name, recs) in &vtd.by_module {
                let ml = mod_name.to_ascii_lowercase();
                for rec in recs {
                    let owner = rec
                        .rtti_class
                        .clone()
                        .unwrap_or_else(|| rec.interface_name.clone());
                    for m in &rec.methods {
                        vtable_index_map.insert((ml.clone(), m.rva_num), (owner.clone(), m.index));
                    }
                }
            }
        }

        let mut dump = FunctionsDump {
            build_version: build_version.clone(),
            build_number,
            ..Default::default()
        };

        let mut by_key: BTreeMap<(String, String), FunctionCatalogEntry> = BTreeMap::new();

        let cached_hits = ctx.get_static_pattern_hits();
        for (sig, hit) in crate::patterns::database::CS2_PATTERNS
            .iter()
            .zip(cached_hits.iter())
        {
            // Skip pure data globals (`p*` RipRel) — those belong to GlobalObjectsCollector.
            if matches!(sig.resolve, ResolveKind::RipRel { .. })
                && sig.name.starts_with('p')
                && sig
                    .name
                    .chars()
                    .nth(1)
                    .is_some_and(|c| c.is_ascii_uppercase())
            {
                continue;
            }

            dump.total_patterns_scanned += 1;
            let Ok(pe) = ctx.load_pe(sig.module) else {
                dump.missing_patterns += 1;
                dump.missing_names
                    .push(format!("{}::{} (module missing)", sig.module, sig.name));
                continue;
            };

            let Some(&(rva, matches)) = hit.as_ref() else {
                dump.missing_patterns += 1;
                dump.missing_names
                    .push(format!("{}::{}", sig.module, sig.name));
                continue;
            };

            // Only emit entries landing in code sections (or explicitly annotated)
            if !pe.is_code_rva(rva) {
                continue;
            }

            if matches > 1 {
                dump.ambiguous_patterns += 1;
            }

            let pub_name = crate::patterns::display_name(sig.name);
            let category = classify_function_category(&pub_name, sig.name, &pe.name);
            let (owning_class, vtable_index) = vtable_index_map
                .get(&(pe.name.to_ascii_lowercase(), rva))
                .map(|(c, i)| (Some(c.clone()), Some(*i)))
                .unwrap_or_else(|| (sig.class.map(str::to_string), None));

            let proto = if sig.prototype.is_empty() {
                None
            } else {
                Some(sig.prototype.to_string())
            };
            let (ret_type, arg_types) = build_fn_sig_parts(sig, proto.as_deref());
            let confidence = if matches == 1 {
                Confidence::Confirmed
            } else {
                Confidence::Inferred
            };

            let entry = FunctionCatalogEntry {
                name: pub_name.clone(),
                raw_name: sig.name.to_string(),
                category: category.to_string(),
                module: pe.name.clone(),
                rva: format!("0x{:X}", rva),
                rva_num: rva,
                vtable_index,
                owning_class,
                prototype: proto,
                return_type: ret_type,
                arg_types,
                calling_convention: "__fastcall".to_string(),
                pattern: Some(sig.needle.to_string()),
                match_count: matches,
                confidence,
                source: DataSource::Pattern,
                build_version: build_version.clone(),
                build_number,
            };

            by_key.insert((pe.name.clone(), sig.name.to_string()), entry);
        }

        // Merge versioned function overrides (e.g. IDXGISwapChain::Present, ResizeBuffers, etc.)
        for ((_m, _n), ov) in &ctx.overrides.functions {
            let rva_num = ov.rva.as_deref().and_then(parse_rva_str).unwrap_or(0);
            let key = (ov.module.clone(), ov.name.clone());
            if let Some(existing) = by_key.get_mut(&key) {
                if ov.prototype.is_some() {
                    existing.prototype = ov.prototype.clone();
                }
                if ov.return_type.is_some() {
                    existing.return_type = ov.return_type.clone();
                }
                if !ov.args.is_empty() {
                    existing.arg_types = ov.args.clone();
                }
                if let Some(ref cc) = ov.calling_convention {
                    existing.calling_convention = cc.clone();
                }
                if ov.vtable_index.is_some() {
                    existing.vtable_index = ov.vtable_index;
                }
                existing.confidence = ov.confidence;
                existing.source = ov.source;
            } else {
                by_key.insert(
                    key,
                    FunctionCatalogEntry {
                        name: ov.name.clone(),
                        raw_name: ov.name.clone(),
                        category: ov
                            .category
                            .clone()
                            .unwrap_or_else(|| "override".to_string()),
                        module: ov.module.clone(),
                        rva: format!("0x{:X}", rva_num),
                        rva_num,
                        vtable_index: ov.vtable_index,
                        owning_class: None,
                        prototype: ov.prototype.clone(),
                        return_type: ov.return_type.clone(),
                        arg_types: ov.args.clone(),
                        calling_convention: ov
                            .calling_convention
                            .clone()
                            .unwrap_or_else(|| "__fastcall".to_string()),
                        pattern: None,
                        match_count: 1,
                        confidence: ov.confidence,
                        source: ov.source,
                        build_version: build_version.clone(),
                        build_number,
                    },
                );
            }
        }

        let functions: Vec<FunctionCatalogEntry> = by_key.into_values().collect();
        dump.total_functions_resolved = functions.len();
        dump.with_prototypes = functions.iter().filter(|f| f.prototype.is_some()).count();
        dump.with_vtable_index = functions.iter().filter(|f| f.vtable_index.is_some()).count();
        for f in &functions {
            *dump.category_counts.entry(f.category.clone()).or_default() += 1;
        }
        dump.functions = functions;

        let count = dump.total_functions_resolved;
        ctx.functions_dump = Some(dump);
        Ok(count)
    }

    fn export(&self, ctx: &CollectorContext, out_dir: &Path) -> Result<Vec<String>> {
        let Some(ref dump) = ctx.functions_dump else {
            return Ok(Vec::new());
        };
        let mut written = Vec::new();

        let cpp_dir = out_dir.join("functions");
        fs::create_dir_all(&cpp_dir)?;
        fs::write(cpp_dir.join("catalog.h"), render_functions_hpp(dump))?;
        written.push("functions/catalog.h".to_string());

        if ctx.emit_json {
            let json_dir = out_dir.join("data").join("functions");
            fs::create_dir_all(&json_dir)?;
            fs::write(
                json_dir.join("functions.json"),
                serde_json::to_string_pretty(dump)?,
            )?;
            written.push("data/functions/functions.json".to_string());
        }

        Ok(written)
    }
}

fn build_fn_sig_parts(sig: &Pattern, proto: Option<&str>) -> (Option<String>, Vec<String>) {
    if let Some(ret) = sig.ret {
        return (
            Some(ret.to_string()),
            sig.args.iter().map(|a| (*a).to_string()).collect(),
        );
    }
    let Some(p) = proto else {
        return (None, Vec::new());
    };
    let Some(open) = p.find('(') else {
        return (None, Vec::new());
    };
    let Some(close) = p.rfind(')') else {
        return (None, Vec::new());
    };
    let cleaned = p[..open]
        .replace("__fastcall", "")
        .replace("__stdcall", "")
        .replace("__cdecl", "")
        .replace("__thiscall", "");
    let toks: Vec<&str> = cleaned.split_whitespace().collect();
    let ret = if toks.len() >= 2 {
        Some(toks[..toks.len() - 1].join(" "))
    } else {
        None
    };
    let arg_s = p[open + 1..close].trim();
    let args = if arg_s.is_empty() || arg_s == "void" {
        Vec::new()
    } else {
        arg_s.split(',').map(|a| a.trim().to_string()).collect()
    };
    (ret, args)
}

fn classify_function_category(name: &str, raw_name: &str, module: &str) -> &'static str {
    let n = format!("{name} {raw_name}").to_ascii_lowercase();
    if n.contains("createmove")
        || n.contains("framestagenotify")
        || n.contains("overrideview")
        || n.contains("getmatricesforview")
        || n.contains("levelinit")
        || n.contains("levelshutdown")
    {
        "hooks_core"
    } else if n.contains("present")
        || n.contains("resizebuffers")
        || n.contains("swapchain")
        || n.contains("drawobject")
        || n.contains("render")
        || module.eq_ignore_ascii_case("gameoverlayrenderer64.dll")
    {
        "rendering"
    } else if n.contains("trace") || n.contains("clipray") || n.contains("autowall") || n.contains("penetration") {
        "tracing"
    } else if n.contains("bone") || n.contains("hitbox") || n.contains("skeleton") {
        "bones_hitboxes"
    } else if n.contains("model") || n.contains("material") || n.contains("mesh") {
        "models_materials"
    } else if n.contains("event") || n.contains("fireevent") {
        "game_events"
    } else if n.contains("entity") || n.contains("localplayer") {
        "entity_system"
    } else if n.contains("panorama") || n.contains("uipanel") || n.contains("uiengine") {
        "panorama"
    } else if n.contains("convar") || n.contains("cvar") {
        "convars"
    } else if n.contains("schema") {
        "schema_system"
    } else if n.contains("input") || n.contains("usercmd") || n.contains("viewangle") {
        "input_movement"
    } else if n.contains("anim") {
        "animation"
    } else if n.contains("sound") {
        "sound"
    } else if n.contains("net") || n.contains("packet") || n.contains("msg") {
        "network"
    } else {
        "other"
    }
}

fn render_functions_hpp(dump: &FunctionsDump) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Generated by cs2-sdk FunctionCollector (build {})",
        dump.build_version
    );
    let _ = writeln!(
        out,
        "// {} resolved functions ({} prototypes, {} with vtable indices)",
        dump.total_functions_resolved, dump.with_prototypes, dump.with_vtable_index
    );
    let _ = writeln!(out, "#pragma once\n");
    let _ = writeln!(out, "#include <cstddef>");
    let _ = writeln!(out, "#include <cstdint>\n");
    let _ = writeln!(out, "namespace cs2_research::functions {{\n");

    let mut by_mod: BTreeMap<&str, Vec<&FunctionCatalogEntry>> = BTreeMap::new();
    for f in &dump.functions {
        by_mod.entry(f.module.as_str()).or_default().push(f);
    }

    for (mod_name, list) in by_mod {
        let ns = mod_name
            .trim_end_matches(".dll")
            .replace(['.', '-'], "_")
            .to_ascii_lowercase();
        let _ = writeln!(out, "namespace {ns} {{");
        let mut used = std::collections::BTreeSet::new();
        for f in list {
            let base_id: String = f
                .raw_name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let ident = if used.insert(base_id.clone()) {
                base_id
            } else {
                format!("{base_id}_0x{:X}", f.rva_num)
            };
            let vidx = f
                .vtable_index
                .map(|i| format!(" vtable_idx={i}"))
                .unwrap_or_default();
            let proto = f
                .prototype
                .as_deref()
                .map(|p| format!(" | {p}"))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "    inline constexpr std::uintptr_t {ident} = {}; // [{} / {} / {}]{vidx}{proto}",
                f.rva,
                f.category,
                f.confidence.as_str(),
                f.source.as_str()
            );
        }
        let _ = writeln!(out, "}} // namespace {ns}\n");
    }

    let _ = writeln!(out, "}} // namespace cs2_research::functions");
    out
}
