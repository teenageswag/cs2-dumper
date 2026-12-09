//! Core CS2 SDK dump & schema-diagnostics execution pipeline.
//!
//! Shared between the interactive TUI (runs in a background thread with events
//! streamed over [`crate::ui::UiEvent`]) and headless `--run` CLI execution.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use chrono::Local;
use log::LevelFilter;
use memflow::prelude::v1::*;
use serde_json::json;
use simplelog::*;

use crate::binary::GameInstall;
use crate::collectors::{CollectorContext, CollectorRunner, CollectorSelection, DumpMode};
use crate::config::AppConfig;
use crate::events::{CancelToken, DumpEvent, SoundCue};
use crate::provenance::VersionedOverrides;
use crate::{analysis, checks, patterns, sdk};

/// Summary returned after a dump run completes.
#[derive(Clone, Debug)]
pub struct DumpOutcome {
    pub exit_code: i32,
    pub all_ok: bool,
    pub build_number: Option<u32>,
    pub output_dir: PathBuf,
    pub files_emitted: usize,
    pub patterns_found: usize,
    pub patterns_total: usize,
    pub classes_count: usize,
    pub enums_count: usize,
    pub methods_count: usize,
    pub interfaces_count: usize,
    pub checks_ok: bool,
}

/// Run the schema diagnostics pass (`--diagnose-schemas`) and save
/// `<output>/.state/schema_diagnostics.json`.
pub fn run_diagnose_schemas(
    cfg: &AppConfig,
    to_terminal: bool,
    cancel: &CancelToken,
    emit: &mut dyn FnMut(DumpEvent),
) -> Result<analysis::SchemaDiagnostics> {
    cancel.check()?;
    let out_dir = &cfg.output;
    let state_dir = out_dir.join(".state");
    fs::create_dir_all(&state_dir)
        .with_context(|| format!("failed to create {}", state_dir.display()))?;

    init_logging(out_dir, cfg.verbosity.to_level_filter(), to_terminal)?;

    emit(DumpEvent::Section("Attach".into()));
    let mut os = build_os(cfg)?;
    cancel.check()?;
    let mut process = os
        .process_by_name(&cfg.process_name)
        .with_context(|| format!("process '{}' not found", cfg.process_name))?;
    let pid = process.info().pid;
    emit(DumpEvent::Ok(format!(
        "attached to {} (pid {})",
        cfg.process_name, pid
    )));

    cancel.check()?;
    emit(DumpEvent::Section("Schema Diagnostics".into()));
    let diag = analysis::diagnose_schemas(&mut process)?;
    cancel.check()?;
    emit(DumpEvent::Kv {
        key: "Registrations".into(),
        value: diag.registration_count.to_string(),
    });
    emit(DumpEvent::Kv {
        key: "Type scopes".into(),
        value: diag.type_scopes.len().to_string(),
    });
    for ts in &diag.type_scopes {
        emit(DumpEvent::Ok(format!(
            "[{}] {} @ {} (classes={}, enums={}, global_scope={})",
            ts.index, ts.name, ts.addr, ts.class_count, ts.enum_count, ts.global_scope_addr
        )));
    }
    emit(DumpEvent::Kv {
        key: "Global scopes".into(),
        value: diag.global_scopes.len().to_string(),
    });
    for gs in &diag.global_scopes {
        emit(DumpEvent::Ok(format!(
            "global '{}' @ {} (classes={}, enums={})",
            gs.name, gs.addr, gs.class_count, gs.enum_count
        )));
    }
    emit(DumpEvent::Kv {
        key: "Cross-module/multi bases".into(),
        value: diag.cross_module_or_multi_bases.len().to_string(),
    });
    let diag_path = state_dir.join("schema_diagnostics.json");
    fs::write(&diag_path, serde_json::to_string_pretty(&diag)?)?;
    emit(DumpEvent::Ok(format!("wrote {}", diag_path.display())));
    Ok(diag)
}

