// cs2-sdk
// -------
// External CS2 SDK generator: attaches to cs2.exe (read-only) and emits a
// self-contained, update-resilient C++23 SDK (`sdk/`) directly from in-memory
// schema, pattern, vtable, and interface structures.
//
// By default emits modular `.h` + `.cpp` pairs; pass `--header-only` to emit
// inline `.h` headers only, and `--per-class-headers` if you prefer one header
// per schema class instead of compact per-module headers.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use chrono::Local;
use clap::{ArgAction, Parser};
use log::LevelFilter;
use memflow::prelude::v1::*;
use serde_json::json;
use simplelog::*;

use cs2_sdk::{analysis, checks, console, patterns, sdk, ui};

#[derive(Debug, Parser)]
#[command(author, version, about = "CS2 SDK Generator — ergonomic, update-resilient C++23 SDK dumper")]
struct Args {
    #[arg(short, long)]
    connector: Option<String>,

    #[arg(short = 'a', long)]
    connector_args: Option<String>,

    /// Output directory for the generated SDK (defaults to `sdk`).
    #[arg(short, long, default_value = "sdk")]
    output: PathBuf,

    /// Emit header-only inline `.h` files instead of `.h` + `.cpp` pairs.
    #[arg(long)]
    header_only: bool,

    /// Emit one `.h` file per schema class instead of compact per-module headers.
    #[arg(long)]
    per_class_headers: bool,

    /// Struct layout mode (currently a documented stub).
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
    /// Defaults to `<output>/.state`.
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
    let out_dir = args.output.clone();
    let state_dir = out_dir.join(".state");
    fs::create_dir_all(&out_dir)
        .with_context(|| format!("failed to create {}", out_dir.display()))?;
    fs::create_dir_all(&state_dir)
        .with_context(|| format!("failed to create {}", state_dir.display()))?;

    init_logging(&out_dir, args.verbose)?;

    let emit_opts = sdk::EmitOptions {
        header_only: args.header_only,
        per_class_headers: args.per_class_headers,
    };

    ui::section("Session");
    ui::kv("Timestamp", &now.format("%Y-%m-%d %H:%M:%S").to_string());
    ui::kv("Mode", if args.header_only { "header-only (.h)" } else { "split (.h + .cpp)" });
    ui::kv(
        "Classes",
        if args.per_class_headers { "per-class headers" } else { "compact per-module headers" },
    );
    ui::kv("Output", &out_dir.display().to_string());
    ui::kv("Process", &args.process_name);
    ui::kv("Offsets", if args.skip_offsets { "skipped" } else { "enabled" });
    ui::kv("Patterns", if args.skip_patterns { "skipped" } else { "enabled" });

    ui::section("Attach");
    let mut os = build_os(args)?;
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

    // --- stage 1: offsets, interfaces, schemas, vtables --------------------
    let mut offsets_ok = true;
    let mut build_number: Option<u32> = None;
    let mut analysis_result: Option<analysis::AnalysisResult> = None;

    if !args.skip_offsets {
        ui::section("Offsets, interfaces, schemas, vtables");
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

    // --- stage 2: patterns + internal state for self-healing ---------------
    let mut sigs_ok = true;
    let mut sig_report: Option<patterns::PatternReport> = None;

    if !args.skip_patterns {
        ui::section("Patterns (PE/section aware + iced-x86 synthesizer)");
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
                        "{} pattern(s) re-anchored from previous prologues: {} — run `py tools/verify/heal.py --apply` to update database.rs",
                        healed.len(),
                        healed.join(", ")
                    ));
                }

                // Always persist patterns.json into internal `.state/` for self-healing.
                let patterns_json_str = format_found_patterns(&report);
                fs::write(state_dir.join("patterns.json"), &patterns_json_str)?;

                sig_report = Some(report);
            }
            Err(e) => {
                sigs_ok = false;
                ui::err(&format!("patterns pass failed: {}", e));
            }
        }
    }

    // --- stage 3: vtable name recovery + interface class collection --------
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
    let protobufs = analysis::protobufs(&mut process).unwrap_or_default();

    // --- stage 5: direct C++23 SDK generation ------------------------------
    let mut sdk_ok = true;
    let mut sdk_summary = json!(null);
    let mut build_report_json = json!(null);

    ui::section("C++23 SDK generation");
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

    // Clear stale generated files from previous mode (preserving `.state/` and `cs2-sdk.log`).
    clean_generated_sdk_dir(&out_dir);

    match sdk::write_sdk(&out_dir, &model, emit_opts) {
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
                "header_only": emit_opts.header_only,
                "per_class_headers": emit_opts.per_class_headers,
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

    // --- self-checks + .state/status.json ----------------------------------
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

    // --- manifest.json -----------------------------------------------------
    let sig_counts = sig_report
        .as_ref()
        .map(|r| json!({ "found": r.found, "total": r.total }))
        .unwrap_or(json!(null));

    let module_names = list_loaded_module_names(&mut process);

    let manifest = json!({
        "generated_at": now.to_rfc3339(),
        "process": args.process_name,
        "header_only": emit_opts.header_only,
        "per_class_headers": emit_opts.per_class_headers,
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
    ui::kv("SDK", if sdk_ok { "ok" } else { "FAIL" });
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

/// Remove previously generated SDK files/folders inside `out_dir` so switching
/// between default `.h + .cpp` and `--header-only` leaves no stale artifacts,
/// while preserving `.state/` and `cs2-sdk.log`.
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

fn resolve_previous_patterns_path(base: &Path) -> PathBuf {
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
