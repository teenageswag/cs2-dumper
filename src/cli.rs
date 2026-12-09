//! Command-line interface for `cs2-sdk`.

use std::path::PathBuf;

use clap::{ArgAction, Parser};

use crate::cli_output;
use crate::config::{AppConfig, LogVerbosity};
use crate::console;
use crate::events::CancelToken;
use crate::{pipeline, sdk};

#[derive(Debug, Parser)]
#[command(
    author,
    version,
    about = "CS2 SDK Generator — ergonomic, update-resilient C++23 SDK dumper"
)]
pub struct Args {
    /// Run dump immediately in non-interactive (headless) mode instead of opening the GUI.
    #[arg(long)]
    pub run: bool,

    /// Path to persistent configuration file (`cs2-sdk.toml`).
    #[arg(long)]
    pub config: Option<PathBuf>,

    #[arg(short, long)]
    pub connector: Option<String>,

    #[arg(short = 'a', long)]
    pub connector_args: Option<String>,

    /// Output directory for the generated SDK (defaults to `sdk` or `cs2-sdk.toml`).
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Emit header-only inline `.h` files instead of `.h` + `.cpp` pairs.
    #[arg(long)]
    pub header_only: bool,

    /// Emit one `.h` file per schema class instead of compact per-module headers.
    #[arg(long)]
    pub per_class_headers: bool,

    /// Do not copy bundled `vendor/logger/` files into the generated SDK.
    #[arg(long)]
    pub no_vendor_logger: bool,

    /// Disable internal logging calls inside the generated SDK.
    #[arg(long)]
    pub no_logging: bool,

    /// Struct layout mode (currently a documented stub).
    #[arg(long)]
    pub layout: bool,

    /// Diagnostic stage: dump `SchemaSystem::type_scopes`, `global_scope` (`!GlobalTypes`),
    /// and cross-module/multi-inheritance base_classes, then exit.
    #[arg(long)]
    pub diagnose_schemas: bool,

    /// Path to manual accessor overrides (`overrides.toml`).
    #[arg(long)]
    pub overrides: Option<PathBuf>,

    /// Path to persistent accessor name lockfile (`names.lock.toml`).
    #[arg(long)]
    pub names_lock: Option<PathBuf>,

    /// Path to manual method specifications (`methods.toml`).
    #[arg(long)]
    pub methods: Option<PathBuf>,

    #[arg(short, long)]
    pub process_name: Option<String>,

    #[arg(short, long, action = ArgAction::Count)]
    pub verbose: u8,

    #[arg(long)]
    pub skip_offsets: bool,

    #[arg(long)]
    pub skip_patterns: bool,

    #[arg(long)]
    pub no_sound: bool,

    /// Previous dump/state directory for signature self-healing.
    #[arg(long)]
    pub previous: Option<PathBuf>,

    /// Dump mode: `auto` (live if running, else static), `static` (offline DLL/VPK), or `live`.
    #[arg(long)]
    pub mode: Option<String>,

    /// Explicit path to the Counter-Strike 2 `game/` directory for static/hybrid collectors.
    #[arg(long)]
    pub game_dir: Option<PathBuf>,

    /// Directory containing versioned override TOML files (`overrides/common.toml`, `overrides/<build>.toml`).
    #[arg(long)]
    pub overrides_dir: Option<PathBuf>,

    /// Explicit output directory for collector exports (default: merged directly into `<output>`).
    #[arg(long)]
    pub research_out: Option<PathBuf>,

    /// Also emit machine-readable JSON files into `<output>/data/` (off by default for a clean C++ SDK).
    #[arg(long = "json")]
    pub emit_json: bool,

    /// Run only the specified collectors (comma-separated: metadata,interfaces,vtables,rtti,class_layouts,schemas,globals,functions,convars,network,resources).
    #[arg(long = "collectors", value_delimiter = ',')]
    pub collectors: Vec<String>,

    /// Skip specific collectors (comma-separated or repeatable).
    #[arg(long = "skip-collector", value_delimiter = ',')]
    pub skip_collectors: Vec<String>,

    /// Disable the modular research collector export pass.
    #[arg(long)]
    pub no_research: bool,

    /// Internal flag: attach elevated child to parent console PID.
    #[arg(long, hide = true)]
    pub attach_console: Option<u32>,

    /// Internal flag: wait for ESC before closing standalone console window.
    #[arg(long, hide = true)]
    pub wait_esc: bool,
}