/// Execute the full CS2 SDK dump pipeline using `cfg`.
pub fn run_dump(
    cfg: &AppConfig,
    to_terminal: bool,
    cancel: &CancelToken,
    emit: &mut dyn FnMut(DumpEvent),
) -> Result<DumpOutcome> {
    cancel.check()?;
    if to_terminal {
        emit(DumpEvent::Banner);
    }
    emit(DumpEvent::Cue(SoundCue::Start));

    let now = Local::now();
    let out_dir = cfg.output.clone();
    let state_dir = out_dir.join(".state");
    fs::create_dir_all(&out_dir)
        .with_context(|| format!("failed to create {}", out_dir.display()))?;
    fs::create_dir_all(&state_dir)
        .with_context(|| format!("failed to create {}", state_dir.display()))?;

    init_logging(&out_dir, cfg.verbosity.to_level_filter(), to_terminal)?;

    let emit_opts = cfg.emit_options();

    emit(DumpEvent::Section("Session".into()));
    emit(DumpEvent::Kv {
        key: "Timestamp".into(),
        value: now.format("%Y-%m-%d %H:%M:%S").to_string(),
    });
    emit(DumpEvent::Kv {
        key: "Mode".into(),
        value: if cfg.header_only {
            "header-only (.h)"
        } else {
            "split (.h + .cpp)"
        }
        .into(),
    });
    emit(DumpEvent::Kv {
        key: "Classes".into(),
        value: if cfg.per_class_headers {
            "per-class headers"
        } else {
            "compact per-module headers"
        }
        .into(),
    });
    emit(DumpEvent::Kv {
        key: "Output".into(),
        value: out_dir.display().to_string(),
    });
    emit(DumpEvent::Kv {
        key: "Process".into(),
        value: cfg.process_name.clone(),
    });
    emit(DumpEvent::Kv {
        key: "Offsets".into(),
        value: if cfg.skip_offsets {
            "skipped"
        } else {
            "enabled"
        }
        .into(),
    });
    emit(DumpEvent::Kv {
        key: "Patterns".into(),
        value: if cfg.skip_patterns {
            "skipped"
        } else {
            "enabled"
        }
        .into(),
    });

    cancel.check()?;
    let run_static_only = match cfg.mode {
        DumpMode::Static => true,
        DumpMode::Live => false,
        DumpMode::Auto => {
            cfg.connector.is_none()
                && !crate::process_probe::probe_process(&cfg.process_name).running
        }
    };

    if run_static_only {
        return run_static_dump(cfg, &out_dir, &now, cancel, emit);
    }

    emit(DumpEvent::Section("Attach".into()));
    let mut os = build_os(cfg)?;
    cancel.check()?;
    let mut process = os
        .process_by_name(&cfg.process_name)
        .with_context(|| format!("process '{}' not found", cfg.process_name))?;
    let pid = process.info().pid;
    emit(DumpEvent::Ok(format!(
        "attached to {} (pid {})",
        cfg.process_name, pid
    )));

    // --- stage 1: offsets, interfaces, schemas, vtables --------------------
    let mut offsets_ok = true;
    let mut build_number: Option<u32> = None;
    let mut analysis_result: Option<analysis::AnalysisResult> = None;

    if !cfg.skip_offsets {
        cancel.check()?;
        emit(DumpEvent::Section(
            "Offsets, interfaces, schemas, vtables".into(),
        ));
        emit(DumpEvent::Cue(SoundCue::Step));
        match analysis::analyze_all(&mut process, cancel) {
            Ok(result) => {
                emit(DumpEvent::Ok(format!(
                    "interfaces: {} across {} modules",
                    result.interfaces.values().map(|v| v.len()).sum::<usize>(),
                    result.interfaces.len()
                )));
                emit(DumpEvent::Ok(format!(
                    "offsets: {} across {} modules",
                    result.offsets.values().map(|v| v.len()).sum::<usize>(),
                    result.offsets.len()
                )));
                let (cc, ec) = result
                    .schemas
                    .values()
                    .fold((0, 0), |(c, e), (cv, ev)| (c + cv.len(), e + ev.len()));
                emit(DumpEvent::Ok(format!(
                    "schemas: {} classes, {} enums across {} modules",
                    cc,
                    ec,
                    result.schemas.len()
                )));

                build_number = result.offsets.iter().find_map(|(mname, offs)| {
                    let m = process.module_by_name(mname).ok()?;
                    let o = offs.iter().find(|(n, _)| *n == "dwBuildNumber")?.1;
                    process.read::<u32>(m.base + o).data_part().ok()
                });

                let total_vts: usize = result.vtables.values().map(|m| m.len()).sum();
                let total_methods: usize = result
                    .vtables
                    .values()
                    .flat_map(|m| m.values())
                    .map(|i| i.methods.len())
                    .sum();
                let total_rtti: usize = result
                    .vtables
                    .values()
                    .flat_map(|m| m.values())
                    .filter(|i| i.rtti_class.is_some())
                    .count();
                if total_vts > 0 {
                    emit(DumpEvent::Ok(format!(
                        "vtables: {} interfaces, {} method slots, {} RTTI class names",
                        total_vts, total_methods, total_rtti
                    )));
                }

                analysis_result = Some(result);
            }
            Err(e) if crate::events::is_cancelled_error(&e) => return Err(e),
            Err(e) => {
                offsets_ok = false;
                emit(DumpEvent::Err(format!("offsets pass failed: {}", e)));
            }
        }
    }

    // --- stage 2: patterns + internal state for self-healing ---------------
    let mut sigs_ok = true;
    let mut sig_report: Option<patterns::PatternReport> = None;

    if !cfg.skip_patterns {
        cancel.check()?;
        emit(DumpEvent::Section(
            "Patterns (PE/section aware + iced-x86 synthesizer)".into(),
        ));
        emit(DumpEvent::Cue(SoundCue::Step));

        let prev_base = cfg.previous.clone().unwrap_or_else(|| state_dir.clone());
        let prev_file = resolve_previous_patterns_path(&prev_base);
        let previous = patterns::load_previous(&prev_file);
        match &previous {
            Some(p) => emit(DumpEvent::Kv {
                key: "Previous dump".into(),
                value: format!(
                    "{} ({} entries with prologues)",
                    prev_file.display(),
                    p.len()
                ),
            }),
            None => emit(DumpEvent::Kv {
                key: "Previous dump".into(),
                value: "none (self-healing off)".into(),
            }),
        }

        match patterns::scan_all(
            &mut process,
            patterns::database::CS2_PATTERNS,
            previous.as_ref(),
            cancel,
            emit,
        ) {
            Ok(report) => {
                emit(DumpEvent::Ok(format!(
                    "{}/{} patterns resolved across {} module(s)",
                    report.found,
                    report.total,
                    report.modules.len()
                )));

                let healed: Vec<&str> = report
                    .hits
                    .iter()
                    .filter(|h| h.healed_from.is_some())
                    .map(|h| h.name.as_str())
                    .collect();
                if !healed.is_empty() {
                    emit(DumpEvent::Warn(format!(
                        "{} pattern(s) re-anchored from previous prologues: {} — run `py tools/verify/heal.py --apply` to update database.rs",
                        healed.len(),
                        healed.join(", ")
                    )));
                }

                let patterns_json_str = format_found_patterns(&report);
                fs::write(state_dir.join("patterns.json"), &patterns_json_str)?;

                sig_report = Some(report);
            }
            Err(e) if crate::events::is_cancelled_error(&e) => return Err(e),
            Err(e) => {
                sigs_ok = false;
                emit(DumpEvent::Err(format!("patterns pass failed: {}", e)));
            }
        }
    }

    // --- stage 3: vtable name recovery + interface class collection --------
    cancel.check()?;
    let mut iface_classes: Vec<analysis::IfaceClass> = Vec::new();
    if let Some(result) = analysis_result.as_mut() {
        if let Some(sig) = sig_report.as_ref() {
            analysis::recover_names(&mut result.vtables, &sig.hits);
        }

        if !result.vtables.is_empty() {
            iface_classes = result
                .vtables
                .iter()
                .flat_map(|(module, ifaces)| {
                    ifaces.iter().map(move |(iface, info)| {
                        let methods = info
                            .methods
                            .iter()
                            .enumerate()
                            .map(|(idx, m)| analysis::IfaceMethod {
                                index: idx,
                                name: m.name.clone(),
                            })
                            .collect();
                        analysis::IfaceClass {
                            module: module.clone(),
                            iface_name: iface.clone(),
                            rtti_class: info.rtti_class.clone(),
                            methods,
                            manual: false,
                        }
                    })
                })
                .collect();

            if let Some(sig) = sig_report.as_ref() {
                let discovered = analysis::manual_iface::discover(&mut process, sig);
                iface_classes.extend(discovered);
            }
        }
    }

    // --- stage 4: protobuf layout verification table (after patterns) ------
    cancel.check()?;
    let protobufs = analysis::protobufs(&mut process).unwrap_or_default();

    // --- stage 5: direct C++23 SDK generation ------------------------------
    cancel.check()?;
    let mut sdk_ok = true;
    let mut sdk_summary = json!(null);
    let mut build_report_json = json!(null);
    let mut files_emitted = 0usize;
    let mut classes_count = 0usize;
    let mut enums_count = 0usize;
    let mut methods_count = 0usize;
    let mut interfaces_count = 0usize;

    emit(DumpEvent::Section("C++23 SDK generation".into()));
    emit(DumpEvent::Cue(SoundCue::Step));

    let overrides = sdk::NameOverrides::load_file(&cfg.overrides).unwrap_or_else(|e| {
        emit(DumpEvent::Warn(format!(
            "failed to load {}: {}",
            cfg.overrides.display(),
            e
        )));
        sdk::NameOverrides::empty()
    });
    let mut names_lock = sdk::NamesLock::load_file(&cfg.names_lock).unwrap_or_else(|e| {
        emit(DumpEvent::Warn(format!(
            "failed to load {}: {}",
            cfg.names_lock.display(),
            e
        )));
        sdk::NamesLock::empty()
    });
    let methods_cfg = sdk::MethodsConfig::load_file(&cfg.methods).unwrap_or_else(|e| {
        emit(DumpEvent::Warn(format!(
            "failed to load {}: {}",
            cfg.methods.display(),
            e
        )));
        sdk::MethodsConfig::empty()
    });

    let empty_schemas = analysis::SchemaMap::new();
    let schema_map = analysis_result
        .as_ref()
        .map(|r| &r.schemas)
        .unwrap_or(&empty_schemas);
    let vtable_map = analysis_result.as_ref().map(|r| &r.vtables);

    let model = sdk::build_model(
        schema_map,
        sig_report.as_ref(),
        vtable_map,
        &iface_classes,
        &overrides,
        &mut names_lock,
        &methods_cfg,
        build_number,
    );

    cancel.check()?;
    clean_generated_sdk_dir(&out_dir);

    match sdk::write_sdk(&out_dir, &model, emit_opts) {
        Ok(file_count) => {
            files_emitted = file_count;
            classes_count = model.modules.values().map(|m| m.classes.len()).sum();
            enums_count = model.modules.values().map(|m| m.enums.len()).sum();
            methods_count = model
                .modules
                .values()
                .flat_map(|m| m.classes.iter())
                .map(|c| c.methods.len())
                .sum();
            interfaces_count = model.interfaces.len();
            emit(DumpEvent::Ok(format!(
                "SDK emitted: {} files ({} modules, {} classes, {} enums, {} methods, {} interfaces)",
                file_count,
                model.modules.len(),
                classes_count,
                enums_count,
                methods_count,
                interfaces_count
            )));
            if !model.report.out_of_bounds_fields.is_empty() {
                emit(DumpEvent::Warn(format!(
                    "{} field(s) have offset >= k_size (see manifest.json build_report)",
                    model.report.out_of_bounds_fields.len()
                )));
            }
            if !model.report.skipped_methods.is_empty() {
                emit(DumpEvent::Warn(format!(
                    "{} method(s) skipped (see manifest.json build_report)",
                    model.report.skipped_methods.len()
                )));
            }
            if let Err(e) = names_lock.save_file(&cfg.names_lock) {
                emit(DumpEvent::Warn(format!(
                    "failed to save {}: {}",
                    cfg.names_lock.display(),
                    e
                )));
            }
            sdk_summary = json!({
                "files": file_count,
                "header_only": emit_opts.header_only,
                "per_class_headers": emit_opts.per_class_headers,
                "include_logger": emit_opts.include_logger,
                "enable_logging": emit_opts.enable_logging,
                "modules": model.modules.len(),
                "classes": classes_count,
                "enums": enums_count,
                "methods": methods_count,
                "interfaces": interfaces_count,
            });
            build_report_json = serde_json::to_value(&model.report).unwrap_or(json!(null));
        }
        Err(e) => {
            sdk_ok = false;
            emit(DumpEvent::Err(format!("SDK emitter failed: {}", e)));
        }
    }

    // --- self-checks + .state/status.json ----------------------------------
    cancel.check()?;
    emit(DumpEvent::Section("Self-checks".into()));
    let checks_ok = match checks::run(
        &mut process,
        &out_dir,
        &now.to_rfc3339(),
        build_number,
        sig_report.as_ref(),
        analysis_result.as_ref().map(|r| &r.offsets),
        &protobufs,
        emit,
    ) {
        Ok(ok) => ok,
        Err(e) => {
            emit(DumpEvent::Warn(format!("self-checks could not run: {}", e)));
            true
        }
    };

    // --- modular collectors (direct unified SDK enrichment) ----------------
    let mut research_summary_json = json!(null);
    if !cfg.no_research {
        cancel.check()?;
        emit(DumpEvent::Section("Extended SDK Collectors".into()));
        let collector_dir = cfg
            .research_output
            .clone()
            .unwrap_or_else(|| out_dir.clone());
        let install = GameInstall::discover(cfg.game_dir.as_deref()).ok();
        let build_tag = install
            .as_ref()
            .and_then(|i| i.steam_inf.as_ref())
            .and_then(|s| s.build_tag())
            .or_else(|| build_number.map(|b| b.to_string()));
        let ver_overrides =
            VersionedOverrides::load_for_build(&cfg.overrides_dir, build_tag.as_deref())
                .unwrap_or_default();
        let mut rctx = CollectorContext::new(DumpMode::Live, install, ver_overrides);
        rctx.emit_json = cfg.emit_json;
        rctx.live_build_number = build_number;
        if let Ok(mlist) = process.module_list() {
            for m in mlist {
                rctx.live_module_bases
                    .insert(m.name.to_string().to_ascii_lowercase(), m.base.to_umem());
            }
        }
        rctx.live_analysis = analysis_result;
        rctx.live_patterns = sig_report.as_ref().cloned();
        rctx.live_protobufs = Some(protobufs);
        let selection = CollectorSelection::from_lists(&cfg.collectors, &cfg.skip_collectors)
            .unwrap_or_default();
        let runner = CollectorRunner::new();
        match runner.run(&mut rctx, &selection, &collector_dir, cancel, emit) {
            Ok(summary) => {
                files_emitted += summary.total_files_exported;
                if collector_dir == out_dir {
                    let _ = emit_sdk_extended_header(&out_dir);
                }
                research_summary_json = serde_json::to_value(&summary).unwrap_or(json!(null));
            }
            Err(e) if crate::events::is_cancelled_error(&e) => return Err(e),
            Err(e) => {
                emit(DumpEvent::Warn(format!(
                    "extended collector pass failed: {}",
                    e
                )));
            }
        }
    }

    // --- optional manifest.json (only when `--json` is enabled) ------------
    let (patterns_found, patterns_total) = sig_report
        .as_ref()
        .map(|r| (r.found, r.total))
        .unwrap_or((0, 0));
    if cfg.emit_json {
        let sig_counts = sig_report
            .as_ref()
            .map(|r| json!({ "found": r.found, "total": r.total }))
            .unwrap_or(json!(null));

        let module_names = list_loaded_module_names(&mut process);

        let manifest = json!({
            "generated_at": now.to_rfc3339(),
            "mode": "live",
            "process": cfg.process_name,
            "header_only": emit_opts.header_only,
            "per_class_headers": emit_opts.per_class_headers,
            "include_logger": emit_opts.include_logger,
            "enable_logging": emit_opts.enable_logging,
            "build_number": build_number,
            "modules": module_names,
            "offsets_ok": offsets_ok,
            "signatures_ok": sigs_ok,
            "sdk_ok": sdk_ok,
            "checks_ok": checks_ok,
            "signature_counts": sig_counts,
            "sdk_counts": sdk_summary,
            "build_report": build_report_json,
            "collectors": research_summary_json,
        });
        let data_dir = out_dir.join("data");
        fs::create_dir_all(&data_dir)?;
        fs::write(
            data_dir.join("manifest.json"),
            serde_json::to_string_pretty(&manifest)?,
        )?;
    }

    // --- summary -----------------------------------------------------------
    emit(DumpEvent::Section("Summary".into()));
    emit(DumpEvent::Kv {
        key: "Output dir".into(),
        value: out_dir.display().to_string(),
    });
    if !cfg.skip_offsets {
        emit(DumpEvent::Kv {
            key: "Offsets".into(),
            value: if offsets_ok { "ok" } else { "FAIL" }.into(),
        });
    }
    if !cfg.skip_patterns {
        match &sig_report {
            Some(r) => emit(DumpEvent::Kv {
                key: "Patterns".into(),
                value: format!("{} / {}", r.found, r.total),
            }),
            None => emit(DumpEvent::Kv {
                key: "Patterns".into(),
                value: "FAIL".into(),
            }),
        }
    }
    emit(DumpEvent::Kv {
        key: "SDK".into(),
        value: if sdk_ok { "ok" } else { "FAIL" }.into(),
    });
    if let Some(bn) = build_number {
        emit(DumpEvent::Kv {
            key: "Build number".into(),
            value: bn.to_string(),
        });
    }
    if !cfg.skip_patterns {
        emit(DumpEvent::Kv {
            key: "Self-checks".into(),
            value: if checks_ok {
                "ok"
            } else {
                "FAIL (see .state/status.json)"
            }
            .into(),
        });
    }

    emit(DumpEvent::Divider);
    let all_ok = offsets_ok && sigs_ok && sdk_ok && checks_ok;
    let build = build_number
        .map(|b| format!("build {b}"))
        .unwrap_or_else(|| "unknown build".into());
    if all_ok {
        emit(DumpEvent::Cue(SoundCue::Success));
        emit(DumpEvent::Done {
            ok: true,
            msg: format!(
                "Dump complete for {build} — written to {}",
                out_dir.display()
            ),
        });
    } else {
        emit(DumpEvent::Cue(SoundCue::Failure));
        emit(DumpEvent::Done {
            ok: false,
            msg: format!(
                "Dump for {build} failed a check — see cs2-sdk.log in {}",
                out_dir.display()
            ),
        });
    }

    Ok(DumpOutcome {
        exit_code: if all_ok { 0 } else { 1 },
        all_ok,
        build_number,
        output_dir: out_dir,
        files_emitted,
        patterns_found,
        patterns_total,
        classes_count,
        enums_count,
        methods_count,
        interfaces_count,
        checks_ok,
    })
}

