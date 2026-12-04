# cs2-sdk

External CS2 C++20 SDK generator. Attaches to a running `cs2.exe` (read-only via `memflow`)
and emits a ready-to-use, header-only C++20 `sdk/` tree directly from in-memory Source 2
schemas, signatures, interfaces, protobufs, and engine structures — without JSON as an
intermediate build step.

Full documentation lives in [`docs/`](docs/README.md) (and every generated `sdk/` folder
also includes a self-contained `sdk/README.md` with copy-paste C++ examples).

## What you get (`sdk/`)

```text
sdk/
├── sdk.hpp                   # single-include umbrella header
├── runtime.hpp               # static header-only runtime: SCHEMA_IN, pluggable SchemaManager,
│                             #   get_interface(), find(), vfunc(), CHandle, CUtlVector, math types
├── README.md                 # concise C++ usage guide with examples
├── manifest.json             # build number, stage status, SDK counts, BuildReport
├── interfaces.hpp            # sdk::interfaces::<module>::<Class> vtable structs
├── offsets.hpp               # resolved global RVAs (offsets::<module>::Name)
├── patterns.hpp              # IDA-style byte patterns (pattern::<module>::Name)
├── buttons.hpp               # kbutton table
├── convars.hpp               # ConVar / ConCommand catalogue
├── protobufs.hpp             # packed protobuf message layouts
├── engine/*.h                # hand-verified non-schema structs (CCSGOInput, CUserCmd, …)
├── impl/entity_system.hpp    # CGameEntitySystem + CHandle<T>::Get() resolvers
├── <module>/
│   ├── module.hpp            # topologically ordered includes for the module
│   ├── enums.hpp             # enum class definitions with exact underlying widths
│   └── <ClassName>.hpp       # one class per file in namespace sdk::<module>
└── .state/                   # internal state for signature self-healing & self-checks
```

Add `sdk/` to your C++20 include path and include one header:

```cpp
#include <sdk.hpp>

void example(bool menu_open) {
    // Resolves all interfaces, EntitySystem, SchemaManager, and ConVar cache in one call
    if (!sdk::setup()) return;

    sdk::Interfaces::input_system->SetRelativeMouseMode(!menu_open);

    if (!sdk::Interfaces::engine_client->is_in_game()) return;

    if (auto* pawn = sdk::EntitySystem::get_local_pawn()) {
        int hp      = pawn->get_health();
        bool scoped = pawn->is_scoped();
        (void)hp; (void)scoped;
    }

    if (auto* sv_cheats = sdk::Interfaces::convar->get_convar("sv_cheats")) {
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

Start CS2 (enter a match/practice map for full weapon coverage), then run:

```powershell
.\target\release\cs2-sdk.exe
```

- **From a console** (`PowerShell` / `cmd` / Windows Terminal): output stays in your parent
  console (if the shell is not elevated, `cs2-sdk.exe` elevates via UAC and attaches output
  back to the parent console automatically).
- **Double-click `cs2-sdk.exe`**: opens its own console window and waits for **`ESC`**
  before closing so you can inspect the output.

| Flag | Default | Description |
|---|---|---|
| `-f, --format <sdk\|legacy>` | `sdk` | Output format (`sdk` C++20 tree or `legacy` v2.1.x `include/`) |
| `-o, --output <DIR>` | `sdk` (`include` for legacy) | Output directory |
| `--legacy-json` | off | Also emit the legacy JSON + `schemas/*.hpp` contract for `cs2-sdk.com` / `discord-bot` / `heal.py` |
| `--legacy-output <DIR>` | `include` | Target directory for `--legacy-json` |
| `--diagnose-schemas` | off | Dump `type_scopes`, `global_scope` (`!GlobalTypes`), and base-class diagnostics to `.state/schema_diagnostics.json` |
| `--overrides <PATH>` | `overrides.toml` | Manual accessor name overrides (`"Class::m_field" = "new_name"`) |
| `--names-lock <PATH>` | `names.lock.toml` | Persistent lockfile keeping assigned accessor names stable across updates |
| `--methods <PATH>` | `methods.toml` | Explicit method definitions (`ret`, `args`, `signature`, `is_vfunc`) |
| `--layout` | off | Documented stub (requires field type byte sizes from `SchemaType`) |
| `-p, --process-name <NAME>` | `cs2.exe` | Target process |
| `--previous <DIR>` | `<out>/.state` | Previous dump/state directory for signature self-healing |
| `--skip-offsets` / `--skip-patterns` | off | Skip individual analysis stages |
| `--no-sound` | off | Silence UI audio cues |
| `-v / -vv / -vvv` | warn | Terminal log verbosity |

## How it stays accurate across CS2 updates

- **Runtime schema resolution**: every class accessor uses `SCHEMA_IN(module, class, field, name, ...)`
  keyed by `(module, class, field)` through `sdk::SchemaManager`, so game updates that only
  shift field offsets do not require regenerating or recompiling consumer code.
- **Per-module namespaces + `!GlobalTypes`**: each DLL lives in its own `sdk::<module>`
  namespace (`sdk::client`, `sdk::server`, `sdk::global_types`, …), preserving distinct
  layouts for same-named client/server classes.
- **Deterministic output & stable names**: modules, classes (topological), fields, enums,
  and methods are deterministically sorted, and `names.lock.toml` pins assigned accessor
  names across updates.
- **Strict signature uniqueness & self-healing**: every database pattern is checked for
  uniqueness in `.text`; stale signatures re-anchor from `.state/patterns.json` prologues.
- **Explicit method types**: class methods are emitted only from explicit `ret`/`args`
  declarations (`methods.toml` or annotated `Pattern` entries), and virtual method slots
  are resolved dynamically from `VTableMap` at dump time.

## Tests & Verification

```powershell
cargo test
cargo clippy --all-targets
cargo build --release
```

Contract changes are tracked in [CHANGELOG.md](CHANGELOG.md).

## License

MIT.
