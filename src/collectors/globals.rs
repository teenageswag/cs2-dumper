//! `GlobalObjectsCollector` — structured inventory of key Source 2 global
//! objects and engine singletons with discovery method, pattern, resolution
//! strategy, section verification, confidence, source, and build binding.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::Result;
use pelite::pattern::{Atom, save_len};
use pelite::pe64::{Pe, PeView};
use pelite::pattern;
use serde::{Deserialize, Serialize};

use crate::binary::PeImage;
use crate::patterns::{Pattern, ResolveKind};
use crate::provenance::{Confidence, DataSource, parse_rva_str};

use super::{Collector, CollectorContext, CollectorId};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GlobalObjectRecord {
    pub name: String,
    pub category: String,
    pub inferred_type: String,
    pub module: String,
    pub rva: String,
    #[serde(skip)]
    pub rva_num: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub is_member_offset: bool,
    pub discovery_method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    pub resolve_method: String,
    pub confidence: Confidence,
    pub source: DataSource,
    pub build_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_number: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GlobalsDump {
    pub build_version: String,
    pub build_number: Option<u32>,
    pub total_globals: usize,
    pub confirmed_globals: usize,
    pub modules: Vec<String>,
    pub globals: Vec<GlobalObjectRecord>,
}

pub struct GlobalObjectsCollector;

impl Collector for GlobalObjectsCollector {
    fn id(&self) -> CollectorId {
        CollectorId::Globals
    }

    fn name(&self) -> &'static str {
        "GlobalObjectsCollector"
    }

    fn collect(&self, ctx: &mut CollectorContext) -> Result<usize> {
        let build_version = ctx.version_tag();
        let build_number = ctx
            .build_metadata
            .as_ref()
            .and_then(|m| m.build_number)
            .or(ctx.live_build_number);

        let mut records: BTreeMap<(String, String), GlobalObjectRecord> = BTreeMap::new();

        // 1. Classic a2x-compatible `dw*` offsets scanned statically via pelite over mapped PEs
        //    (or copied from live `analysis::offsets` when present).
        scan_dw_globals(ctx, &build_version, build_number, &mut records);

        // 2. SchemaSystem singleton in `schemasystem.dll` (`4c8d35${'} 0f2845`).
        if let Ok(pe) = ctx.load_pe("schemasystem.dll")
            && let Ok(view) = pe.pe_view()
        {
            let pat = pattern!("4c8d35${'} 0f2845");
            let mut save = vec![0u32; save_len(pat)];
            if view.scanner().finds_code(pat, &mut save) {
                let rva = save[1] as u64;
                let sec = pe.section_of_rva(rva).map(|s| s.name.clone());
                records.insert(
                    ("schemasystem.dll".to_string(), "dwSchemaSystem".to_string()),
                    GlobalObjectRecord {
                        name: "dwSchemaSystem".to_string(),
                        category: "schema".to_string(),
                        inferred_type: "CSchemaSystem".to_string(),
                        module: "schemasystem.dll".to_string(),
                        rva: format!("0x{:X}", rva),
                        rva_num: rva,
                        section: sec,
                        is_member_offset: false,
                        discovery_method: "pelite_rip_relative".to_string(),
                        pattern: Some("4C 8D 35 ? ? ? ? 0F 28 45".to_string()),
                        resolve_method: "rip_rel(lea r14, [rip+disp32])".to_string(),
                        confidence: Confidence::Confirmed,
                        source: DataSource::Pattern,
                        build_version: build_version.clone(),
                        build_number,
                        note: Some("Global CSchemaSystem singleton".to_string()),
                    },
                );
            }
        }

        // 3. All `p*` global pointer / singleton entries from `CS2_PATTERNS` (cached scan).
        let cached_hits = ctx.get_static_pattern_hits();
        for (sig, hit) in crate::patterns::database::CS2_PATTERNS
            .iter()
            .zip(cached_hits.iter())
        {
            if !is_global_pattern(sig) {
                continue;
            }
            let Some(&(rva, matches)) = hit.as_ref() else {
                continue;
            };
            let Ok(pe) = ctx.load_pe(sig.module) else {
                continue;
            };
            {
                let sec = pe.section_of_rva(rva).map(|s| s.name.clone());
                // Skip anything resolving into `.text` for data globals
                if sec.as_deref() == Some(".text") {
                    continue;
                }
                let pub_name = crate::patterns::display_name(sig.name);
                let (inferred_type, category) = infer_global_type_and_category(&pub_name);
                let resolve_method = match sig.resolve {
                    ResolveKind::RipRel { rel_off } => {
                        format!("rip_rel(offset={rel_off}, extra={})", sig.extra_off)
                    }
                    ResolveKind::Rel32 { rel_off } => {
                        format!("rel32(offset={rel_off}, extra={})", sig.extra_off)
                    }
                    ResolveKind::None => format!("direct(extra={})", sig.extra_off),
                };
                let conf = if matches == 1 {
                    Confidence::Confirmed
                } else {
                    Confidence::Inferred
                };
                records.insert(
                    (pe.name.clone(), pub_name.clone()),
                    GlobalObjectRecord {
                        name: pub_name,
                        category: category.to_string(),
                        inferred_type: inferred_type.to_string(),
                        module: pe.name.clone(),
                        rva: format!("0x{:X}", rva),
                        rva_num: rva,
                        section: sec,
                        is_member_offset: false,
                        discovery_method: "ida_pattern_scan".to_string(),
                        pattern: Some(sig.needle.to_string()),
                        resolve_method,
                        confidence: conf,
                        source: DataSource::Pattern,
                        build_version: build_version.clone(),
                        build_number,
                        note: None,
                    },
                );
            }
        }

        // 4. Apply versioned global overrides.
        let global_overrides: Vec<_> = ctx.overrides.globals.values().cloned().collect();
        for ov in global_overrides {
            let key = (ov.module.clone(), ov.name.clone());
            if let Some(existing) = records.get_mut(&key) {
                if let Some(ref ty) = ov.inferred_type {
                    existing.inferred_type = ty.clone();
                }
                if let Some(ref rva_s) = ov.rva
                    && let Some(num) = parse_rva_str(rva_s)
                {
                    existing.rva = format!("0x{:X}", num);
                    existing.rva_num = num;
                }
                existing.confidence = ov.confidence;
                existing.source = ov.source;
                if ov.note.is_some() {
                    existing.note = ov.note.clone();
                }
            } else if let Some(ref rva_s) = ov.rva
                && let Some(num) = parse_rva_str(rva_s)
            {
                let sec = ctx
                    .load_pe(&ov.module)
                    .ok()
                    .and_then(|p| p.section_of_rva(num).map(|s| s.name.clone()));
                records.insert(
                    key,
                    GlobalObjectRecord {
                        name: ov.name.clone(),
                        category: "override".to_string(),
                        inferred_type: ov
                            .inferred_type
                            .clone()
                            .unwrap_or_else(|| "void*".to_string()),
                        module: ov.module.clone(),
                        rva: format!("0x{:X}", num),
                        rva_num: num,
                        section: sec,
                        is_member_offset: false,
                        discovery_method: "versioned_override".to_string(),
                        pattern: None,
                        resolve_method: "override".to_string(),
                        confidence: ov.confidence,
                        source: ov.source,
                        build_version: build_version.clone(),
                        build_number,
                        note: ov.note.clone(),
                    },
                );
            }
        }

        let globals: Vec<GlobalObjectRecord> = records.into_values().collect();
        let mut mods: Vec<String> = globals.iter().map(|g| g.module.clone()).collect();
        mods.sort();
        mods.dedup();
        let confirmed = globals
            .iter()
            .filter(|g| g.confidence == Confidence::Confirmed)
            .count();
        let total = globals.len();

        ctx.globals_dump = Some(GlobalsDump {
            build_version,
            build_number,
            total_globals: total,
            confirmed_globals: confirmed,
            modules: mods,
            globals,
        });
        Ok(total)
    }

    fn export(&self, ctx: &CollectorContext, out_dir: &Path) -> Result<Vec<String>> {
        let Some(ref dump) = ctx.globals_dump else {
            return Ok(Vec::new());
        };
        let mut written = Vec::new();

        let cpp_dir = out_dir.join("globals");
        fs::create_dir_all(&cpp_dir)?;
        fs::write(cpp_dir.join("globals.h"), render_globals_hpp(dump))?;
        written.push("globals/globals.h".to_string());

        if ctx.emit_json {
            let json_dir = out_dir.join("data").join("globals");
            fs::create_dir_all(&json_dir)?;
            fs::write(
                json_dir.join("globals.json"),
                serde_json::to_string_pretty(dump)?,
            )?;
            written.push("data/globals/globals.json".to_string());
        }

        Ok(written)
    }
}