/// Static/offline dump pipeline — analyzes CS2 DLLs, VPKs, and `steam.inf`
/// without requiring a running `cs2.exe` process.
fn run_static_dump(
    cfg: &AppConfig,
    out_dir: &Path,
    now: &chrono::DateTime<Local>,
    cancel: &CancelToken,
    emit: &mut dyn FnMut(DumpEvent),
) -> Result<DumpOutcome> {
    cancel.check()?;
    emit(DumpEvent::Section("Static CS2 Installation Discovery".into()));
    let install = GameInstall::discover(cfg.game_dir.as_deref())?;
    let build_tag = install
        .steam_inf
        .as_ref()
        .and_then(|s| s.build_tag());
    let build_number = install
        .steam_inf
        .as_ref()
        .and_then(|s| s.client_version.as_deref())
        .and_then(|v| v.parse::<u32>().ok());

    emit(DumpEvent::Kv {
        key: "Game dir".into(),
        value: install.game_dir.display().to_string(),
    });
    emit(DumpEvent::Kv {
        key: "Build tag".into(),
        value: build_tag.clone().unwrap_or_else(|| "unknown".into()),
    });
    emit(DumpEvent::Kv {
        key: "DLLs found".into(),
        value: install.dll_paths.len().to_string(),
    });
    emit(DumpEvent::Kv {
        key: "VPK dirs".into(),
        value: install.vpk_dirs.len().to_string(),
    });

    let ver_overrides =
        VersionedOverrides::load_for_build(&cfg.overrides_dir, build_tag.as_deref())
            .unwrap_or_else(|e| {
                emit(DumpEvent::Warn(format!(
                    "failed to load overrides from {}: {}",
                    cfg.overrides_dir.display(),
                    e
                )));
                VersionedOverrides::default()
            });

    let mut ctx = CollectorContext::new(DumpMode::Static, Some(install.clone()), ver_overrides);
    ctx.emit_json = cfg.emit_json;
    let baseline = PathBuf::from("include");
    if baseline.is_dir() {
        ctx.baseline_dir = Some(baseline);
    }

    clean_generated_sdk_dir(out_dir);

    let collector_dir = cfg
        .research_output
        .clone()
        .unwrap_or_else(|| out_dir.to_path_buf());
    let selection = CollectorSelection::from_lists(&cfg.collectors, &cfg.skip_collectors)?;

    emit(DumpEvent::Section("Static Collectors".into()));
    emit(DumpEvent::Cue(SoundCue::Step));
    let runner = CollectorRunner::new();
    let summary = runner.run(&mut ctx, &selection, &collector_dir, cancel, emit)?;

    // Build and emit the unified C++23 SDK (`sdk.h`, `core/`, `patterns/`, `interfaces/`,
    // `structs/`, `classes/modules/`, `functions/`, `convars/`) directly into `out_dir`!
    emit(DumpEvent::Section("C++23 SDK generation (static)".into()));
    emit(DumpEvent::Cue(SoundCue::Step));

    let overrides = sdk::NameOverrides::load_file(&cfg.overrides).unwrap_or_else(|_| sdk::NameOverrides::empty());
    let mut names_lock = sdk::NamesLock::load_file(&cfg.names_lock).unwrap_or_else(|_| sdk::NamesLock::empty());
    let methods_cfg = sdk::MethodsConfig::load_file(&cfg.methods).unwrap_or_else(|_| sdk::MethodsConfig::empty());

    let schema_map = ctx
        .schemas_dump
        .as_ref()
        .map(|s| s.to_schema_map())
        .unwrap_or_default();
    let vtable_map = ctx.vtables_dump.as_ref().map(|v| v.to_vtable_map());
    let iface_classes = ctx
        .vtables_dump
        .as_ref()
        .map(|v| v.to_iface_classes())
        .unwrap_or_default();
    let sig_report = if cfg.skip_patterns {
        None
    } else {
        Some(ctx.build_static_pattern_report())
    };
    let effective_build = summary.build_number.or(build_number);

    let model = sdk::build_model(
        &schema_map,
        sig_report.as_ref(),
        vtable_map.as_ref(),
        &iface_classes,
        &overrides,
        &mut names_lock,
        &methods_cfg,
        effective_build,
    );

    let mut sdk_files_emitted = 0usize;
    let mut classes_count = 0usize;
    let mut enums_count = 0usize;
    let mut methods_count = 0usize;
    let mut interfaces_count = 0usize;
    let mut sdk_ok = true;

    let emit_opts = cfg.emit_options();
    match sdk::write_sdk(out_dir, &model, emit_opts) {
        Ok(file_count) => {
            sdk_files_emitted = file_count;
            classes_count = model.modules.values().map(|m| m.classes.len()).sum();
            enums_count = model.modules.values().map(|m| m.enums.len()).sum();
            methods_count = model
                .modules
                .values()
                .flat_map(|m| m.classes.iter())
                .map(|c| c.methods.len())
                .sum();
            interfaces_count = model.interfaces.len();
            if collector_dir.as_path() == out_dir {
                let _ = emit_sdk_extended_header(out_dir);
            }
            emit(DumpEvent::Ok(format!(
                "SDK emitted: {} files ({} modules, {} classes, {} enums, {} methods, {} interfaces)",
                file_count,
                model.modules.len(),
                classes_count,
                enums_count,
                methods_count,
                interfaces_count
            )));
        }
        Err(e) => {
            sdk_ok = false;
            emit(DumpEvent::Err(format!("SDK emitter failed: {}", e)));
        }
    }

    let any_error = !sdk_ok || summary.collectors.iter().any(|c| c.status == "error");
    let (patterns_found, patterns_total) = sig_report
        .as_ref()
        .map(|r| (r.found, r.total))
        .unwrap_or((0, 0));

    if cfg.emit_json {
        let module_names: Vec<String> = install.dll_paths.keys().cloned().collect();
        let manifest = json!({
            "generated_at": now.to_rfc3339(),
            "mode": "static",
            "game_dir": install.game_dir.display().to_string(),
            "build_version": summary.build_version,
            "build_number": effective_build,
            "modules": module_names,
            "patterns": { "found": patterns_found, "total": patterns_total },
            "sdk_counts": {
                "files": sdk_files_emitted,
                "classes": classes_count,
                "enums": enums_count,
                "methods": methods_count,
                "interfaces": interfaces_count,
            },
            "collectors": summary,
        });
        let data_dir = out_dir.join("data");
        fs::create_dir_all(&data_dir)?;
        fs::write(
            data_dir.join("manifest.json"),
            serde_json::to_string_pretty(&manifest)?,
        )?;
    }

    let total_files = sdk_files_emitted + summary.total_files_exported;
    let ok = !any_error;
    emit(DumpEvent::Divider);
    emit(DumpEvent::Cue(if ok {
        SoundCue::Success
    } else {
        SoundCue::Failure
    }));
    emit(DumpEvent::Done {
        ok,
        msg: format!(
            "Unified static SDK complete for build {} — {} file(s) written to {}",
            summary.build_version,
            total_files,
            out_dir.display()
        ),
    });

    Ok(DumpOutcome {
        exit_code: if ok { 0 } else { 1 },
        all_ok: ok,
        build_number: effective_build,
        output_dir: out_dir.to_path_buf(),
        files_emitted: total_files,
        patterns_found,
        patterns_total,
        classes_count,
        enums_count,
        methods_count,
        interfaces_count,
        checks_ok: ok,
    })
}

