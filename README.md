# cs2-sdk

External Counter-Strike 2 C++23 SDK generator for Windows with a desktop GUI (Native Shell) and CLI mode in a single executable.

Attaches to a running `cs2.exe` in read-only mode via `memflow` **or** runs statically offline (`--mode static` / `--mode auto`) directly against installed CS2 DLLs and VPK archives — emitting both the C++23 `sdk/` and structured `sdk/research/` JSON, HPP, and `.proto` catalogues (build metadata, 57+ `CreateInterface` modules, full MSVC RTTI hierarchies, non-schema class layouts, 36-scope schemas, globals, functions, ConVars, protobufs, and VPK `items_game`).

## Installation

Download `release.zip` from Releases and extract `cs2-sdk.exe` to any directory.

Runtime requirements:
- Windows 10 (1809+) or Windows 11 (x64)
- No external runtimes required (uses Win32, Direct2D, DirectWrite)
- Administrator privileges for native Windows process reading (`memflow-native`), or a custom `memflow` connector (`-c`)

## Launching GUI

Run `cs2-sdk.exe` without command-line arguments:

```powershell
.\cs2-sdk.exe
```

- Launches the desktop window directly without flashing a console window.
- All CLI parameters are exposed in the `[ PARAMS ]` panel and auto-saved to `cs2-sdk.toml`.
- Dumps and schema diagnostics run in a background thread with live progress, log filtering, and cancellation.
- Keyboard controls:
  - `Tab` / `Shift+Tab` — move focus across controls
  - `Enter` / `Space` — toggle flag or activate focused button
  - `Ctrl+R` — run SDK dump
  - `Ctrl+D` — run schema diagnostics (`--diagnose-schemas`)
  - `Ctrl+L` — clear log
  - `Esc` — blur focused text field, or cancel active run

See [`docs/GUI-Guide.md`](docs/GUI-Guide.md) for details.

## CLI Reference

Passing any argument runs `cs2-sdk.exe` in CLI mode attached to the parent console (pipes and file redirection are supported).

```text
Usage: cs2-sdk.exe [OPTIONS]

Options:
      --run                                  Run dump immediately in non-interactive (headless) mode instead of opening the GUI
      --config <CONFIG>                      Path to persistent configuration file (`cs2-sdk.toml`)
  -c, --connector <CONNECTOR>                Custom memflow connector name
  -a, --connector-args <CONNECTOR_ARGS>      Arguments for the custom memflow connector
  -o, --output <OUTPUT>                      Output directory for the generated SDK (defaults to `sdk` or `cs2-sdk.toml`)
      --header-only                          Emit header-only inline `.h` files instead of `.h` + `.cpp` pairs
      --per-class-headers                    Emit one `.h` file per schema class instead of compact per-module headers
      --no-vendor-logger                     Do not copy bundled `vendor/logger/` files into the generated SDK
      --no-logging                           Disable internal logging calls inside the generated SDK
      --layout                               Struct layout mode (currently a documented stub)
      --diagnose-schemas                     Dump `SchemaSystem::type_scopes`, `global_scope` (`!GlobalTypes`), and cross-module/multi-inheritance base_classes, then exit
      --overrides <OVERRIDES>                Path to manual accessor overrides (`overrides.toml`)
      --names-lock <NAMES_LOCK>              Path to persistent accessor name lockfile (`names.lock.toml`)
      --methods <METHODS>                    Path to manual method specifications (`methods.toml`)
  -p, --process-name <PROCESS_NAME>          Target process executable name (default: `cs2.exe`)
  -v, --verbose...                           Increase log verbosity (`-v` Info, `-vv` Debug, `-vvv` Trace)
      --skip-offsets                         Skip offsets, interfaces, schemas, and vtables stage
      --skip-patterns                        Skip pattern scan stage
      --no-sound                             Disable audio cues
      --previous <PREVIOUS>                  Previous dump/state directory for signature self-healing
      --mode <MODE>                          Dump mode: `auto` (live if running, else static), `static`, or `live`
      --game-dir <GAME_DIR>                  Explicit path to CS2 `game/` directory for static/hybrid collectors
      --overrides-dir <OVERRIDES_DIR>        Directory for versioned TOML overrides (default: `overrides`)
      --research-out <RESEARCH_OUT>          Optional override directory for collector exports (default: merged into `<output>`)
      --json                                 Also emit machine-readable JSON files under `<output>/data/` (off by default)
      --collectors <COLLECTORS>              Run only specified collectors (comma-separated)
      --skip-collector <SKIP_COLLECTORS>     Skip specific collectors (comma-separated)
      --no-research                          Disable the extended collector pass
  -h, --help                                 Print help
  -V, --version                              Print version
```

Examples:

```powershell
.\cs2-sdk.exe --run
.\cs2-sdk.exe --run --header-only -o my_sdk
.\cs2-sdk.exe --run --per-class-headers --no-vendor-logger --no-logging
.\cs2-sdk.exe --run --mode static -o sdk --no-sound
.\cs2-sdk.exe --run --mode static --json -o sdk --no-sound
.\cs2-sdk.exe --run --mode static --collectors metadata,interfaces,vtables,rtti,class_layouts -o sdk
.\cs2-sdk.exe --diagnose-schemas
```

