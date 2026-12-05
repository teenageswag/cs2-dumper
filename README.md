# cs2-sdk

External CS2 **C++23** SDK generator with an interactive terminal UI (**TUI**). Attaches to a
running `cs2.exe` (read-only via `memflow`) and emits a clean, ergonomic, update-resilient
`sdk/` tree directly from in-memory Source 2 schemas, instruction-aware signatures (`iced-x86`),
interfaces/vtables, protobuf verification tables, and engine structures.

Full documentation lives in [`docs/`](docs/README.md) (and every generated `sdk/` folder also
includes a self-contained `sdk/README.md` with C++23 integration and usage examples).

## What you get (`sdk/`)

By default `cs2-sdk` emits modular **`.h` + `.cpp`** pairs (fast incremental builds) and compact
per-module schema headers. Pass `--header-only` for an inline `.h`-only SDK, or
`--per-class-headers` for one file per schema class.

```text
sdk/
├── sdk.h / sdk.cpp                 # Single-include entry point + SDK::setup() / update_local_state()
├── README.md                       # Self-contained C++23 usage guide
├── manifest.json                   # Build number, mode flags, SDK counts, BuildReport
├── core/                           # Self-contained core (no external deps)
│   ├── log.h                       # Bundled vendor/logger wrapper (or SDK_EXTERNAL_LOGGER)
│   ├── macros.h                    # SDK_PAD / PAD, call conventions
│   ├── fnv1a.h                     # Compile-time / runtime FNV-1a (32 & 64-bit)
│   ├── math.h                      # Vector2/3/4, QAngle, Matrix3x4, ViewMatrix, Color, Transform
│   ├── types.h                     # Primitives, CHandle<T>, CUtlString, CStrongHandle, enums
│   └── memory.{h,cpp}              # PE-section-aware pattern scanner, rel32/rip, call_vmt, CreateInterface
├── vendor/logger/                  # Bundled C++23 logger
├── patterns/patterns.h             # sdk::Patterns::<Module>::<SCREAMING_SNAKE_CASE>
├── schema/schema.{h,cpp}           # SchemaManager + SCHEMA / SCHEMA_IN (mutable + const overloads)
├── interfaces/                     # CEngineClient, CInputSystem, ISchemaSystem, Interfaces::*
│   └── all_interfaces.h            # Full RTTI vtable catalogue (optional include)
├── convars/convars.{h,cpp}         # CConVar + IEngineCvar (pattern-resolved + linked-list fallback)
├── structs/                        # Real C++ engine structs with static_assert layout checks
│   ├── utl_vector.h                # CUtlVector<T>, CNetworkUtlVectorBase<T>
│   ├── repeated_ptr_field.h        # Protobuf RepeatedPtrField<T>
│   ├── c_user_cmd.{h,cpp}          # CUserCmd, CCSGOUserCmd, CBaseUserCmdPB, CSubtickMoveStep, …
│   ├── c_csgo_input.{h,cpp}        # CCSGOInput (pattern-resolved view angles + third-person offset)
│   ├── c_view_setup.h              # CViewSetup
│   └── c_swap_chain_dx11.h         # CSwapChainDx11
├── classes/
│   ├── entities.{h,cpp}            # Entity facade, short aliases, built-in helpers
│   ├── players.{h,cpp}             # Player facade, short aliases, built-in helpers
│   └── modules/<mod>{,_enums}.h    # Per-module schema classes & enums (namespace sdk::<module>)
├── functions/                      # Pattern-driven game subsystems
│   ├── functions.{h,cpp}           # Functions::setup(), weapon / entity helpers
│   ├── entity_system.{h,cpp}       # EntitySystem (local player/pawn, index/handle lookup)
│   ├── hitbox_system.{h,cpp}       # HitboxSystem (bone/hitbox transforms & world positions)
│   └── trace_manager.{h,cpp}       # TraceManager (ray trace, visibility, bullet penetration)
└── .state/                         # Internal state for self-healing & self-checks
```

### Quick C++23 example

```cpp
#include <sdk.h>

void on_frame(bool menu_open) {
    using namespace sdk;

    static bool initialized = SDK::setup();
    if (!initialized) return;

    SDK::update_local_state();
    if (Interfaces::input_system) {
        Interfaces::input_system->set_relative_mouse_mode(!menu_open);
    }

    if (!Interfaces::engine_client || !Interfaces::engine_client->is_in_game()) return;

    if (auto* pawn = EntitySystem::get_local_pawn()) {
        int hp      = pawn->get_health();
        bool scoped = pawn->is_scoped();
        Vector3 eye = pawn->get_eye_position();
        (void)hp; (void)scoped; (void)eye;
    }

    if (auto* sv_cheats = Interfaces::convar->get_convar("sv_cheats")) {
        bool cheats = sv_cheats->value.bool_val;
        (void)cheats;
    }
}
```

## Build

```powershell
cargo build --release
```

Produces `target/release/cs2-sdk.exe` and `target/release/live.exe` (Rust 2024 edition).

