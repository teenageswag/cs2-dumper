// cs2-universal-dumper
// --------------------
// External CS2 SDK generator: attaches to cs2.exe (read-only) and emits a
// ready-to-use header-only C++20 SDK (`sdk/`) directly from in-memory schema,
// pattern, vtable, and interface structures.
//
// Pass `--legacy-json` (or `--format legacy`) to also emit the v2.1.x JSON
// and `include/` contract consumed by cs2-sdk.com, discord-bot, and heal.py.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use chrono::Local;
use clap::{ArgAction, Parser, ValueEnum};
use log::LevelFilter;
use memflow::prelude::v1::*;
use serde_json::json;
use simplelog::*;

use cs2_sdk::{analysis, checks, console, output, patterns, sdk, ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
enum OutputFormat {
    /// Ready-to-use C++20 SDK tree (`sdk/sdk.hpp`, `runtime.hpp`, `<module>/<Class>.hpp`).
    Sdk,
    /// Legacy v2.1.x `include/` layout (all headers + JSON catalogues).
    Legacy,
}

#[derive(Debug, Parser)]
#[command(author, version, about = "CS2 SDK Generator — direct C++20 SDK + pattern/schema dumper")]
struct Args {
    #[arg(short, long)]
    connector: Option<String>,

    #[arg(short = 'a', long)]
    connector_args: Option<String>,

    #[arg(short, long, default_value_t = 4)]
    indent_size: usize,

    /// Output format: `sdk` (default C++20 SDK tree) or `legacy` (v2.1.x include/ layout).
    #[arg(short, long, value_enum, default_value_t = OutputFormat::Sdk)]
    format: OutputFormat,

    /// Output directory (defaults to `sdk` for `--format sdk`, `include` for `--format legacy`).
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Also emit the legacy JSON + `schemas/*.hpp` contract for cs2-sdk.com / discord-bot.
    #[arg(long)]
    legacy_json: bool,

    /// Directory for `--legacy-json` output (ignored when `--format legacy` is active).
    #[arg(long, default_value = "include")]
    legacy_output: PathBuf,

    /// Struct layout mode (currently a documented stub; see PLAN.md / CHANGELOG.md).
    #[arg(long)]
    layout: bool,

    /// Diagnostic stage: dump `SchemaSystem::type_scopes`, `global_scope` (`!GlobalTypes`),
    /// and cross-module/multi-inheritance base_classes, then exit.
    #[arg(long)]
    diagnose_schemas: bool,

    /// Path to manual accessor overrides (`overrides.toml`).
    #[arg(long, default_value = "overrides.toml")]
    overrides: PathBuf,

    /// Path to persistent accessor name lockfile (`names.lock.toml`).
    #[arg(long, default_value = "names.lock.toml")]
    names_lock: PathBuf,

    /// Path to manual method specifications (`methods.toml`).
    #[arg(long, default_value = "methods.toml")]
    methods: PathBuf,

    #[arg(short, long, default_value = "cs2.exe")]
    process_name: String,

    #[arg(short, long, action = ArgAction::Count)]
    verbose: u8,

    #[arg(long)]
    skip_offsets: bool,

    #[arg(long)]
    skip_patterns: bool,

    #[arg(long)]
    no_sound: bool,

    /// Previous dump/state directory for signature self-healing.
    /// Defaults to `<output>/.state` (falls back to `<previous>/patterns/patterns.json`).
    #[arg(long)]
    previous: Option<PathBuf>,

    /// Internal flag: attach elevated child to parent console PID.
    #[arg(long, hide = true)]
    attach_console: Option<u32>,

    /// Internal flag: wait for ESC before closing standalone console window.
    #[arg(long, hide = true)]
    wait_esc: bool,
}

fn main() {
    let args = Args::parse();

    let mut should_wait_esc = args.wait_esc;
    if let Some(pid) = args.attach_console {
        if !console::attach_parent_console(pid) {
            should_wait_esc = true;
        }
    } else if console::is_standalone_console() {
        should_wait_esc = true;
    }

    if args.layout {
        let err = sdk::layout_mode_error();
        eprintln!("Error: {err}");
        if should_wait_esc {
            console::wait_for_escape();
        }
        std::process::exit(1);
    }

    if cfg!(windows)
        && args.connector.is_none()
        && !console::is_elevated()
        && args.attach_console.is_none()
    {
        let in_parent_console = !console::is_standalone_console();
        match console::relaunch_elevated(in_parent_console) {
            Ok(code) => std::process::exit(code),
            Err(e) => {
                eprintln!("Error: {e}");
                if should_wait_esc {
                    console::wait_for_escape();
                }
                std::process::exit(1);
            }
        }
    }

    let exit_code = match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("Error: {e:?}");
            1
        }
    };

    if should_wait_esc {
        console::wait_for_escape();
    }
    if exit_code != 0 {
        std::process::exit(exit_code);
    }
}