/// Emit `<out>/sdk_extended.h` indexing all extended collector headers present in `out_dir`
/// and include it cleanly from `<out>/sdk.h`.
fn emit_sdk_extended_header(out_dir: &Path) -> Result<()> {
    let mut ext = String::with_capacity(1024);
    ext.push_str("// Generated by cs2-sdk (do not edit)\n");
    ext.push_str("// Extended Source 2 SDK subsystems integrated into the unified sdk/ tree.\n");
    ext.push_str("#pragma once\n\n");

    let direct_headers = [
        "metadata/build_info.h",
        "globals/globals.h",
        "interfaces/vtables.h",
        "functions/catalog.h",
        "convars/convars_dump.h",
        "resources/items_game.h",
        "network/protobufs.h",
    ];
    let mut any = false;
    for rel in direct_headers {
        if out_dir.join(rel).is_file() {
            ext.push_str(&format!("#include \"{rel}\"\n"));
            any = true;
        }
    }

    if out_dir.join("structs/engine/all.h").is_file() {
        ext.push_str("\n// Opt-in full non-Schema engine class layouts (~6400 structs across 16 subsystems).\n");
        ext.push_str("// You can also #include individual headers directly, e.g. \"structs/engine/client.h\".\n");
        ext.push_str("#ifdef CS2_SDK_INCLUDE_ENGINE_STRUCTS\n");
        ext.push_str("#include \"structs/engine/all.h\"\n");
        ext.push_str("#endif\n");
        any = true;
    }

    if out_dir.join("rtti/hierarchy.h").is_file() {
        ext.push_str("\n// Opt-in full MSVC RTTI class hierarchy overview.\n");
        ext.push_str("#ifdef CS2_SDK_INCLUDE_RTTI\n");
        ext.push_str("#include \"rtti/hierarchy.h\"\n");
        ext.push_str("#endif\n");
        any = true;
    }

    if !any {
        return Ok(());
    }

    fs::write(out_dir.join("sdk_extended.h"), &ext)?;

    let sdk_h_path = out_dir.join("sdk.h");
    if sdk_h_path.is_file() {
        let mut sdk_h = fs::read_to_string(&sdk_h_path)?;
        if !sdk_h.contains("#include \"sdk_extended.h\"") {
            if !sdk_h.ends_with('\n') {
                sdk_h.push('\n');
            }
            sdk_h.push_str("\n// Extended Source 2 subsystems (globals, vtables, catalog, convars, items_game, protobufs, engine structs)\n");
            sdk_h.push_str("#include \"sdk_extended.h\"\n");
            fs::write(&sdk_h_path, sdk_h)?;
        }
    }
    Ok(())
}