See [`docs/Research-Collectors.md`](docs/Research-Collectors.md) for the complete modular collector architecture, provenance model, IDA Pro headless research scripts, and post-patch update workflow.

Exit codes: `0` on success, `1` on runtime or self-check failure, `2` on invalid CLI arguments.

## Building from Source

Build requirements (Windows):
- Windows 10 (1809+) or Windows 11 (x64)
- Rust toolchain `1.97+` (edition 2024, required by `nsh-core 0.8.1`)
- Visual Studio Build Tools with "Desktop development with C++" and Windows SDK

Optional Native Shell CLI installation (not required for `cargo build --release`, since `cs2-sdk` builds as a pure Rust binary with `nsh-platform-windows` `default-features = false` and no QuickJS):

```powershell
irm https://nsh.dev/install.ps1 | iex
```

Build and test:

```powershell
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

Outputs:
- `target/release/cs2-sdk.exe` — desktop GUI and CLI binary
- `target/release/live.exe` — loopback HTTP memory inspector (`127.0.0.1:13380`)

## Project Structure

```text
src/
├── main.rs                 # Unified GUI/CLI entry point (#![windows_subsystem = "windows"])
├── lib.rs                  # Crate root
├── events.rs               # UI-agnostic DumpEvent, SoundCue, CancelToken
├── config.rs               # AppConfig and cs2-sdk.toml persistence
├── pipeline.rs             # Core dump and schema-diagnostics pipeline
├── checks.rs               # Post-dump self-checks (.state/status.json)
├── process_probe.rs        # WinAPI CreateToolhelp32Snapshot process probe
├── console.rs              # AttachConsole(ATTACH_PARENT_PROCESS) and UAC helpers
├── cli.rs                  # clap argument parser and CLI runner
├── cli_output.rs           # ANSI stdout renderer and audio cues for CLI
├── gui/
│   ├── mod.rs              # Native Shell root App component and ASCII layout
│   ├── state.rs            # Reactive NSH signals and background task orchestration
│   └── theme.rs            # 11-color palette, embedded JetBrains Mono font, NSH Theme tokens
├── analysis/               # Live memory walkers (offsets, schemas, interfaces, vtables, rtti, protobufs, buttons)
├── patterns/               # PE-section-aware scanner, iced-x86 synthesizer, pattern database
├── sdk/                    # C++23 SDK model, builder, naming, emitters, bundled vendor/logger
├── source2/                # Source 2 SchemaSystem and interface memory layouts
├── memory/                 # memflow helpers
└── bin/live.rs             # Standalone loopback HTTP memory inspector
assets/
├── icon.ico                # Windows executable icon
└── JetBrainsMono-Regular.woff2  # Embedded monospace font (SIL OFL 1.1)
tests/
├── sdk_tests.rs            # SDK model, emitter, and golden snapshot tests
└── gui_tests.rs            # Headless Native Shell GUI tests (nsh-testing)
```

## Output Format

Default split mode (`.h` + `.cpp`) writes the following tree into `<output>` (default `sdk/`). With `--header-only`, all `.cpp` files are omitted and implementations are emitted inline.

```text
sdk/
├── sdk.h / sdk.cpp                 # Single-include entry point, SDK::setup(), SDK::update_local_state()
├── README.md                       # Bundled Russian C++23 usage guide
├── manifest.json                   # Build number, flags, module list, counts, build_report
├── cs2-sdk.log                     # Dump log file
├── core/                           # log.h, macros.h, fnv1a.h, math.h, types.h, memory.{h,cpp}
├── vendor/logger/                  # Bundled C++23 logger (omitted with --no-vendor-logger)
├── patterns/patterns.h             # sdk::Patterns::<Module>::<CONST>
├── schema/schema.{h,cpp}           # Runtime SchemaManager, SCHEMA / SCHEMA_IN macros
├── interfaces/                     # sdk::Interfaces, CEngineClient, CInputSystem, ISchemaSystem, all_interfaces.h
├── convars/convars.{h,cpp}         # CConVar, IEngineCvar
├── structs/                        # Engine structs with static_assert (CUtlVector, CUserCmd, CCSGOInput, etc.)
├── classes/
│   ├── entities.{h,cpp}            # Entity facade and short aliases
│   ├── players.{h,cpp}             # Player facade and short aliases
│   └── modules/<mod>{,_enums}.h    # Per-module schema headers (or per-class with --per-class-headers)
├── functions/                      # Functions, EntitySystem, HitboxSystem, TraceManager, view_math
└── .state/                         # patterns.json (self-healing), status.json (self-checks), schema_diagnostics.json
```

Additional documentation is indexed in [`docs/README.md`](docs/README.md).

## License

MIT License. See [`LICENSE`](LICENSE). Embedded font `assets/JetBrainsMono-Regular.woff2` is licensed under SIL Open Font License 1.1.
