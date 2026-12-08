# Contributing

Issues and pull requests are welcome. Every signature, struct offset, or helper added to
`cs2-sdk` should be verified directly against the CS2 binary.

## Adding or fixing a signature

All signatures live in `src/patterns/database.rs`, grouped by module:

```rust
Pattern {
    name: "CSwapChainDx11_CreateSwapChain",
    module: "rendersystemdx11.dll",
    needle: "44 88 4C 24 20 55 53 57 41 54",
    resolve: NONE,
    extra_off: 0,
    prototype: "bool __fastcall sub_18003E7D0(__int64 a1, __int64 *a2, __int64 a3, char a4)",
    ..Pattern::DEFAULT
},
```

| Field | Rule |
|---|---|
| `name` | `Class_Method` when scoped to a class, or bare community name when unambiguous. Globals resolved by `RIPREL_*` start with `p`. |
| `module` | Target DLL (`client.dll`, `engine2.dll`, `tier0.dll`, `schemasystem.dll`, …) |
| `needle` | IDA-style space-separated hex with `?` wildcards. Must match **exactly once** in `.text` (or `.rdata` for data). Wildcard all RIP-relative displacements, `call`/`jmp` offsets, and stack/struct displacements. |
| `resolve` | `NONE`, `REL32_1`, `RIPREL_3` / `RIPREL_2` |
| `extra_off` | Byte adjustment applied to a `NONE` match (normally `0`) |
| `prototype` | Informational Hex-Rays prototype (never used for automatic C++ method typing) |

To expose a signature as a C++ class method in the generated SDK, add an entry to `methods.toml`
with explicit `class`, `module`, `method`, `ret`, `args`, and optional `is_static` / `is_const`
/ `is_vfunc`.

## Codebase map

| Path | Responsibility |
|---|---|
| `src/main.rs` | Unified entry point (`#![windows_subsystem = "windows"]`): launches Native Shell GUI with no arguments or attaches to parent console in CLI mode |
| `src/events.rs` | UI-agnostic `DumpEvent`, `SoundCue`, and cooperative `CancelToken` |
| `src/config.rs` | `AppConfig`, `LogVerbosity`, auto-saved `cs2-sdk.toml` persistence |
| `src/pipeline.rs` | Reusable `run_dump` and `run_diagnose_schemas` pipeline independent of CLI/GUI |
| `src/process_probe.rs` | Non-intrusive WinAPI `CreateToolhelp32Snapshot` live `cs2.exe` PID probe for the GUI header |
| `src/console.rs` | `AttachConsole(ATTACH_PARENT_PROCESS)` (preserving pipes/redirects) and UAC helpers |
| `src/cli.rs` | `clap` CLI argument parser and headless runner |
| `src/cli_output.rs` | ANSI stdout renderer and audio cues for CLI mode |
| `src/gui/` | Native Shell desktop GUI (`mod.rs`, `state.rs`, `theme.rs`) |
| `src/bin/live.rs` | Non-intrusive loopback HTTP memory inspector (`127.0.0.1:13380`) |
| `src/patterns/mod.rs` | PE-section-aware scanner, `iced-x86` instruction-aware pattern synthesizer, self-healing, alias folding |
| `src/patterns/database.rs` | Master signature database |
| `src/patterns/writers.rs` | `patterns/patterns.h` (`sdk::Patterns::<Module>::<CONST>`) emitter |
| `src/analysis/` | Live process walkers: `offsets.rs`, `schemas.rs`, `interfaces.rs`, `manual_iface.rs`, `vtables.rs`, `rtti.rs`, `protobufs.rs`, `buttons.rs` |
| `src/checks.rs` | Post-dump self-checks (`status.json`), including `protobufs_vs_engine` |
| `src/sdk/` | C++23 SDK pipeline: `model.rs`, `builder.rs`, `naming.rs`, `type_parser.rs`, `methods.rs`, `emitter.rs`, `core_emit.rs`, `vendor_logger.rs`, `schema_emit.rs`, `interfaces_emit.rs`, `convars_emit.rs`, `structs_emit.rs`, `classes_emit.rs`, `functions_emit.rs`, `README.md`, `vendor/logger/` |
| `src/source2/` | Read-only memory models of Source 2's schema system, containers, and `CreateInterface` |
| `src/memory/` | `memflow` process and module memory helpers |
| `tests/sdk_tests.rs`, `tests/gui_tests.rs`, `tests/golden/` | SDK integration tests, headless Native Shell GUI tests, determinism checks, and golden snapshots |

## Running tests & C++23 verification

```powershell
# Rust unit + integration tests
cargo test

# Update golden snapshots after intentional emitter changes
$env:UPDATE_GOLDEN='1'; cargo test

# Export both split and header-only SDKs from include/schemas/schemas.json for clang++ verification
$env:CS2_SYNTAX_CHECK_DIR='path\to\tmp_sdk'; cargo test

# Lint & release build
cargo clippy --all-targets
cargo build --release
```

Generated C++23 output (both default `.h + .cpp` and `--header-only`) is expected to compile
and link cleanly with `clang++ -std=c++23 -Wall -Wextra -Werror`.