fn is_global_pattern(sig: &Pattern) -> bool {
    matches!(sig.resolve, ResolveKind::RipRel { .. })
        && sig.name.starts_with('p')
        && sig
            .name
            .chars()
            .nth(1)
            .is_some_and(|c| c.is_ascii_uppercase())
}

struct DwSpec {
    module: &'static str,
    name: &'static str,
    inferred_type: &'static str,
    category: &'static str,
    pat_str: &'static str,
    pat: &'static [Atom],
    is_member: bool,
    resolve_desc: &'static str,
}

fn scan_dw_globals(
    ctx: &mut CollectorContext,
    build_version: &str,
    build_number: Option<u32>,
    out: &mut BTreeMap<(String, String), GlobalObjectRecord>,
) {
    let specs: &[DwSpec] = &[
        DwSpec {
            module: "client.dll",
            name: "dwCSGOInput",
            inferred_type: "CCSGOInput*",
            category: "input",
            pat_str: "488905${'} 0f57c0 0f1105",
            pat: pattern!("488905${'} 0f57c0 0f1105"),
            is_member: false,
            resolve_desc: "rip_rel(mov [rip+disp32], rax)",
        },
        DwSpec {
            module: "client.dll",
            name: "dwEntityList",
            inferred_type: "CGameEntitySystem*",
            category: "entity",
            pat_str: "48890d${'} e9${} cc",
            pat: pattern!("48890d${'} e9${} cc"),
            is_member: false,
            resolve_desc: "rip_rel(mov [rip+disp32], rcx)",
        },
        DwSpec {
            module: "client.dll",
            name: "dwGameEntitySystem",
            inferred_type: "CGameEntitySystem*",
            category: "entity",
            pat_str: "488b1d${'} 48891d[4] 4c63b3",
            pat: pattern!("488b1d${'} 48891d[4] 4c63b3"),
            is_member: false,
            resolve_desc: "rip_rel(mov rbx, [rip+disp32])",
        },
        DwSpec {
            module: "client.dll",
            name: "dwGameEntitySystem_highestEntityIndex",
            inferred_type: "int32_t (member offset)",
            category: "entity",
            pat_str: "ff81u4 4885d2",
            pat: pattern!("ff81u4 4885d2"),
            is_member: true,
            resolve_desc: "disp32_member_offset",
        },
        DwSpec {
            module: "client.dll",
            name: "dwGameRules",
            inferred_type: "C_CSGameRules*",
            category: "game_rules",
            pat_str: "f6c1010f85${} 4c8b05${'} 4d85",
            pat: pattern!("f6c1010f85${} 4c8b05${'} 4d85"),
            is_member: false,
            resolve_desc: "rip_rel(mov r8, [rip+disp32])",
        },
        DwSpec {
            module: "client.dll",
            name: "dwGlobalVars",
            inferred_type: "CGlobalVarsBase*",
            category: "global_vars",
            pat_str: "488915${'} 488942",
            pat: pattern!("488915${'} 488942"),
            is_member: false,
            resolve_desc: "rip_rel(mov [rip+disp32], rdx)",
        },
        DwSpec {
            module: "client.dll",
            name: "dwGlowManager",
            inferred_type: "CGlowObjectManager*",
            category: "rendering",
            pat_str: "488b05${'} c3 cccccccccccccccc 8b41",
            pat: pattern!("488b05${'} c3 cccccccccccccccc 8b41"),
            is_member: false,
            resolve_desc: "rip_rel(mov rax, [rip+disp32])",
        },
        DwSpec {
            module: "client.dll",
            name: "dwLocalPlayerController",
            inferred_type: "CCSPlayerController*",
            category: "player",
            pat_str: "488b05${'} 4189be",
            pat: pattern!("488b05${'} 4189be"),
            is_member: false,
            resolve_desc: "rip_rel(mov rax, [rip+disp32])",
        },
        DwSpec {
            module: "client.dll",
            name: "dwPlantedC4",
            inferred_type: "CUtlVector<C_PlantedC4*>*",
            category: "entity",
            pat_str: "48392d${'} 75? 4989ae",
            pat: pattern!("48392d${'} 75? 4989ae"),
            is_member: false,
            resolve_desc: "rip_rel(cmp [rip+disp32], rbp)",
        },
        DwSpec {
            module: "client.dll",
            name: "dwPrediction",
            inferred_type: "CPrediction",
            category: "prediction",
            pat_str: "488d05${'} c3 cccccccccccccccc 405356 4154",
            pat: pattern!("488d05${'} c3 cccccccccccccccc 405356 4154"),
            is_member: false,
            resolve_desc: "rip_rel(lea rax, [rip+disp32])",
        },
        DwSpec {
            module: "client.dll",
            name: "dwSensitivity",
            inferred_type: "ConVarRef*",
            category: "input",
            pat_str: "488d0d${[8]'} 0f57c90f28f0",
            pat: pattern!("488d0d${[8]'} 0f57c90f28f0"),
            is_member: false,
            resolve_desc: "rip_rel(lea rcx, [rip+disp32]+8)",
        },
        DwSpec {
            module: "client.dll",
            name: "dwViewMatrix",
            inferred_type: "VMatrix (float[4][4])",
            category: "rendering",
            pat_str: "488d0d${'} 48c1e006",
            pat: pattern!("488d0d${'} 48c1e006"),
            is_member: false,
            resolve_desc: "rip_rel(lea rcx, [rip+disp32])",
        },
        DwSpec {
            module: "client.dll",
            name: "dwViewRender",
            inferred_type: "CViewRender*",
            category: "rendering",
            pat_str: "488905${'} 488bc8 4885c0",
            pat: pattern!("488905${'} 488bc8 4885c0"),
            is_member: false,
            resolve_desc: "rip_rel(mov [rip+disp32], rax)",
        },
        DwSpec {
            module: "client.dll",
            name: "dwWeaponC4",
            inferred_type: "C_C4*",
            category: "entity",
            pat_str: "488b15${'} 488b5c24? ffc0 8905${} 488bc6 488934ea 80be",
            pat: pattern!("488b15${'} 488b5c24? ffc0 8905${} 488bc6 488934ea 80be"),
            is_member: false,
            resolve_desc: "rip_rel(mov rdx, [rip+disp32])",
        },
        DwSpec {
            module: "engine2.dll",
            name: "dwBuildNumber",
            inferred_type: "uint32_t",
            category: "engine",
            pat_str: "8905${'} 488d0d${} ff15${} 488b0d",
            pat: pattern!("8905${'} 488d0d${} ff15${} 488b0d"),
            is_member: false,
            resolve_desc: "rip_rel(mov [rip+disp32], eax)",
        },
        DwSpec {
            module: "engine2.dll",
            name: "dwNetworkGameClient",
            inferred_type: "CNetworkGameClient*",
            category: "network",
            pat_str: "48893d${'} ff87",
            pat: pattern!("48893d${'} ff87"),
            is_member: false,
            resolve_desc: "rip_rel(mov [rip+disp32], rdi)",
        },
        DwSpec {
            module: "engine2.dll",
            name: "dwWindowWidth",
            inferred_type: "uint32_t",
            category: "rendering",
            pat_str: "8b05${'} 8907",
            pat: pattern!("8b05${'} 8907"),
            is_member: false,
            resolve_desc: "rip_rel(mov eax, [rip+disp32])",
        },
        DwSpec {
            module: "engine2.dll",
            name: "dwWindowHeight",
            inferred_type: "uint32_t",
            category: "rendering",
            pat_str: "8b05${'} 8903",
            pat: pattern!("8b05${'} 8903"),
            is_member: false,
            resolve_desc: "rip_rel(mov eax, [rip+disp32])",
        },
        DwSpec {
            module: "inputsystem.dll",
            name: "dwInputSystem",
            inferred_type: "CInputSystem*",
            category: "input",
            pat_str: "488905${'} 33c0",
            pat: pattern!("488905${'} 33c0"),
            is_member: false,
            resolve_desc: "rip_rel(mov [rip+disp32], rax)",
        },
        DwSpec {
            module: "matchmaking.dll",
            name: "dwGameTypes",
            inferred_type: "CGameTypes*",
            category: "game_rules",
            pat_str: "488d0d${'} ff90",
            pat: pattern!("488d0d${'} ff90"),
            is_member: false,
            resolve_desc: "rip_rel(lea rcx, [rip+disp32])",
        },
        DwSpec {
            module: "soundsystem.dll",
            name: "dwSoundSystem",
            inferred_type: "CSoundSystem*",
            category: "sound",
            pat_str: "488d0d${'} e8${} 488b0d${} [3] 4c8b82",
            pat: pattern!("488d0d${'} e8${} 488b0d${} [3] 4c8b82"),
            is_member: false,
            resolve_desc: "rip_rel(lea rcx, [rip+disp32])",
        },
    ];

    for spec in specs {
        let Ok(pe) = ctx.load_pe(spec.module) else {
            continue;
        };
        let Ok(view) = pe.pe_view() else {
            continue;
        };
        let mut save = vec![0u32; save_len(spec.pat)];
        if !view.scanner().finds_code(spec.pat, &mut save) {
            continue;
        }
        let rva = save[1] as u64;
        let sec = if spec.is_member {
            None
        } else {
            pe.section_of_rva(rva).map(|s| s.name.clone())
        };
        out.insert(
            (pe.name.clone(), spec.name.to_string()),
            GlobalObjectRecord {
                name: spec.name.to_string(),
                category: spec.category.to_string(),
                inferred_type: spec.inferred_type.to_string(),
                module: pe.name.clone(),
                rva: format!("0x{:X}", rva),
                rva_num: rva,
                section: sec,
                is_member_offset: spec.is_member,
                discovery_method: "pelite_pattern_scan".to_string(),
                pattern: Some(spec.pat_str.to_string()),
                resolve_method: spec.resolve_desc.to_string(),
                confidence: Confidence::Confirmed,
                source: DataSource::Pattern,
                build_version: build_version.to_string(),
                build_number,
                note: None,
            },
        );

        // Derived offsets matching `analysis/offsets.rs`:
        if spec.name == "dwPrediction" {
            insert_derived_client_offset(
                &pe,
                &view,
                rva,
                "dwLocalPlayerPawn",
                "C_CSPlayerPawn*",
                "player",
                pattern!("4c39b6u4 74? 4488be"),
                "4c39b6u4 74? 4488be",
                build_version,
                build_number,
                out,
            );
        } else if spec.name == "dwCSGOInput" {
            insert_derived_client_offset(
                &pe,
                &view,
                rva,
                "dwViewAngles",
                "QAngle",
                "input",
                pattern!("f2420f108428u4"),
                "f2420f108428u4",
                build_version,
                build_number,
                out,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn insert_derived_client_offset(
    pe: &PeImage,
    view: &PeView<'_>,
    base_rva: u64,
    name: &str,
    inferred_type: &str,
    category: &str,
    pat: &[Atom],
    pat_str: &str,
    build_version: &str,
    build_number: Option<u32>,
    out: &mut BTreeMap<(String, String), GlobalObjectRecord>,
) {
    let mut save = [0u32; 2];
    if view.scanner().finds_code(pat, &mut save) {
        let rva = base_rva + save[1] as u64;
        let sec = pe.section_of_rva(rva).map(|s| s.name.clone());
        out.insert(
            (pe.name.clone(), name.to_string()),
            GlobalObjectRecord {
                name: name.to_string(),
                category: category.to_string(),
                inferred_type: inferred_type.to_string(),
                module: pe.name.clone(),
                rva: format!("0x{:X}", rva),
                rva_num: rva,
                section: sec,
                is_member_offset: false,
                discovery_method: "pelite_derived_pattern".to_string(),
                pattern: Some(pat_str.to_string()),
                resolve_method: "base_singleton_rva + member_disp32".to_string(),
                confidence: Confidence::Confirmed,
                source: DataSource::Pattern,
                build_version: build_version.to_string(),
                build_number,
                note: None,
            },
        );
    }
}

fn infer_global_type_and_category(name: &str) -> (&'static str, &'static str) {
    let l = name.to_ascii_lowercase();
    if l.contains("entitysystem") || l.contains("entitylist") {
        ("CGameEntitySystem*", "entity")
    } else if l.contains("localplayer") {
        ("CCSPlayerController*", "player")
    } else if l.contains("globalvars") {
        ("CGlobalVarsBase*", "global_vars")
    } else if l.contains("gamerules") {
        ("C_CSGameRules*", "game_rules")
    } else if l.contains("csgoinput") {
        ("CCSGOInput*", "input")
    } else if l.contains("viewrender") || l.contains("viewmatrix") || l.contains("swapchain") {
        ("void*", "rendering")
    } else if l.contains("schema") {
        ("CSchemaSystem*", "schema")
    } else if l.contains("panorama") || l.contains("uiengine") {
        ("CUIEngine*", "panorama")
    } else if l.contains("sound") {
        ("CSoundSystem*", "sound")
    } else if l.contains("network") {
        ("CNetworkGameClient*", "network")
    } else if l.contains("cvar") {
        ("CCvar*", "convars")
    } else if l.contains("anim") {
        ("CAnimationSystem*", "animation")
    } else if l.contains("material") {
        ("CMaterialSystem2*", "material")
    } else if l.contains("scene") {
        ("CSceneSystem*", "scene")
    } else if l.contains("resource") {
        ("CResourceSystem*", "resource")
    } else if l.contains("prediction") {
        ("CPrediction*", "prediction")
    } else if l.contains("glow") {
        ("CGlowObjectManager*", "rendering")
    } else {
        ("void*", "engine")
    }
}

fn render_globals_hpp(dump: &GlobalsDump) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Generated by cs2-sdk GlobalObjectsCollector (build {})",
        dump.build_version
    );
    let _ = writeln!(
        out,
        "// {} global objects ({} confirmed) across {} modules",
        dump.total_globals,
        dump.confirmed_globals,
        dump.modules.len()
    );
    let _ = writeln!(out, "#pragma once\n");
    let _ = writeln!(out, "#include <cstddef>");
    let _ = writeln!(out, "#include <cstdint>\n");
    let _ = writeln!(out, "namespace cs2_research::globals {{\n");

    let mut by_mod: BTreeMap<&str, Vec<&GlobalObjectRecord>> = BTreeMap::new();
    for g in &dump.globals {
        by_mod.entry(g.module.as_str()).or_default().push(g);
    }
    for (mod_name, list) in by_mod {
        let ns = mod_name
            .trim_end_matches(".dll")
            .replace(['.', '-'], "_")
            .to_ascii_lowercase();
        let _ = writeln!(out, "namespace {ns} {{");
        for g in list {
            let ident: String = g
                .name
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            let sec = g.section.as_deref().unwrap_or("offset");
            let _ = writeln!(
                out,
                "    inline constexpr std::uintptr_t {ident} = {}; // type={} section={} [{} / {}]",
                g.rva,
                g.inferred_type,
                sec,
                g.confidence.as_str(),
                g.source.as_str()
            );
        }
        let _ = writeln!(out, "}} // namespace {ns}\n");
    }

    let _ = writeln!(out, "}} // namespace cs2_research::globals");
    out
}