## Run

Start CS2, then launch `cs2-sdk.exe`:

```powershell
# Default: opens the interactive TUI (dump runs on demand — press D or Enter)
.\target\release\cs2-sdk.exe

# Headless / non-interactive mode for scripts and CI (runs dump immediately)
.\target\release\cs2-sdk.exe --run
.\target\release\cs2-sdk.exe --run --header-only -o my_sdk
.\target\release\cs2-sdk.exe --run --per-class-headers
```

### Interactive TUI (default)

Launching `cs2-sdk.exe` without `--run` elevates via UAC automatically (if needed) and opens
the interactive **4-tab TUI** (English by default, switchable to Russian in Settings):

- **`[1] Dashboard`**: live `cs2.exe` PID/status probe, quick action menu (`[D]` Start SDK Dump,
  Schema Diagnostics, Settings, `[O]` Open Output Folder), active configuration summary, and
  last dump metrics.
- **`Live Dump Runner`**: runs the dump in a background thread with a 5-stage pipeline stepper,
  animated pattern scan progress gauge, and scrollable/filterable live log (`[F]` Important / All / Warn+Err).
- **`[2] Settings`**: edit all 15 generator options (`Language`, `Output Mode`, `Class Layout`,
  `Output Directory`, `Target Process`, pipeline skips, config paths, sound, verbosity, memflow
  connector) with a modal text editor and **automatic persistence** to `cs2-sdk.toml` (`[R]` resets defaults).
- **`[3] Diagnostics`**: live `SchemaSystem` type-scope / `!GlobalTypes` table and self-healing state check.
- **`[4] Report`**: interactive inspector for `.state/status.json` self-checks and `manifest.json` `BuildReport`.

| Flag | Default | Description |
|---|---|---|
| `--run` | off | Run dump immediately in headless mode instead of opening the interactive TUI |
| `--config <PATH>` | `cs2-sdk.toml` | Path to persistent TUI/CLI settings file |
| `-o, --output <DIR>` | `sdk` | Output directory for the generated SDK |
| `--header-only` | off | Emit inline header-only `.h` files instead of `.h` + `.cpp` pairs |
| `--per-class-headers` | off | Emit one `.h` file per schema class instead of compact per-module headers |
| `--diagnose-schemas` | off | Dump `type_scopes`, `global_scope` (`!GlobalTypes`), and base-class diagnostics to `.state/schema_diagnostics.json` |
| `--overrides <PATH>` | `overrides.toml` | Manual accessor name overrides (`"Class::m_field" = "new_name"`) |
| `--names-lock <PATH>` | `names.lock.toml` | Persistent lockfile keeping assigned accessor names stable across updates |
| `--methods <PATH>` | `methods.toml` | Explicit method definitions (`ret`, `args`, `signature`, `is_static`, `is_const`, `is_vfunc`) |
| `--layout` | off | Documented stub (requires field type byte sizes from `SchemaType`) |
| `-p, --process-name <NAME>` | `cs2.exe` | Target process |
| `--previous <DIR>` | `<out>/.state` | Previous state directory for signature self-healing |
| `--skip-offsets` / `--skip-patterns` | off | Skip individual analysis stages |
| `--no-sound` | off | Silence UI audio cues |
| `-v / -vv / -vvv` | warn | Terminal log verbosity |

## How it stays resilient across CS2 updates

- **Instruction-aware pattern synthesis (`iced-x86`)**: `patterns/mod.rs` decodes whole x86-64
  instructions, wildcards every RIP-relative displacement, branch target, and stack/struct
  displacement, and never truncates mid-instruction.
- **Zero hardcoded RVAs or magic offsets in runtime code**: every subsystem (`SchemaManager`,
  `IEngineCvar`, `Interfaces`, `CCSGOInput`, `CUserCmd`, `EntitySystem`, `HitboxSystem`,
  `TraceManager`, built-in class helpers) resolves symbols via `sdk::Patterns::*` or dynamic
  instruction/vtable slot extraction.
- **Runtime schema resolution**: `SCHEMA` / `SCHEMA_IN` resolve `(module, class, field)` once at
  runtime through `sdk::SchemaManager` (with both mutable and `const` overloads), so offset shifts
  never require recompilation.
- **Per-module namespaces + short aliases**: every DLL lives in `sdk::<module>` (`sdk::client`,
  `sdk::server`, `sdk::global_types`, …) while common client classes expose short aliases
  (`CCSPlayerPawn`, `CBaseEntity`, `CCSWeapon`, `CCSPlayerController`, …) in `namespace sdk`.
- **Self-checks & self-healing**: every dump verifies signature uniqueness, global twins, data
  sections, function prologues, and live protobuf layouts vs hand-verified engine structs, writing
  results to `.state/status.json` and prologue snapshots to `.state/patterns.json`.

## Tests & Verification

```powershell
cargo test
cargo clippy --all-targets
cargo build --release
```

Contract changes are tracked in [CHANGELOG.md](CHANGELOG.md).

## License

MIT.