/// Remove previously generated SDK files/folders inside `out_dir` while
/// preserving `.state/` and `cs2-sdk.log`.
fn clean_generated_sdk_dir(out_dir: &Path) {
    let Ok(entries) = fs::read_dir(out_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == ".state" || name_str == "cs2-sdk.log" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            let _ = fs::remove_dir_all(&path);
        } else {
            let _ = fs::remove_file(&path);
        }
    }
}

pub fn resolve_previous_patterns_path(base: &Path) -> PathBuf {
    let direct = base.join("patterns.json");
    if direct.exists() {
        return direct;
    }
    let state = base.join(".state").join("patterns.json");
    if state.exists() {
        return state;
    }
    direct
}

fn build_os(cfg: &AppConfig) -> Result<OsInstanceArcBox<'static>> {
    let conn_args = cfg
        .connector_args
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(ConnectorArgs::from_str)
        .transpose()
        .map_err(|e| anyhow::anyhow!("invalid connector args: {}", e))?
        .unwrap_or_default();

    match cfg.connector.as_deref().filter(|s| !s.trim().is_empty()) {
        Some(conn) => {
            let mut inventory = Inventory::scan();
            Ok(inventory
                .builder()
                .connector(conn)
                .args(conn_args)
                .os("win32")
                .build()?)
        }
        None => {
            #[cfg(windows)]
            {
                Ok(memflow_native::create_os(
                    &OsArgs::default(),
                    LibArc::default(),
                )?)
            }
            #[cfg(not(windows))]
            {
                anyhow::bail!("no connector specified and no native backend on this platform")
            }
        }
    }
}

