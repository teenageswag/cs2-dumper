# cs2-sdk Documentation

`cs2-sdk` is an external Counter-Strike 2 C++23 SDK generator for Windows with a Native Shell desktop GUI and CLI mode in one binary.

## Dumper Guides

| Page | Contents |
|---|---|
| [Getting Started](Getting-Started.md) | Build requirements, running GUI/CLI, CMake and Visual Studio integration, troubleshooting |
| [Desktop GUI Guide](GUI-Guide.md) | Window layout, parameters, background execution, cancellation, keyboard shortcuts |
| [Output Layout](Output-Layout.md) | Generated `sdk/` tree, split vs `--header-only` vs `--per-class-headers`, `manifest.json`, `.state/` |
| [Research Collectors](Research-Collectors.md) | Static/live modular collectors (Interfaces, VTables, RTTI, Non-Schema Layouts, Schemas, Globals, Functions, ConVars, Protobufs/`.proto`, VPK `items_game`), provenance model, IDA Pro headless scripts |
| [Status and Self-Healing](Status-and-Self-Healing.md) | `.state/status.json` self-checks and prologue-based signature re-anchoring |
| [FAQ](FAQ.md) | Common questions on GUI/CLI modes, C++23, UAC, logging, and updates |

## Generated C++23 SDK Guides

| Page | Contents |
|---|---|
| [SDK Usage Guide](SDK-Usage-Guide.md) | C++23 recipes: `SDK::setup()`, ESP loop, hitboxes, `TraceManager`, `CUserCmd`, `CCSGOInput`, `IEngineCvar`, `CSwapChainDx11` |
| [Schemas](Schemas.md) | `SCHEMA`/`SCHEMA_IN`, short aliases, helpers, `overrides.toml`, `methods.toml`, `names.lock.toml` |
| [Interfaces and Vtables](Interfaces-and-Vtables.md) | `sdk::Interfaces`, modular interfaces, `all_interfaces.h`, dynamic vfunc resolution |
| [Engine Structs](Engine-Structs.md) | Engine structs with `static_assert` and live protobuf verification |
| [Signatures](SIGNATURES.md) | `iced-x86` synthesizer, `sdk::Patterns::*`, `Memory::find_pattern()` |
| [Bundled Russian SDK README](../src/sdk/README.md) | Russian C++23 guide copied into every generated `sdk/README.md` |

## Maintenance

| Page | Contents |
|---|---|
| [Contributing](Contributing.md) | Codebase map, adding signatures/methods, Rust and C++23 tests |
| [Changelog](../CHANGELOG.md) | Version history |
