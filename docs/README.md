# cs2-sdk Documentation

`cs2-sdk` is an external Counter-Strike 2 **C++23 SDK generator** with a built-in interactive
terminal UI (**TUI**). It attaches to a running `cs2.exe` (read-only via
[memflow](https://github.com/memflow/memflow)), inspects live Source 2 schemas (`!GlobalTypes`
included), signatures (`iced-x86`), interfaces/vtables, and protobuf descriptors, and emits a
self-contained, update-resilient `sdk/` tree directly from memory.

## Verified Status (`v4.1.0`)

| Area | Verification |
|---|---|
| Interactive CLI / TUI | 4-tab `ratatui` + `crossterm` TUI (`Dashboard`, `Settings`, `Diagnostics`, `Report`), `Live Dump Runner`, EN/RU i18n, auto-saved `cs2-sdk.toml`, plus `--run` headless mode (`TestBackend` tested at `120×36` and `80×24`) |
| Generated C++23 SDK | Compiles and links cleanly with `clang++ -std=c++23 -Wall -Wextra -Werror` in **both** default split (`.h + .cpp`, 16 SDK TUs + 2 consumer TUs) and `--header-only` (2-TU ODR link check) |
| Schema Coverage | **5,000+ real CS2 classes** across **33 generated module/enum headers** (`client`, `server`, `global_types`, …) — 0 syntax errors |
| Pattern Engine | `iced-x86` whole-instruction decoder & wildcard synthesizer (`sdk::Patterns::<Module>::<CONST>`) |
| Bundled Logger | `sdk/vendor/logger/` (overridable via `#define SDK_EXTERNAL_LOGGER`) |

---

## Using the Dumper & TUI

| Page | What it covers |
|---|---|
| [Getting Started](Getting-Started.md) | Building `cs2-sdk.exe`, first run, CMake & Visual Studio integration, troubleshooting |
| [Interactive TUI Guide](TUI-Guide.md) | Complete guide to all 4 TUI tabs, Live Dump Runner, 15 settings, `cs2-sdk.toml`, keybindings, and `--run` |
| [Output Layout](Output-Layout.md) | Exact `sdk/` tree, split vs `--header-only` vs `--per-class-headers`, namespaces, `manifest.json`, `.state/` |
| [Status and Self-Healing](Status-and-Self-Healing.md) | Live self-checks (`.state/status.json`) and automatic prologue-based signature re-anchoring |
| [FAQ](FAQ.md) | Quick answers on C++23, modes, UAC, logging, exceptions, and updates |

## Using the Generated C++23 SDK

| Page | What it covers |
|---|---|
| [C++23 SDK Usage Guide (Cookbook)](SDK-Usage-Guide.md) | Copy-paste C++23 recipes: `SDK::setup()`, ESP loop, hitboxes, `TraceManager`, `CUserCmd`, `CCSGOInput`, `IEngineCvar`, `CSwapChainDx11` |
| [Schemas & Customization](Schemas.md) | `SCHEMA`/`SCHEMA_IN` (mutable + `const`), short aliases, built-in helpers, Hungarian naming, `overrides.toml`, `methods.toml`, `names.lock.toml` |
| [Interfaces and Vtables](Interfaces-and-Vtables.md) | `sdk::Interfaces::*`, modular `CEngineClient`/`CInputSystem`/`ISchemaSystem`, `all_interfaces.h`, dynamic vfunc resolution |
| [Engine Structs](Engine-Structs.md) | Real C++ engine structs (`CUserCmd`, `CCSGOInput`, `CViewSetup`, `CSwapChainDx11`, `CUtlVector`, `RepeatedPtrField`) with `static_assert` |
| [Signatures & Patterns](SIGNATURES.md) | `iced-x86` synthesizer, `sdk::Patterns::*`, PE-section-aware `Memory::find_pattern()`, resolve kinds |
| [Bundled Russian SDK README](../src/sdk/README.md) | The Russian developer manual embedded as `sdk/README.md` in every generated SDK |

## Maintenance & Contributing

| Page | What it covers |
|---|---|
| [Contributing](Contributing.md) | Codebase map, adding signatures/methods, running Rust tests and `clang++` C++23 verification |
| [Changelog](../CHANGELOG.md) | Release notes and contract history (`v3.0.0` → `v4.1.0`) |
| [Source 2 VFX/VCS Notes](research/SOURCE2_VFX_VCS_INTEL.md) | Archived reverse-engineering note on material/shader compilation |