fn init_logging(out_dir: &Path, term_level: LevelFilter, to_terminal: bool) -> Result<()> {
    let mut loggers: Vec<Box<dyn SharedLogger>> = Vec::new();
    if to_terminal {
        loggers.push(TermLogger::new(
            term_level,
            Config::default(),
            TerminalMode::Mixed,
            ColorChoice::Auto,
        ));
    }
    if let Ok(file) = File::create(out_dir.join("cs2-sdk.log")) {
        loggers.push(WriteLogger::new(LevelFilter::Warn, Config::default(), file));
    }
    if !loggers.is_empty() {
        CombinedLogger::init(loggers).ok();
    }
    Ok(())
}

fn list_loaded_module_names<P: Process + MemoryView>(process: &mut P) -> Vec<&'static str> {
    const MODULES: &[&str] = &[
        "client.dll",
        "engine2.dll",
        "server.dll",
        "schemasystem.dll",
        "animationsystem.dll",
        "materialsystem2.dll",
        "particles.dll",
        "scenesystem.dll",
        "soundsystem.dll",
        "tier0.dll",
        "vphysics2.dll",
        "networksystem.dll",
        "host.dll",
        "panorama.dll",
        "rendersystemdx11.dll",
        "resourcesystem.dll",
        "vstdlib.dll",
        "pulse_system.dll",
        "inputsystem.dll",
        "filesystem_stdio.dll",
    ];
    MODULES
        .iter()
        .copied()
        .filter(|name| process.module_by_name(name).is_ok())
        .collect()
}