impl Args {
    pub fn apply_to(&self, cfg: &mut AppConfig) {
        if let Some(v) = &self.connector {
            cfg.connector = Some(v.clone());
        }
        if let Some(v) = &self.connector_args {
            cfg.connector_args = Some(v.clone());
        }
        if let Some(v) = &self.output {
            cfg.output = v.clone();
        }
        if self.header_only {
            cfg.header_only = true;
        }
        if self.per_class_headers {
            cfg.per_class_headers = true;
        }
        if self.no_vendor_logger {
            cfg.include_logger = false;
        }
        if self.no_logging {
            cfg.enable_logging = false;
        }
        if let Some(v) = &self.overrides {
            cfg.overrides = v.clone();
        }
        if let Some(v) = &self.names_lock {
            cfg.names_lock = v.clone();
        }
        if let Some(v) = &self.methods {
            cfg.methods = v.clone();
        }
        if let Some(v) = &self.process_name {
            cfg.process_name = v.clone();
        }
        if self.verbose > 0 {
            cfg.verbosity = LogVerbosity::from_count(self.verbose);
        }
        if self.skip_offsets {
            cfg.skip_offsets = true;
        }
        if self.skip_patterns {
            cfg.skip_patterns = true;
        }
        if self.no_sound {
            cfg.sound = false;
        }
        if let Some(v) = &self.previous {
            cfg.previous = Some(v.clone());
        }
        if let Some(m) = &self.mode
            && let Ok(parsed) = crate::collectors::DumpMode::parse(m)
        {
            cfg.mode = parsed;
        }
        if let Some(v) = &self.game_dir {
            cfg.game_dir = Some(v.clone());
        }
        if let Some(v) = &self.overrides_dir {
            cfg.overrides_dir = v.clone();
        }
        if let Some(v) = &self.research_out {
            cfg.research_output = Some(v.clone());
        }
        if self.emit_json {
            cfg.emit_json = true;
        }
        if !self.collectors.is_empty() {
            cfg.collectors = self.collectors.clone();
        }
        if !self.skip_collectors.is_empty() {
            cfg.skip_collectors = self.skip_collectors.clone();
        }
        if self.no_research {
            cfg.no_research = true;
        }
    }
}

pub fn run() -> i32 {
    console::attach_parent_console_default();

    let args = Args::parse();

    let mut should_wait_esc = args.wait_esc;
    if let Some(pid) = args.attach_console
        && !console::attach_parent_console(pid)
    {
        should_wait_esc = true;
    }

    if args.layout {
        let err = sdk::layout_mode_error();
        eprintln!("Error: {err}");
        if should_wait_esc {
            console::wait_for_escape();
        }
        return 1;
    }

    let cfg_path = args.config.clone().unwrap_or_else(AppConfig::default_path);
    let mut cfg = AppConfig::load_or_default(&cfg_path).unwrap_or_default();
    args.apply_to(&mut cfg);

    if let Some(m) = &args.mode
        && let Err(e) = crate::collectors::DumpMode::parse(m)
    {
        eprintln!("Error: {e}");
        return 2;
    }

    let needs_live_elevation = match cfg.mode {
        crate::collectors::DumpMode::Static => false,
        crate::collectors::DumpMode::Live => true,
        crate::collectors::DumpMode::Auto => {
            args.diagnose_schemas || crate::process_probe::probe_process(&cfg.process_name).running
        }
    };

    if cfg!(windows)
        && needs_live_elevation
        && args.connector.is_none()
        && !console::is_elevated()
        && args.attach_console.is_none()
    {
        let in_parent_console = !console::is_standalone_console();
        match console::relaunch_elevated(in_parent_console) {
            Ok(code) => return code,
            Err(e) => {
                eprintln!("Error: {e}");
                if should_wait_esc {
                    console::wait_for_escape();
                }
                return 1;
            }
        }
    }

    cli_output::init(!cfg.sound);

    let cancel = CancelToken::new();
    let exit_code = if args.diagnose_schemas {
        match pipeline::run_diagnose_schemas(&cfg, true, &cancel, &mut cli_output::render_event) {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("Error: {e:?}");
                1
            }
        }
    } else {
        match pipeline::run_dump(&cfg, true, &cancel, &mut cli_output::render_event) {
            Ok(outcome) => outcome.exit_code,
            Err(e) => {
                eprintln!("Error: {e:?}");
                1
            }
        }
    };

    if should_wait_esc {
        console::wait_for_escape();
    }
    exit_code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_args_apply_to_config_overrides_fields() {
        let args = Args::try_parse_from([
            "cs2-sdk",
            "--run",
            "-o",
            "custom_out",
            "--header-only",
            "--per-class-headers",
            "--no-vendor-logger",
            "--no-logging",
            "--skip-offsets",
            "--skip-patterns",
            "--no-sound",
            "-vv",
            "-p",
            "cs2_test.exe",
            "--overrides",
            "o.toml",
            "--names-lock",
            "n.toml",
            "--methods",
            "m.toml",
            "--previous",
            "prev_dir",
            "-c",
            "qemu",
            "-a",
            "vm=win10",
        ])
        .expect("parse args");

        let mut cfg = AppConfig::default();
        args.apply_to(&mut cfg);

        assert_eq!(cfg.output, PathBuf::from("custom_out"));
        assert!(cfg.header_only);
        assert!(cfg.per_class_headers);
        assert!(!cfg.include_logger);
        assert!(!cfg.enable_logging);
        assert!(cfg.skip_offsets);
        assert!(cfg.skip_patterns);
        assert!(!cfg.sound);
        assert_eq!(cfg.verbosity, LogVerbosity::Debug);
        assert_eq!(cfg.process_name, "cs2_test.exe");
        assert_eq!(cfg.overrides, PathBuf::from("o.toml"));
        assert_eq!(cfg.names_lock, PathBuf::from("n.toml"));
        assert_eq!(cfg.methods, PathBuf::from("m.toml"));
        assert_eq!(cfg.previous, Some(PathBuf::from("prev_dir")));
        assert_eq!(cfg.connector.as_deref(), Some("qemu"));
        assert_eq!(cfg.connector_args.as_deref(), Some("vm=win10"));
    }
}