fn run(args: &Args) -> Result<i32> {
    ui::init(args.no_sound);
    ui::banner();
    ui::sound(ui::Cue::Start);

    let now = Local::now();
    let out_dir = args.output.clone().unwrap_or_else(|| match args.format {
        OutputFormat::Sdk => PathBuf::from("sdk"),
        OutputFormat::Legacy => PathBuf::from("include"),
    });
    let state_dir = out_dir.join(".state");
    fs::create_dir_all(&out_dir)
        .with_context(|| format!("failed to create {}", out_dir.display()))?;
    fs::create_dir_all(&state_dir)
        .with_context(|| format!("failed to create {}", state_dir.display()))?;

    let emit_legacy = args.format == OutputFormat::Legacy || args.legacy_json;
    let legacy_dir = if args.format == OutputFormat::Legacy {
        out_dir.clone()
    } else {
        args.legacy_output.clone()
    };

    if emit_legacy {
        for sub in ["schemas", "patterns", "offsets", "protobufs", "interfaces"] {
            let d = legacy_dir.join(sub);
            fs::create_dir_all(&d)
                .with_context(|| format!("failed to create {}", d.display()))?;
        }
    }

    init_logging(&out_dir, args.verbose)?;

    ui::section("Session");
    ui::kv("Timestamp", &now.format("%Y-%m-%d %H:%M:%S").to_string());
    ui::kv("Format", match args.format { OutputFormat::Sdk => "sdk", OutputFormat::Legacy => "legacy" });
    ui::kv("Output", &out_dir.display().to_string());
    if args.format == OutputFormat::Sdk && args.legacy_json {
        ui::kv("Legacy JSON", &legacy_dir.display().to_string());
    }
    ui::kv("Process", &args.process_name);
    ui::kv("Offsets", if args.skip_offsets { "skipped" } else { "enabled" });
    ui::kv("Patterns", if args.skip_patterns { "skipped" } else { "enabled" });

    ui::section("Attach");
    let mut os = build_os(&args)?;
    let mut process = os
        .process_by_name(&args.process_name)
        .with_context(|| format!("process '{}' not found", args.process_name))?;
    let pid = process.info().pid;
    ui::ok(&format!("attached to {} (pid {})", args.process_name, pid));

    // --- optional diagnostic stage (`--diagnose-schemas`) ------------------
    if args.diagnose_schemas {
        ui::section("Schema Diagnostics");
        let diag = analysis::diagnose_schemas(&mut process)?;
        ui::kv("Registrations", &diag.registration_count.to_string());
        ui::kv("Type scopes", &diag.type_scopes.len().to_string());
        for ts in &diag.type_scopes {
            ui::ok(&format!(
                "[{}] {} @ {} (classes={}, enums={}, global_scope={})",
                ts.index, ts.name, ts.addr, ts.class_count, ts.enum_count, ts.global_scope_addr
            ));
        }
        ui::kv("Global scopes", &diag.global_scopes.len().to_string());
        for gs in &diag.global_scopes {
            ui::ok(&format!(
                "global '{}' @ {} (classes={}, enums={})",
                gs.name, gs.addr, gs.class_count, gs.enum_count
            ));
        }
        ui::kv(
            "Cross-module/multi bases",
            &diag.cross_module_or_multi_bases.len().to_string(),
        );
        let diag_path = state_dir.join("schema_diagnostics.json");
        fs::write(&diag_path, serde_json::to_string_pretty(&diag)?)?;
        ui::ok(&format!("wrote {}", diag_path.display()));
        return Ok(0);
    }

    // --- stage 1: offsets, interfaces, buttons, schemas, vtables -----------
    let mut offsets_ok = true;
    let mut build_number: Option<u32> = None;
    let mut analysis_result: Option<analysis::AnalysisResult> = None;

    if !args.skip_offsets {
        ui::section("Offsets, interfaces, buttons, schemas");
        ui::sound(ui::Cue::Step);
        match analysis::analyze_all(&mut process) {
            Ok(result) => {
                ui::ok(&format!(
                    "interfaces: {} across {} modules",
                    result.interfaces.values().map(|v| v.len()).sum::<usize>(),
                    result.interfaces.len()
                ));
                ui::ok(&format!(
                    "offsets: {} across {} modules",
                    result.offsets.values().map(|v| v.len()).sum::<usize>(),
                    result.offsets.len()
                ));
                let (cc, ec) = result.schemas.values().fold((0, 0), |(c, e), (cv, ev)| {
                    (c + cv.len(), e + ev.len())
                });
                ui::ok(&format!(
                    "schemas: {} classes, {} enums across {} modules",
                    cc, ec, result.schemas.len()
                ));

                build_number = result.offsets.iter().find_map(|(mname, offs)| {
                    let m = process.module_by_name(mname).ok()?;
                    let o = offs.iter().find(|(n, _)| *n == "dwBuildNumber")?.1;
                    process.read::<u32>(m.base + o).data_part().ok()
                });

                if emit_legacy {
                    if let Err(e) = output::dump_sdk_extras(&legacy_dir, &result, build_number) {
                        ui::warn(&format!("legacy extras emitter failed: {}", e));
                    } else {
                        ui::ok("legacy extras emitted");
                    }
                }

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
                    ui::ok(&format!(
                        "vtables: {} interfaces, {} method slots, {} RTTI class names",
                        total_vts, total_methods, total_rtti
                    ));
                }

                analysis_result = Some(result);
            }
            Err(e) => {
                offsets_ok = false;
                ui::err(&format!("offsets pass failed: {}", e));
            }
        }
    }

    // --- stage 2: patterns + internal state + runtime catalogues -----------
    let mut sigs_ok = true;
    let mut sig_report: Option<patterns::PatternReport> = None;
    let mut convars_dump: Option<analysis::convars::ConVarsDump> = None;

    if !args.skip_patterns {
        ui::section("Patterns (PE/section aware)");
        ui::sound(ui::Cue::Step);

        let prev_base = args.previous.clone().unwrap_or_else(|| state_dir.clone());
        let prev_file = resolve_previous_patterns_path(&prev_base);
        let previous = patterns::load_previous(&prev_file);
        match &previous {
            Some(p) => ui::kv(
                "Previous dump",
                &format!("{} ({} entries with prologues)", prev_file.display(), p.len()),
            ),
            None => ui::kv("Previous dump", "none (self-healing off)"),
        }

        match patterns::scan_all(&mut process, patterns::database::CS2_PATTERNS, previous.as_ref()) {
            Ok(report) => {
                ui::ok(&format!(
                    "{}/{} patterns resolved across {} module(s)",
                    report.found,
                    report.total,
                    report.modules.len()
                ));

                let healed: Vec<&str> = report
                    .hits
                    .iter()
                    .filter(|h| h.healed_from.is_some())
                    .map(|h| h.name.as_str())
                    .collect();
                if !healed.is_empty() {
                    ui::warn(&format!(
                        "{} pattern(s) re-anchored from the previous dump's prologues: {} — run `py tools/verify/heal.py --apply` to put the new patterns in database.rs",
                        healed.len(),
                        healed.join(", ")
                    ));
                }

                // Always persist patterns.json into internal `.state/` for self-healing.
                let patterns_json_str = format_found_patterns(&report);
                fs::write(state_dir.join("patterns.json"), &patterns_json_str)?;

                if emit_legacy {
                    let sig_dir = legacy_dir.join("patterns");
                    let off_dir = legacy_dir.join("offsets");
                    fs::write(sig_dir.join("patterns.json"), &patterns_json_str)?;
                    fs::write(sig_dir.join("patterns.hpp"), patterns::writers::render_hpp(&report.hits))?;
                    ui::ok("wrote legacy patterns/patterns.{hpp,json}");

                    let _ = fs::write(
                        legacy_dir.join("verified_features.json"),
                        output::verified::render_json(
                            build_number,
                            analysis_result.as_ref().map(|r| &r.schemas),
                            analysis_result.as_ref().map(|r| &r.offsets),
                            &report.hits,
                        ),
                    );

                    match output::write_engine_structs(&legacy_dir, build_number, &report.hits) {
                        Ok(()) => ui::ok(&format!(
                            "legacy engine structs emitted ({})",
                            output::engine_structs::ENGINE_STRUCTS.len()
                        )),
                        Err(e) => ui::warn(&format!("legacy engine structs emit failed: {}", e)),
                    }

                    let empty_offsets = analysis::OffsetMap::new();
                    let empty_ifaces = analysis::InterfaceMap::new();
                    let offset_map = analysis_result.as_ref().map(|r| &r.offsets).unwrap_or(&empty_offsets);
                    let iface_map = analysis_result.as_ref().map(|r| &r.interfaces).unwrap_or(&empty_ifaces);
                    fs::write(
                        off_dir.join("offsets.hpp"),
                        patterns::offsets_writer::render_offsets_hpp(&report.hits, offset_map, iface_map),
                    )?;
                    fs::write(
                        off_dir.join("offsets.json"),
                        patterns::offsets_writer::render_offsets_json(offset_map),
                    )?;
                    fs::write(
                        off_dir.join("offsets_all.json"),
                        patterns::offsets_writer::render_offsets_all_json(&report.hits, offset_map, iface_map),
                    )?;

                    if let Some(result) = analysis_result.as_ref()
                        && !result.buttons.is_empty()
                        && let Err(e) = output::write_buttons(&legacy_dir, &result.buttons)
                    {
                        ui::warn(&format!("legacy buttons emit failed: {}", e));
                    }
                }

                // ConVars / ConCommands — walk for SDK `convars.hpp` and legacy JSON.
                if let Some(hit) = report.hits.iter().find(|h| h.name == "pCvarRegistry" && h.found)
                    && let Some(va) = hit.va
                {
                    match analysis::convars::walk(&mut process, va) {
                        Ok(dump) => {
                            if emit_legacy {
                                let cv_dir = legacy_dir.join("convars");
                                if fs::create_dir_all(&cv_dir).is_ok() {
                                    let _ = fs::write(
                                        cv_dir.join("convars.json"),
                                        output::convars::render_json(&dump, build_number),
                                    );
                                    let _ = fs::write(
                                        cv_dir.join("convars.hpp"),
                                        output::convars::render_hpp(&dump, build_number),
                                    );
                                }
                            }
                            ui::ok(&format!(
                                "convars read ({} convars, {} commands)",
                                dump.convars.len(),
                                dump.commands.len()
                            ));
                            convars_dump = Some(dump);
                        }
                        Err(e) => ui::warn(&format!("convars walk failed: {}", e)),
                    }
                }

                // Weapons — always write internal `.state/weapons.json` for checks.rs.
                if let Some(hit) = report.hits.iter().find(|h| h.name == "pEntitySystem" && h.found)
                    && let Some(va) = hit.va
                {
                    match analysis::weapons::walk(&mut process, va, analysis_result.as_ref().map(|r| &r.schemas)) {
                        Ok(weapons) if !weapons.is_empty() => {
                            let w_json = output::weapons::render_json(&weapons, build_number);
                            let _ = fs::write(state_dir.join("weapons.json"), &w_json);
                            if emit_legacy {
                                let wp_dir = legacy_dir.join("weapons");
                                if fs::create_dir_all(&wp_dir).is_ok() {
                                    let _ = fs::write(wp_dir.join("weapons.json"), &w_json);
                                }
                            }
                            ui::ok(&format!("weapons read ({} weapons)", weapons.len()));
                        }
                        Ok(_) => ui::warn("weapons: no weapon entities found (run the dump in a match for coverage)"),
                        Err(e) => ui::warn(&format!("weapons walk failed: {}", e)),
                    }
                }

                if emit_legacy {
                    if let Some(hit) = report.hits.iter().find(|h| h.name == "pGameEventManager" && h.found)
                        && let Some(va) = hit.va
                    {
                        match analysis::gameevents::walk(&mut process, va) {
                            Ok(events) if !events.is_empty() => {
                                let ge_dir = legacy_dir.join("gameevents");
                                if fs::create_dir_all(&ge_dir).is_ok() {
                                    let _ = fs::write(
                                        ge_dir.join("gameevents.json"),
                                        output::gameevents::render_json(&events, build_number),
                                    );
                                    ui::ok(&format!("legacy game events emitted ({} events)", events.len()));
                                }
                            }
                            Ok(_) => ui::warn("game events: registry empty"),
                            Err(e) => ui::warn(&format!("game events walk failed: {}", e)),
                        }
                    }

                    if let Some(hit) = report.hits.iter().find(|h| h.name == "pEntitySystem" && h.found)
                        && let Some(va) = hit.va
                    {
                        match analysis::entities::walk(&mut process, va, analysis_result.as_ref().map(|r| &r.schemas)) {
                            Ok(ents) if !ents.is_empty() => {
                                let en_dir = legacy_dir.join("entities");
                                if fs::create_dir_all(&en_dir).is_ok() {
                                    let _ = fs::write(
                                        en_dir.join("entities.json"),
                                        output::entities::render_json(&ents, build_number),
                                    );
                                    ui::ok(&format!("legacy entity snapshot emitted ({} entities)", ents.len()));
                                }
                            }
                            Ok(_) => ui::warn("entities: none found (run the dump in-game)"),
                            Err(e) => ui::warn(&format!("entity snapshot failed: {}", e)),
                        }
                    }
                }

                sig_report = Some(report);
            }
            Err(e) => {
                sigs_ok = false;
                ui::err(&format!("patterns pass failed: {}", e));
            }
        }
    }

    // --- stage 3: vtable name recovery + interface class collection --------
    let mut iface_classes: Vec<output::interface_classes::IfaceClass> = Vec::new();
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
                            .map(|(idx, m)| output::interface_classes::Method {
                                index: idx,
                                name: m.name.clone(),
                            })
                            .collect();
                        output::interface_classes::IfaceClass {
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

            if emit_legacy {
                let ifc_dir = legacy_dir.join("interfaces");
                if let Ok(j) = output::vtables::render_json(&result.vtables) {
                    let _ = fs::write(ifc_dir.join("vtables.json"), j);
                }
                let _ = fs::write(
                    ifc_dir.join("interfaces.hpp"),
                    output::interface_classes::render_hpp(&result.interfaces, &iface_classes, build_number),
                );
                ui::ok(&format!("legacy interfaces emitted ({} classes)", iface_classes.len()));
            }
        }
    }

    // --- stage 4: protobuf message layouts (run after patterns) ------------
    let protobufs = analysis::protobufs(&mut process).unwrap_or_default();
    if !protobufs.is_empty() && emit_legacy {
        let proto_dir = legacy_dir.join("protobufs");
        let _ = fs::write(proto_dir.join("protobufs.hpp"), output::protobufs::render_hpp(&protobufs, build_number));
        let _ = fs::write(proto_dir.join("protobufs.json"), output::protobufs::render_json(&protobufs));
        let total: usize = protobufs.values().map(|m| m.len()).sum();
        ui::ok(&format!("legacy protobufs emitted ({} messages)", total));
    }

    // --- stage 5: direct C++20 SDK generation (after stage 3 + protobufs) --
    let mut sdk_ok = true;
    let mut sdk_summary = json!(null);
    let mut build_report_json = json!(null);

    if args.format == OutputFormat::Sdk {
        ui::section("C++20 SDK generation");
        ui::sound(ui::Cue::Step);

        let overrides = sdk::NameOverrides::load_file(&args.overrides).unwrap_or_else(|e| {
            ui::warn(&format!("failed to load {}: {}", args.overrides.display(), e));
            sdk::NameOverrides::empty()
        });
        let mut names_lock = sdk::NamesLock::load_file(&args.names_lock).unwrap_or_else(|e| {
            ui::warn(&format!("failed to load {}: {}", args.names_lock.display(), e));
            sdk::NamesLock::empty()
        });
        let methods_cfg = sdk::MethodsConfig::load_file(&args.methods).unwrap_or_else(|e| {
            ui::warn(&format!("failed to load {}: {}", args.methods.display(), e));
            sdk::MethodsConfig::empty()
        });

        let empty_schemas = analysis::SchemaMap::new();
        let schema_map = analysis_result.as_ref().map(|r| &r.schemas).unwrap_or(&empty_schemas);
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

        // Emit supplementary SDK headers (offsets, patterns, engine/*.h, entity_system, buttons, convars, protobufs).
        let mut extras = sdk::ExtraIncludes::default();

        let empty_offsets = analysis::OffsetMap::new();
        let empty_ifaces = analysis::InterfaceMap::new();
        let offset_map = analysis_result.as_ref().map(|r| &r.offsets).unwrap_or(&empty_offsets);
        let iface_map = analysis_result.as_ref().map(|r| &r.interfaces).unwrap_or(&empty_ifaces);
        let empty_hits: Vec<patterns::PatternHit> = Vec::new();
        let hits = sig_report.as_ref().map(|r| r.hits.as_slice()).unwrap_or(&empty_hits);

        if !offset_map.is_empty() || !hits.is_empty() || !iface_map.is_empty() {
            fs::write(
                out_dir.join("offsets.hpp"),
                patterns::offsets_writer::render_offsets_hpp(hits, offset_map, iface_map),
            )?;
            extras.headers.push("offsets.hpp".to_string());
        }
        if !hits.is_empty() {
            fs::write(out_dir.join("patterns.hpp"), patterns::writers::render_hpp(hits))?;
            extras.headers.push("patterns.hpp".to_string());

            let engine_dir = out_dir.join("engine");
            fs::create_dir_all(&engine_dir)?;
            for es in output::engine_structs::ENGINE_STRUCTS {
                let fname = format!("{}.h", es.name.to_ascii_lowercase());
                fs::write(
                    engine_dir.join(&fname),
                    output::engine_structs::render_header(es, build_number, hits),
                )?;
                extras.headers.push(format!("engine/{}", fname));
            }
        }
        if let Some(result) = analysis_result.as_ref()
            && !result.buttons.is_empty()
        {
            fs::write(out_dir.join("buttons.hpp"), output::buttons::render_hpp(&result.buttons))?;
            extras.headers.push("buttons.hpp".to_string());
        }
        if let Some(dump) = convars_dump.as_ref() {
            fs::write(out_dir.join("convars.hpp"), output::convars::render_hpp(dump, build_number))?;
            extras.headers.push("convars.hpp".to_string());
        }
        if !protobufs.is_empty() {
            fs::write(
                out_dir.join("protobufs.hpp"),
                output::protobufs::render_hpp(&protobufs, build_number),
            )?;
            extras.headers.push("protobufs.hpp".to_string());
        }
        if !offset_map.is_empty() || !hits.is_empty() {
            let impl_dir = out_dir.join("impl");
            fs::create_dir_all(&impl_dir)?;
            fs::write(
                impl_dir.join("entity_system.hpp"),
                output::entity_system::render_sdk_hpp(build_number, hits, !offset_map.is_empty()),
            )?;
            extras.headers.push("impl/entity_system.hpp".to_string());
        }

        match sdk::write_sdk(&out_dir, &model, &extras) {
            Ok(file_count) => {
                let class_count: usize = model.modules.values().map(|m| m.classes.len()).sum();
                let enum_count: usize = model.modules.values().map(|m| m.enums.len()).sum();
                let method_count: usize = model
                    .modules
                    .values()
                    .flat_map(|m| m.classes.iter())
                    .map(|c| c.methods.len())
                    .sum();
                ui::ok(&format!(
                    "SDK emitted: {} files ({} modules, {} classes, {} enums, {} methods, {} interfaces)",
                    file_count,
                    model.modules.len(),
                    class_count,
                    enum_count,
                    method_count,
                    model.interfaces.len()
                ));
                if !model.report.out_of_bounds_fields.is_empty() {
                    ui::warn(&format!(
                        "{} field(s) have offset >= k_size (see manifest.json build_report)",
                        model.report.out_of_bounds_fields.len()
                    ));
                }
                if !model.report.skipped_methods.is_empty() {
                    ui::warn(&format!(
                        "{} method(s) skipped (see manifest.json build_report)",
                        model.report.skipped_methods.len()
                    ));
                }
                if let Err(e) = names_lock.save_file(&args.names_lock) {
                    ui::warn(&format!("failed to save {}: {}", args.names_lock.display(), e));
                }
                sdk_summary = json!({
                    "files": file_count,
                    "modules": model.modules.len(),
                    "classes": class_count,
                    "enums": enum_count,
                    "methods": method_count,
                    "interfaces": model.interfaces.len(),
                });
                build_report_json = serde_json::to_value(&model.report).unwrap_or(json!(null));
            }
            Err(e) => {
                sdk_ok = false;
                ui::err(&format!("SDK emitter failed: {}", e));
            }
        }
    }

    // --- self-checks + status.json ----------------------------------------
    ui::section("Self-checks");
    let checks_ok = match checks::run(
        &mut process,
        &out_dir,
        &now.to_rfc3339(),
        build_number,
        sig_report.as_ref(),
        analysis_result.as_ref().map(|r| &r.offsets),
        &protobufs,
    ) {
        Ok(ok) => ok,
        Err(e) => {
            ui::warn(&format!("self-checks could not run: {}", e));
            true
        }
    };

    // --- minimal manifest.json ---------------------------------------------
    let sig_counts = sig_report
        .as_ref()
        .map(|r| json!({ "found": r.found, "total": r.total }))
        .unwrap_or(json!(null));

    let module_names = list_loaded_module_names(&mut process);

    let manifest = json!({
        "generated_at": now.to_rfc3339(),
        "process": args.process_name,
        "format": match args.format { OutputFormat::Sdk => "sdk", OutputFormat::Legacy => "legacy" },
        "build_number": build_number,
        "modules": module_names,
        "offsets_ok": offsets_ok,
        "signatures_ok": sigs_ok,
        "sdk_ok": sdk_ok,
        "checks_ok": checks_ok,
        "signature_counts": sig_counts,
        "sdk_counts": sdk_summary,
        "build_report": build_report_json,
    });
    fs::write(
        out_dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest)?,
    )?;

    // --- summary -----------------------------------------------------------
    ui::section("Summary");
    ui::kv("Output dir", &out_dir.display().to_string());
    if !args.skip_offsets {
        ui::kv("Offsets", if offsets_ok { "ok" } else { "FAIL" });
    }
    if !args.skip_patterns {
        match &sig_report {
            Some(r) => ui::kv("Patterns", &format!("{} / {}", r.found, r.total)),
            None => ui::kv("Patterns", "FAIL"),
        }
    }
    if args.format == OutputFormat::Sdk {
        ui::kv("SDK", if sdk_ok { "ok" } else { "FAIL" });
    }
    if let Some(bn) = build_number {
        ui::kv("Build number", &bn.to_string());
    }
    if !args.skip_patterns {
        ui::kv("Self-checks", if checks_ok { "ok" } else { "FAIL (see .state/status.json)" });
    }

    ui::divider();
    let all_ok = offsets_ok && sigs_ok && sdk_ok && checks_ok;
    let build = build_number
        .map(|b| format!("build {b}"))
        .unwrap_or_else(|| "unknown build".into());
    if all_ok {
        ui::sound(ui::Cue::Success);
        ui::done(true, &format!("Dump complete for {build} — written to {}", out_dir.display()));
        Ok(0)
    } else {
        ui::sound(ui::Cue::Failure);
        ui::done(
            false,
            &format!("Dump for {build} failed a check — see cs2-sdk.log in {}", out_dir.display()),
        );
        Ok(1)
    }
}

