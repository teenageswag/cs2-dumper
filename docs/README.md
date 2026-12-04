# Documentation

`cs2-sdk` is an external Counter-Strike 2 C++20 SDK generator. It attaches to a running
`cs2.exe` (read-only via [memflow](https://github.com/memflow/memflow)), reads Source 2's
live schema system (including `!GlobalTypes`), signatures, interfaces/vtables, protobufs,
and runtime tables, and writes a ready-to-use header-only C++20 `sdk/` tree directly from
memory.

For backward compatibility with [cs2-sdk.com](https://cs2-sdk.com) and the
[Discord bot](Discord-Bot.md), pass `--legacy-json` (or `--format legacy`) to emit the
`include/` JSON contract alongside or instead of `sdk/`.

## Latest live verification (CS2 build 14201)

| Metric | Value |
|---|---|
| CS2 build | **14201** |
| Signatures | 578 / 578 resolved, 0 ambiguous |
| Schema (`sdk/`) | **5,108 classes** and **1,101 enums** across 19 scopes (including `!GlobalTypes`: 1,808 classes, 532 enums) |
| Interfaces | 111 RTTI-named vtable classes |
| Generated SDK files | 5,146 files (`clang++ -std=c++20` & MSVC `cl /Zs /std:c++20` clean) |
| BuildReport issues | 0 unresolved bases, 0 out-of-bounds fields, 0 warnings |

## Pages

| Page | What it covers |
|---|---|
| [Getting Started](Getting-Started.md) | Building, running `cs2-sdk.exe`, and integrating `sdk/sdk.hpp` in C++20 |
| [Output Layout](Output-Layout.md) | Exact `sdk/` tree, `.state/` internal state, and `--legacy-json` `include/` contract |
| [Schemas](Schemas.md) | `SCHEMA_IN`, `sdk::<module>`, `!GlobalTypes`, `void* <name>_ptr()`, `overrides.toml`, `names.lock.toml` |
| [Interfaces and Vtables](Interfaces-and-Vtables.md) | `sdk::interfaces::<module>::<Class>`, `sdk::get_interface<T>()`, and `vtables.json` |
| [Signatures](SIGNATURES.md) | Pattern database, resolve kinds, uniqueness checks, `methods.toml`, runtime `sdk::find()` |
| [Offsets](Offsets.md) | Resolved globals in `offsets.hpp` and legacy `offsets.json` |
| [Protobufs](Protobufs.md) | Packed protobuf message layouts (`protobufs.hpp`) |
| [Engine Structs](Engine-Structs.md) | Hand-verified non-schema structs (`CCSGOInput`, `CUserCmd`, `CSwapChainDx11`, …) |
| [Catalogues](Catalogues.md) | ConVars, buttons, game events, weapons, entities |
| [Status and Self-Healing](Status-and-Self-Healing.md) | Self-checks (`status.json`) and prologue-based signature re-anchoring |
| [Website](Website.md) | cs2-sdk.com integration (served from `--legacy-json` output) |
| [API](API.md) | JSON API reference |
| [Discord Bot](Discord-Bot.md) | Slash commands and self-hosting |
| [Contributing](Contributing.md) | Code layout, tests, and signature verification standards |
| [Architecture Analysis](ANALYSIS.md) | Detailed codebase analysis (Phase 1) |
| [SDK Rewrite Plan](PLAN.md) | Architecture and design decisions for the direct C++20 SDK generator (Phase 2) |
| [Changelog](Changelog.md) | Historical release notes (see root [`CHANGELOG.md`](../CHANGELOG.md) for SDK rewrite contract changes) |
| [FAQ](FAQ.md) | Common questions |
| [Source 2 VFX/VCS notes](research/SOURCE2_VFX_VCS_INTEL.md) | Archived reverse-engineering note on material/shader compilation |
