// cs2-sdk
// -------
// External CS2 SDK generator: attaches to cs2.exe (read-only) and emits a
// self-contained, update-resilient C++23 SDK (`sdk/`) directly from in-memory
// schema, pattern, vtable, and interface structures.

use std::io::IsTerminal;
use std::path::PathBuf;

use clap::{ArgAction, Parser};

use cs2_sdk::config::{AppConfig, LogVerbosity};
use cs2_sdk::events::CancelToken;
use cs2_sdk::{console, pipeline, sdk, tui, ui};

#[derive(Debug, Parser)]
#[command(author, version, about = "CS2 SDK Generator — ergonomic, update-resilient C++23 SDK dumper")]
struct Args {
    /// Run dump immediately in non-interactive (headless) mode instead of opening the TUI.
    #[arg(long)]
    run: bool,

    /// Path to persistent configuration file (`cs2-sdk.toml`).
    #[arg(long)]
    config: Option<PathBuf>,

    #[arg(short, long)]
    connector: Option<String>,

    #[arg(short = 'a', long)]
    connector_args: Option<String>,

    /// Output directory for the generated SDK (defaults to `sdk` or `cs2-sdk.toml`).
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Emit header-only inline `.h` files instead of `.h` + `.cpp` pairs.
    #[arg(long)]
    header_only: bool,

    /// Emit one `.h` file per schema class instead of compact per-module headers.
    #[arg(long)]
    per_class_headers: bool,

    /// Do not copy bundled `vendor/logger/` files into the generated SDK.
    #[arg(long)]
    no_vendor_logger: bool,

    /// Disable internal logging calls inside the generated SDK.
    #[arg(long)]
    no_logging: bool,

    /// Struct layout mode (currently a documented stub).
    #[arg(long)]
    layout: bool,

    /// Diagnostic stage: dump `SchemaSystem::type_scopes`, `global_scope` (`!GlobalTypes`),
    /// and cross-module/multi-inheritance base_classes, then exit.
    #[arg(long)]
    diagnose_schemas: bool,

    /// Path to manual accessor overrides (`overrides.toml`).
    #[arg(long)]
    overrides: Option<PathBuf>,

    /// Path to persistent accessor name lockfile (`names.lock.toml`).
    #[arg(long)]
    names_lock: Option<PathBuf>,

    /// Path to manual method specifications (`methods.toml`).
    #[arg(long)]
    methods: Option<PathBuf>,

    #[arg(short, long)]
    process_name: Option<String>,

    #[arg(short, long, action = ArgAction::Count)]
    verbose: u8,

    #[arg(long)]
    skip_offsets: bool,

    #[arg(long)]
    skip_patterns: bool,

    #[arg(long)]
    no_sound: bool,

    /// Previous dump/state directory for signature self-healing.
    #[arg(long)]
    previous: Option<PathBuf>,

    /// Internal flag: attach elevated child to parent console PID.
    #[arg(long, hide = true)]
    attach_console: Option<u32>,

    /// Internal flag: wait for ESC before closing standalone console window.
    #[arg(long, hide = true)]
    wait_esc: bool,
}

impl Args {
    fn apply_to(&self, cfg: &mut AppConfig) {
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
    }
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

    let cfg_path = args.config.clone().unwrap_or_else(AppConfig::default_path);
    let mut cfg = AppConfig::load_or_default(&cfg_path).unwrap_or_default();
    args.apply_to(&mut cfg);

    ui::init(!cfg.sound);

    let interactive = !args.run
        && !args.diagnose_schemas
        && std::io::stdout().is_terminal()
        && std::io::stdin().is_terminal();

    let exit_code = if interactive {
        should_wait_esc = false; // TUI stays open until user presses Q / Esc
        match tui::run_tui(cfg, cfg_path) {
            Ok(code) => code,
            Err(e) => {
                eprintln!("TUI error: {e:?}");
                1
            }
        }
    } else if args.diagnose_schemas {
        let cancel = CancelToken::new();
        match pipeline::run_diagnose_schemas(&cfg, true, &cancel, &mut ui::render_event) {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("Error: {e:?}");
                1
            }
        }
    } else {
        let cancel = CancelToken::new();
        match pipeline::run_dump(&cfg, true, &cancel, &mut ui::render_event) {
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
    if exit_code != 0 {
        std::process::exit(exit_code);
    }
}
