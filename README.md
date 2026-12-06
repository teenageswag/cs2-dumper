# cs2-sdk

External Counter-Strike 2 **C++23 SDK generator** with an interactive terminal UI (**TUI**).
Attaches to a running `cs2.exe` in read-only mode via [`memflow`](https://github.com/memflow/memflow)
and emits a clean, modular, update-resilient `sdk/` directly from live Source 2 memory:
schemas (`!GlobalTypes` included), `iced-x86` instruction-aware signatures, interfaces/vtables,
protobuf verification tables, and real engine structs.

- **Interactive TUI by default** (dump runs **on demand**, never unexpectedly on launch; edit all
  15 settings live with auto-save to `cs2-sdk.toml`; English / Russian UI).
- **Zero hardcoded RVAs**: runtime `SchemaManager`, `CreateInterface`, and `sdk::Patterns::*`
  survive routine CS2 patches without recompilation.
- **Two build styles**: modular `.h` + `.cpp` pairs by default, or `--header-only` for zero build
  configuration.
- **Self-contained C++23**: includes math, PE-section-aware memory scanner, FNV-1a, real engine
  structs with `static_assert`, and a bundled C++23 logger (`vendor/logger/`, overridable via
  `SDK_EXTERNAL_LOGGER`).

> Full project documentation lives in [`docs/`](docs/README.md). Every generated `sdk/` directory
> also includes a complete, self-contained [`sdk/README.md`](src/sdk/README.md) with copy-paste
> C++23 recipes.

---

## Interactive TUI Preview (`v4.1.0`)

```text
╭──────────────────────────────────────────────────────────────────────────────────────╮
│ cs2-sdk v4.1.0  [1] Dashboard  [2] Settings  [3] Diagnostics  [4] Report  ● cs2.exe  │
╰──────────────────────────────────────────────────────────────────────────────────────╯
╭─── Hero ──────────────────────────────╮╭─── Active Configuration ────────────────────╮
│  ▄█▀▀▀█▄   cs2-sdk  v4.1.0            ││ • Output mode      Split (.h + .cpp)        │
│ ██         CS2 · C++23 SDK Generator  ││ • Class layout     Compact per-module       │
│ ██         Config: cs2-sdk.toml       ││ • Output directory sdk                      │
│  ▀█▄▄▄█▀   iced-x86 · SchemaManager   ││ • Target process   cs2.exe                  │
╰───────────────────────────────────────╯│ • Pipeline         Offsets: on · Patterns:on│
╭─── Actions ───────────────────────────╮│ • UI & Sound       English · Sound: on      │
│  ▸ ▶ Start SDK Dump               [D] │╰─────────────────────────────────────────────╯
│    ◎ Run Schema Diagnostics       [3] │╭─── Last Dump Summary ───────────────────────╮
│    ⚙ Configure Settings           [2] ││ • CS2 build        build 14201              │
│    ▣ Open Output Folder           [O] ││ • SDK output       62 files (split .h/.cpp) │
│    ✕ Exit                         [Q] ││ • Schemas          5108 classes · 1101 enums│
╰───────────────────────────────────────╯│ • Self-checks      8 pass · 0 warn · 0 fail │
                                         ╰─────────────────────────────────────────────╯
 ↑↓ Navigate · Enter Run · D Dump · 1-4 / Tab Switch · O Open Dir · Q Quit
```

See the full walkthrough in [`docs/TUI-Guide.md`](docs/TUI-Guide.md).

---

## Quick Start

### 1. Build (Windows, Rust 2024 edition)

```powershell
cargo build --release
```

Produces:
- `target/release/cs2-sdk.exe` — main SDK generator (interactive TUI + `--run` headless CLI)
- `target/release/live.exe` — non-intrusive loopback HTTP memory inspector (`127.0.0.1:13380`)

### 2. Generate `sdk/`

Launch CS2, then run `cs2-sdk.exe`:

```powershell
# Interactive TUI (default): auto-elevates via UAC, waits for you to press [D] / [Enter]
.\target\release\cs2-sdk.exe

# Headless / CI / script mode (runs dump immediately)
.\target\release\cs2-sdk.exe --run
.\target\release\cs2-sdk.exe --run --header-only -o my_sdk
.\target\release\cs2-sdk.exe --run --per-class-headers
```

### 3. Integrate `sdk/` into your C++23 project

#### Split mode (default `.h` + `.cpp`, CMake)

```cmake
file(GLOB_RECURSE CS2_SDK_SOURCES CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/sdk/*.cpp")
list(FILTER CS2_SDK_SOURCES EXCLUDE REGEX ".*/vendor/logger/.*")

target_sources(my_module PRIVATE ${CS2_SDK_SOURCES})
target_include_directories(my_module PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/sdk")
target_compile_features(my_module PRIVATE cxx_std_23)
```

> Using **`--header-only`**? Skip adding any `.cpp` files — just add `sdk/` to your C++23 include
> directories and `#include <sdk.h>`.

#### Minimal C++23 usage

```cpp
#include <sdk.h>

bool on_attach() {
    // Resolves Interfaces, SchemaManager, ConVars, and Functions in one call
    return sdk::SDK::setup();
}

void on_frame(bool menu_open) {
    using namespace sdk;

    SDK::update_local_state();
    if (Interfaces::input_system) {
        Interfaces::input_system->set_relative_mouse_mode(!menu_open);
    }
    if (!Interfaces::engine_client || !Interfaces::engine_client->is_in_game()) return;

    if (auto* pawn = EntitySystem::get_local_pawn()) {
        int hp      = pawn->get_health();
        bool scoped = pawn->is_scoped();
        Vector3 eye = pawn->get_eye_position();
        if (auto head = HitboxSystem::get_hitbox_position(pawn, HITBOX_HEAD)) {
            auto vis = TraceManager::is_visible(eye, *head, pawn, pawn);
            (void)vis;
        }
        (void)hp; (void)scoped;
    }

    if (auto* sv_cheats = Interfaces::convar->get_convar("sv_cheats")) {
        bool cheats = sv_cheats->value.bool_val;
        (void)cheats;
    }
}
```

More complete recipes (ESP loop, autowall/penetration, `CUserCmd`, `CCSGOInput`, DX11 swap chain,
custom `methods.toml`) are in [`docs/SDK-Usage-Guide.md`](docs/SDK-Usage-Guide.md).

---

## Generated `sdk/` Tree

```text
sdk/
├── sdk.h / sdk.cpp                 # Single-include entry point + SDK::setup() / update_local_state()
├── README.md                       # Complete Russian C++23 developer guide
├── manifest.json                   # Build number, mode flags, SDK counts, BuildReport
├── core/                           # Self-contained core: log.h, macros.h, fnv1a.h, math.h, types.h, memory.{h,cpp}
├── vendor/logger/                  # Bundled C++23 logger (or #define SDK_EXTERNAL_LOGGER)
├── patterns/patterns.h             # sdk::Patterns::<PascalModule>::<SCREAMING_SNAKE_CASE>
├── schema/schema.{h,cpp}           # SchemaManager + SCHEMA / SCHEMA_IN (mutable + const overloads)
├── interfaces/                     # Interfaces::*, CEngineClient, CInputSystem, ISchemaSystem, all_interfaces.h
├── convars/convars.{h,cpp}         # CConVar + IEngineCvar (pattern-resolved + linked-list fallback)
├── structs/                        # Real C++ structs with static_assert: CUtlVector, RepeatedPtrField,
│                                   #   CUserCmd (+ PB types), CCSGOInput, CViewSetup, CSwapChainDx11
├── classes/
│   ├── entities.{h,cpp}            # Entity facade, short aliases, built-in helpers
│   ├── players.{h,cpp}             # Player facade, short aliases, built-in helpers
│   └── modules/<mod>{,_enums}.h    # Per-module schema classes & enums (namespace sdk::<module>)
├── functions/                      # Pattern-driven subsystems: Functions, EntitySystem, HitboxSystem, TraceManager
└── .state/                         # Internal state: patterns.json (self-healing), status.json (self-checks)
```

---

## CLI Reference

Every flag can be used directly with `--run` or to pre-populate the TUI on startup. Settings
edited inside the TUI are persisted automatically to `cs2-sdk.toml`.

| Flag | Default | Description |
|---|---|---|
| `--run` | off | Run dump immediately in headless mode (skip interactive TUI) |
| `--config <PATH>` | `cs2-sdk.toml` | Path to persistent configuration file |
| `-o, --output <DIR>` | `sdk` | Output directory for the generated SDK |
| `--header-only` | off | Emit inline header-only `.h` files instead of `.h` + `.cpp` pairs |
| `--per-class-headers` | off | Emit one `.h` file per schema class instead of compact per-module headers |
| `--no-vendor-logger` | off | Do not copy bundled `vendor/logger/` files into `sdk/` (use your own `<logger/logger.h>` or disable logging) |
| `--no-logging` | off | Strip all internal SDK log calls to no-ops (zero logger dependency; allows compiling as C++20) |
| `--diagnose-schemas` | off | Dump `type_scopes`, `!GlobalTypes`, and base-class diagnostics to `.state/schema_diagnostics.json` |
| `--overrides <PATH>` | `overrides.toml` | Manual accessor name overrides (`"Class::m_field" = "new_name"`) |
| `--names-lock <PATH>` | `names.lock.toml` | Persistent lockfile keeping assigned accessor names stable across updates |
| `--methods <PATH>` | `methods.toml` | Explicit class method specs (`ret`, `args`, `signature`, `is_static`, `is_const`, `is_vfunc`) |
| `-p, --process-name <NAME>` | `cs2.exe` | Target process executable name |
| `--previous <DIR>` | `<out>/.state` | Previous dump/state directory for prologue self-healing |
| `--skip-offsets` / `--skip-patterns` | off | Skip individual analysis stages |
| `--no-sound` | off | Disable UI audio cues |
| `-v / -vv / -vvv` | warn | Log verbosity (`Info`, `Debug`, `Trace`) |
| `-c / -a` | native | Optional custom `memflow` connector and arguments |

---

## Documentation Map

| Guide | Description |
|---|---|
| [`docs/Getting-Started.md`](docs/Getting-Started.md) | Build, first run, CMake & Visual Studio setup, troubleshooting |
| [`docs/TUI-Guide.md`](docs/TUI-Guide.md) | Interactive TUI walkthrough, all 4 tabs, 15 settings, keybindings, `cs2-sdk.toml` |
| [`docs/SDK-Usage-Guide.md`](docs/SDK-Usage-Guide.md) | Practical C++23 SDK recipes (ESP, hitboxes, traces, `CUserCmd`, `CCSGOInput`, DX11) |
| [`docs/Output-Layout.md`](docs/Output-Layout.md) | Full file tree, split vs `--header-only` vs `--per-class-headers`, namespaces |
| [`docs/Schemas.md`](docs/Schemas.md) | `SCHEMA`/`SCHEMA_IN`, short aliases, built-in helpers, `overrides.toml`, `methods.toml`, `names.lock.toml` |
| [`docs/Interfaces-and-Vtables.md`](docs/Interfaces-and-Vtables.md) | Modular `sdk::Interfaces`, dynamic vtable slots, `all_interfaces.h` |
| [`docs/SIGNATURES.md`](docs/SIGNATURES.md) | `iced-x86` pattern synthesizer, `sdk::Patterns::*`, resolve kinds |
| [`docs/Engine-Structs.md`](docs/Engine-Structs.md) | Real C++ engine structs with `static_assert` and live protobuf verification |
| [`docs/Status-and-Self-Healing.md`](docs/Status-and-Self-Healing.md) | `.state/status.json` self-checks and prologue-based signature re-anchoring |
| [`docs/Contributing.md`](docs/Contributing.md) | Codebase architecture, verification gates, and tests |
| [`docs/FAQ.md`](docs/FAQ.md) | Frequently asked questions |
| [`CHANGELOG.md`](CHANGELOG.md) | Version history and breaking changes |

## Tests & Verification

```powershell
cargo test
cargo clippy --all-targets
cargo build --release
```

## License

MIT.