fn format_found_patterns(report: &patterns::PatternReport) -> String {
    let found: Vec<&patterns::PatternHit> = report.hits.iter().filter(|h| h.found).collect();

    let name_w = found.iter().map(|h| h.name.len()).max().unwrap_or(0);
    let mod_w = found.iter().map(|h| h.module.len()).max().unwrap_or(0);
    let res_w = found.iter().map(|h| h.resolve.len()).max().unwrap_or(0);
    let pat_w = found.iter().map(|h| h.pattern.len()).max().unwrap_or(0);
    let byt_w = found
        .iter()
        .map(|h| h.bytes.as_deref().map(|b| b.len() + 2).unwrap_or(6))
        .max()
        .unwrap_or(6);
    let synth_w = found
        .iter()
        .map(|h| h.pattern_synth.as_deref().map(|b| b.len() + 2).unwrap_or(6))
        .max()
        .unwrap_or(6);
    let proto_w = found
        .iter()
        .map(|h| h.prototype.as_deref().map(|b| b.len() + 2).unwrap_or(6))
        .max()
        .unwrap_or(6);

    let mut s = String::new();
    s.push_str("{\n");
    s.push_str(&format!("  \"total_scanned\":  {},\n", report.total));
    s.push_str(&format!("  \"found\":          {},\n", report.found));
    s.push_str(&format!(
        "  \"unique_functions\": {},\n",
        report.unique_functions
    ));
    s.push_str(&format!(
        "  \"missing\":        {},\n",
        report.total - report.found
    ));

    s.push_str(&format!(
        "  \"modules\":        [{}],\n",
        report
            .modules
            .iter()
            .map(|m| format!("\"{}\"", m))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    s.push_str("  \"patterns\": [\n");
    for (i, h) in found.iter().enumerate() {
        let comma = if i + 1 == found.len() { "" } else { "," };
        let va =
            h.va.map(|v| format!("\"0x{:X}\"", v))
                .unwrap_or_else(|| "null".into());
        let rva = h
            .rva
            .map(|v| format!("\"0x{:X}\"", v))
            .unwrap_or_else(|| "null".into());
        let bytes_field = h
            .bytes
            .as_deref()
            .map(|b| format!("\"{}\"", b))
            .unwrap_or_else(|| "null".into());
        let synth_field = h
            .pattern_synth
            .as_deref()
            .map(|b| format!("\"{}\"", b))
            .unwrap_or_else(|| "null".into());
        let proto_field = h
            .prototype
            .as_deref()
            .map(|b| format!("\"{}\"", b.replace('\\', "\\\\").replace('"', "\\\"")))
            .unwrap_or_else(|| "\"\"".into());
        let healed_field = h
            .healed_from
            .as_deref()
            .map(|p| format!(", \"healed_from\": \"{}\"", p))
            .unwrap_or_default();
        let alias_field = if h.aliases.is_empty() {
            String::new()
        } else {
            format!(
                ", \"aliases\": [{}]",
                h.aliases
                    .iter()
                    .map(|a| format!("\"{}\"", a))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        s.push_str(&format!(
            "    {{ \"name\": {:<nw$}, \"module\": {:<mw$}, \"resolve\": {:<rw$}, \"va\": {:>16}, \"rva\": {:>12}, \"pattern\": {:<pw$}, \"bytes\": {:<bw$}, \"pattern_synth\": {:<sw$}, \"prototype\": {:<pxw$}{}{} }}{}\n",
            format!("\"{}\"", h.name),
            format!("\"{}\"", h.module),
            format!("\"{}\"", h.resolve),
            va,
            rva,
            format!("\"{}\"", h.pattern),
            bytes_field,
            synth_field,
            proto_field,
            alias_field,
            healed_field,
            comma,
            nw = name_w + 2,
            mw = mod_w + 2,
            rw = res_w + 2,
            pw = pat_w + 2,
            bw = byt_w,
            sw = synth_w,
            pxw = proto_w,
        ));
    }
    s.push_str("  ]\n");
    s.push_str("}\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_dump_respects_pre_cancelled_token() {
        let cfg = AppConfig::default();
        let cancel = CancelToken::new();
        cancel.cancel();
        let mut events = Vec::new();
        let err = run_dump(&cfg, false, &cancel, &mut |ev| events.push(ev)).unwrap_err();
        assert!(crate::events::is_cancelled_error(&err));
        assert!(events.is_empty());
    }

    #[test]
    fn run_diagnose_schemas_respects_pre_cancelled_token() {
        let cfg = AppConfig::default();
        let cancel = CancelToken::new();
        cancel.cancel();
        let mut events = Vec::new();
        let err =
            run_diagnose_schemas(&cfg, false, &cancel, &mut |ev| events.push(ev)).unwrap_err();
        assert!(crate::events::is_cancelled_error(&err));
        assert!(events.is_empty());
    }

    #[test]
    fn resolve_previous_patterns_path_checks_direct_and_state() {
        let base = std::env::temp_dir().join(format!("cs2_sdk_prev_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let state = base.join(".state");
        fs::create_dir_all(&state).unwrap();
        let state_pat = state.join("patterns.json");
        fs::write(&state_pat, "{}").unwrap();
        assert_eq!(resolve_previous_patterns_path(&base), state_pat);

        let direct_pat = base.join("patterns.json");
        fs::write(&direct_pat, "{}").unwrap();
        assert_eq!(resolve_previous_patterns_path(&base), direct_pat);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn clean_generated_sdk_dir_preserves_state_and_log() {
        let base = std::env::temp_dir().join(format!("cs2_sdk_clean_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join(".state")).unwrap();
        fs::create_dir_all(base.join("classes")).unwrap();
        fs::write(base.join(".state").join("patterns.json"), "{}").unwrap();
        fs::write(base.join("cs2-sdk.log"), "log").unwrap();
        fs::write(base.join("sdk.h"), "// header").unwrap();
        fs::write(base.join("classes").join("entities.h"), "// entities").unwrap();

        clean_generated_sdk_dir(&base);

        assert!(base.join(".state").join("patterns.json").exists());
        assert!(base.join("cs2-sdk.log").exists());
        assert!(!base.join("sdk.h").exists());
        assert!(!base.join("classes").exists());

        let _ = fs::remove_dir_all(&base);
    }
}
