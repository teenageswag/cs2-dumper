# Documentation

`cs2-sdk` is an external Counter-Strike 2 **C++23** SDK generator. It attaches to a running
`cs2.exe` (read-only via [memflow](https://github.com/memflow/memflow)), reads Source 2's
live schema system (including `!GlobalTypes`), instruction-aware signatures (`iced-x86`),
interfaces/vtables, and protobuf verification tables, and writes a clean, update-resilient
`sdk/` tree directly from memory.

By default `cs2-sdk` emits modular **`.h` + `.cpp`** pairs with compact per-module schema
headers; pass `--header-only` for inline `.h`-only output or `--per-class-headers` for one
file per schema class.

## Latest verification (v4.1.0)

| Metric | Value |
|---|---|
| CLI / TUI | Interactive 4-tab TUI (`ratatui` + `crossterm`, EN/RU, auto-saved `cs2-sdk.toml`, on-demand dump) + `--run` headless mode |
| Target C++ standard | **C++23** (`clang++ -std=c++23 -Wall -Wextra -Werror` clean in both split and `--header-only` modes, 2-TU ODR link verified) |
| Schema coverage (build 14201 fixture) | **5,000+ classes** across **33 generated module/enum headers** (`client`, `server`, `global_types`, …) — 0 syntax errors |
| Pattern engine | `iced-x86` whole-instruction decoder & wildcard synthesizer (`sdk::Patterns::<Module>::<CONST>`) |
| Bundled logging | `sdk/vendor/logger/` (overridable via `#define SDK_EXTERNAL_LOGGER`) |

## Pages

| Page | What it covers |
|---|---|
| [Getting Started](Getting-Started.md) | Building, running `cs2-sdk.exe`, and integrating `sdk/` (split `.h + .cpp` or `--header-only`) in C++23 |
| [Output Layout](Output-Layout.md) | Exact `sdk/` folder tree, namespaces, emit modes, and `.state/` internal state |
| [Schemas](Schemas.md) | `SCHEMA` / `SCHEMA_IN` (mutable + const), `sdk::<module>`, short aliases, `overrides.toml`, `names.lock.toml` |
| [Interfaces and Vtables](Interfaces-and-Vtables.md) | `Interfaces::*`, modular `CEngineClient`/`CInputSystem`/`ISchemaSystem`, `all_interfaces.h`, dynamic vfunc resolution |
| [Signatures](SIGNATURES.md) | `iced-x86` synthesizer, pattern database, `sdk::Patterns::*`, `methods.toml`, PE-section-aware `Memory::find_pattern()` |
| [Engine Structs](Engine-Structs.md) | Real C++ engine structs (`CUserCmd`, `CCSGOInput`, `CViewSetup`, `CSwapChainDx11`, `CUtlVector`, `RepeatedPtrField`) with `static_assert` |
| [Status and Self-Healing](Status-and-Self-Healing.md) | Self-checks (`.state/status.json`) and prologue-based signature re-anchoring |
| [Contributing](Contributing.md) | Code layout, tests, and signature verification standards |
| [FAQ](FAQ.md) | Common questions |
| [Changelog](../CHANGELOG.md) | Contract changes and release history |
| [Source 2 VFX/VCS notes](research/SOURCE2_VFX_VCS_INTEL.md) | Archived reverse-engineering note on material/shader compilation |