fn resolve_previous_patterns_path(base: &Path) -> PathBuf {
    let direct = base.join("patterns.json");
    if direct.exists() {
        return direct;
    }
    let state = base.join(".state").join("patterns.json");
    if state.exists() {
        return state;
    }
    let legacy = base.join("patterns").join("patterns.json");
    if legacy.exists() {
        return legacy;
    }
    direct
}

fn build_os(args: &Args) -> Result<OsInstanceArcBox<'static>> {
    let conn_args = args
        .connector_args
        .as_deref()
        .map(ConnectorArgs::from_str)
        .transpose()
        .map_err(|e| anyhow::anyhow!("invalid connector args: {}", e))?
        .unwrap_or_default();

    match &args.connector {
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
                Ok(memflow_native::create_os(&OsArgs::default(), LibArc::default())?)
            }
            #[cfg(not(windows))]
            {
                anyhow::bail!("no connector specified and no native backend on this platform")
            }
        }
    }
}

fn init_logging(out_dir: &Path, verbose: u8) -> Result<()> {
    let term_level = match verbose {
        0 => LevelFilter::Warn,
        1 => LevelFilter::Info,
        2 => LevelFilter::Debug,
        _ => LevelFilter::Trace,
    };
    let loggers: Vec<Box<dyn SharedLogger>> = vec![
        TermLogger::new(
            term_level,
            Config::default(),
            TerminalMode::Mixed,
            ColorChoice::Auto,
        ),
        WriteLogger::new(
            LevelFilter::Warn,
            Config::default(),
            File::create(out_dir.join("cs2-sdk.log"))?,
        ),
    ];
    CombinedLogger::init(loggers).ok();
    Ok(())
}

fn list_loaded_module_names<P: Process + MemoryView>(process: &mut P) -> Vec<&'static str> {
    const MODULES: &[&str] = &[
        "client.dll", "engine2.dll", "server.dll", "schemasystem.dll",
        "animationsystem.dll", "materialsystem2.dll", "particles.dll",
        "scenesystem.dll", "soundsystem.dll", "tier0.dll", "vphysics2.dll",
        "networksystem.dll", "host.dll", "panorama.dll",
        "rendersystemdx11.dll", "resourcesystem.dll", "vstdlib.dll",
        "pulse_system.dll", "inputsystem.dll", "filesystem_stdio.dll",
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
    s.push_str(&format!("  \"unique_functions\": {},\n", report.unique_functions));
    s.push_str(&format!("  \"missing\":        {},\n", report.total - report.found));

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
        let va = h.va.map(|v| format!("\"0x{:X}\"", v)).unwrap_or_else(|| "null".into());
        let rva = h.rva.map(|v| format!("\"0x{:X}\"", v)).unwrap_or_else(|| "null".into());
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
