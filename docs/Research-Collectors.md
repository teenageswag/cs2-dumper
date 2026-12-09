# Modular Research Collectors & Static/Live Architecture

`cs2-sdk` includes a modular, fault-isolated Source 2 research collector pipeline that runs **statically against installed CS2 binaries and VPK archives** (zero game process or UAC elevation required) as well as **dynamically against a live `cs2.exe` process** via `memflow`.

---

## 1. Architecture Overview

```text
src/
├── provenance.rs           # Confidence (confirmed/inferred/unknown), DataSource, VersionedOverrides
├── binary/                 # Shared zero-duplication binary parsers
│   ├── game_dir.rs         # Steam/CS2 auto-discovery, steam.inf parser, DLL & VPK locator
│   ├── pe_image.rs         # PE64 virtual image mapper, exports, PDB RSDS, single-pass RIP xref index
│   ├── sha256.rs           # Pure-Rust FIPS 180-4 SHA-256 hasher
│   ├── vpk.rs              # Native Valve VPK v1/v2 archive reader
│   └── keyvalues.rs        # Native Valve KeyValues (VDF) parser (items_game.txt, *.gameevents)
└── collectors/             # Independent, fault-isolated collectors with deterministic normalization
    ├── mod.rs              # Collector trait, CollectorContext (shared PE/pattern cache), CollectorRunner
    ├── metadata.rs         # BuildMetadataCollector
    ├── interfaces.rs       # InterfaceCollector
    ├── rtti.rs             # RTTICollector
    ├── vtables.rs          # VTableCollector
    ├── class_layouts.rs    # ClassLayoutCollector
    ├── schemas.rs          # SchemaCollector
    ├── globals.rs          # GlobalObjectsCollector
    ├── functions.rs        # FunctionCollector
    ├── convars.rs          # ConVarCollector
    ├── resources.rs        # ResourceCollector
    └── network.rs          # NetworkCollector
```

### Design Guarantees
1. **Independent Lifecycle & Fault Isolation**: Each collector implements `Collector::{id, name, collect, export}`. A runtime error in any collector is recorded without interrupting remaining collectors.
2. **Zero Duplicate Binary Reading**: `CollectorContext::load_pe` lazily maps each PE64 DLL once into `Arc<PeImage>` and shares it across all collectors. `CS2_PATTERNS` is likewise scanned once and cached.
3. **Deterministic Output**: Every map and vector is sorted deterministically (`BTreeMap` / canonical sort keys) before export.
4. **Unified SDK Output (Optional JSON)**: All collectors export directly into the unified `<output>/` C++23 SDK tree (`sdk.h`, `sdk_extended.h`, `interfaces/`, `structs/engine/`, `classes/modules/`, `functions/`, `globals/`, `convars/`, `network/`, `resources/`, `rtti/`, `metadata/`) in **both static and live modes**. Machine-readable `.json` files are strictly opt-in via `--json` (written under `<output>/data/`).

---

## 2. Collectors Reference

| Collector | CLI ID | Priority | Data Sources | C++ / Proto Outputs (`<out>/`) | Optional JSON (`--json`, `<out>/data/`) |
|---|---|---|---|---|---|
| `BuildMetadataCollector` | `metadata` | P2 | `steam.inf`, PE headers, CodeView PDB, SHA-256 | `metadata/build_info.h` | `data/metadata/build_metadata.json` |
| `InterfaceCollector` | `interfaces` | P0 | PE `CreateInterface` + `.CRT$XCU` `InterfaceReg` (`iced-x86`), live `memflow` | Feeds `interfaces/all_interfaces.h` & `vtables.h` | `data/interfaces/interfaces.json` |
| `RTTICollector` | `rtti` | P0 | MSVC x64 `CompleteObjectLocator`, `TypeDescriptor`, `ClassHierarchyDescriptor`, `BaseClassDescriptor`, vtables | `rtti/hierarchy.h` | `data/rtti/{rtti_summary.json,modules/*.json}` |
| `VTableCollector` | `vtables` | P0 | RTTI vtables, `IAppSystem` verified base slots, pattern RVA cross-ref, PE exports, `iced-x86` stubs, IDA overrides | `interfaces/vtables.h` (+ enriches `all_interfaces.h`) | `data/vtables/vtables.json` |
| `ClassLayoutCollector` | `class_layouts` | P0 | Non-Schema RTTI classes, MSVC scalar deleting destructor `sizeof(T)`, constructor writes (`iced-x86`), IDA Hex-Rays overrides | `structs/engine/{all.h,<subsystem>.h}` | `data/classes/non_schema_classes.json` |
| `SchemaCollector` | `schemas` | P1 | Live `ISchemaSystem` & static PE `SchemaClassInfoData_t` / `SchemaEnumInfoData_t` across 52 `InstallSchemaBindings` DLLs | Feeds unified `classes/modules/*.h` | `data/schemas/{schemas_summary.json,modules/*.json}` |
| `GlobalObjectsCollector` | `globals` | P1 | `pelite` `dw*` patterns, `CS2_PATTERNS` `p*` globals, `schemasystem.dll` singleton, overrides | `globals/globals.h` | `data/globals/globals.json` |
| `FunctionCollector` | `functions` | P1 | `CS2_PATTERNS` across CS2 DLLs + Steam `GameOverlayRenderer64.dll`, cross-linked with RTTI/vtable indices, overrides | `functions/catalog.h` | `data/functions/functions.json` |
| `ConVarCollector` | `convars` | P2 | Static `.CRT$XCU` ConVar/ConCommand registration clustering (`iced-x86`), baseline/live enrichment | `convars/convars_dump.h` | `data/convars/convars.json` |
| `ResourceCollector` | `resources` | P2 | Native VPK v2 (`csgo/pak01_dir.vpk`, `core/pak01_dir.vpk`) + KeyValues `items_game.txt` & `resource/*.gameevents` | `resources/items_game.h` | `data/resources/{items_game,weapons,paint_kits,vpk_inventory}.json` |
| `NetworkCollector` | `network` | P2 | Embedded `FileDescriptorProto` + libprotobuf `DescriptorTable` across 16+ protobuf DLLs, VPK `*.gameevents` | `network/protobufs.h`, `network/proto/*.proto` | `data/network/{protobufs,net_messages,gameevents}.json` |

---

## 3. Execution Modes & CLI Parameters

| Flag | Description |
|---|---|
| `--mode <auto\|static\|live>` | Execution mode. `auto` attaches to `cs2.exe` if running, otherwise runs static offline analysis. `static` never requires `cs2.exe` or UAC elevation and still emits the full unified C++23 SDK. `live` requires a running `cs2.exe`. |
| `--json` | Also emit machine-readable JSON files into `<output>/data/` (off by default so `<output>/` stays a clean C++ SDK). |
| `--game-dir <PATH>` | Explicit path to `Counter-Strike Global Offensive/game` (auto-detected via `CS2_GAME_DIR`, Steam registry, and `libraryfolders.vdf` if omitted). |
| `--collectors <LIST>` | Comma-separated subset of collectors to run (e.g. `--collectors metadata,interfaces,vtables,rtti`). |
| `--skip-collector <LIST>` | Comma-separated collectors to skip (e.g. `--skip-collector rtti,class_layouts`). |
| `--overrides-dir <PATH>` | Directory containing versioned TOML overrides (default: `overrides`). |
| `--research-out <PATH>` | Optional separate directory for collector exports (default: merged directly into `<output>`). |
| `--no-research` | Disable the extended collector pass during live SDK dumps. |

### Examples

```powershell
# Unified static C++23 SDK (pure C++ + .proto, zero JSON clutter, no game process required)
.\cs2-sdk.exe --run --mode static -o sdk --no-sound

# Unified static C++23 SDK + optional JSON exports under sdk/data/
.\cs2-sdk.exe --run --mode static --json -o sdk --no-sound

# Run only P0 interfaces, RTTI, vtables, and non-schema engine struct layouts
.\cs2-sdk.exe --run --mode static --collectors metadata,interfaces,rtti,vtables,class_layouts -o sdk

# Run only P2 protobuf/.proto generation and VPK resource extraction
.\cs2-sdk.exe --run --mode static --collectors resources,network -o sdk
```

---

## 4. Provenance, Confidence Levels & Safety Rules

Every emitted fact carries explicit `confidence` and `source` fields:

- **`confidence`**:
  - `confirmed` — directly verified by PE structure, MSVC RTTI, Schema binding, libprotobuf `DescriptorTable`, VPK data, unique pattern match, or explicitly verified override.
  - `inferred` — derived via static disassembly heuristics (e.g. constructor allocation size, stub return type, Hex-Rays decompiled field access, or baseline type cross-reference).
  - `unknown` — insufficient evidence; no name/type/size is fabricated.
- **`source`**: `schema` | `rtti` | `decompile` | `pattern` | `override` | `pe` | `protobuf` | `vpk` | `unknown`.

### C++ Header Safety Rules (`ClassLayoutCollector`)
- Unidentified virtual methods are ALWAYS named `unknown` (never guessed).
- Unknown byte ranges inside structs are emitted as explicit `std::uint8_t _pad_0x...[...]`.
- `static_assert(sizeof(...))` is emitted **ONLY** when `size_confidence == confirmed`.
- `static_assert(offsetof(...))` is emitted **ONLY** when `field.confidence == confirmed`.

---

## 5. Versioned Overrides (`overrides/`)

Overrides are layered automatically in order:
1. `overrides/common.toml` — version-independent ABI facts (e.g. standard DirectX 11 `IDXGISwapChain::Present` slot 8, `ResizeBuffers` slot 13).
2. `overrides/<build>.toml` — build-bound overrides matching `steam.inf` `ClientVersion` (e.g. `overrides/2000952.toml`), generated from reproducible headless IDA Pro + Hex-Rays analysis.

Overrides never break automatic discovery: if a build file is absent, the dumper runs cleanly with automatic detection alone.

---

## 6. Reproducible Headless IDA Pro Analysis (`tools/ida/`)

IDA Pro is strictly an **optional research accelerator** — the Rust dumper has zero runtime dependency on IDA.

To reproduce the Hex-Rays analysis on your installed CS2 build:

```powershell
# 1. Run headless IDA Pro 9.x / 8.x analysis across core Source 2 DLLs
python tools/ida/run_ida_analysis.py

# 1b. (Optional) Include large gameplay DLLs (client.dll, server.dll) using pre-built .i64 databases
python tools/ida/run_ida_analysis.py --modules client.dll,server.dll --i64-dir "C:\path\to\ida_files" --max-decompile 256 --timeout 600

# 2. Generate versioned overrides/<build>.toml from the Hex-Rays JSON outputs
python tools/ida/summarize_ida.py tools/ida/out/2000952 --emit-overrides overrides/2000952.toml

# 3. Re-run the Rust dumper to emit the unified SDK (add --json for data/*.json)
cargo run --bin cs2-sdk -- --run --mode static --json -o sdk --no-sound

# 4. Validate all headers, PROTOs, and optional JSON artifacts
python tools/verify/validate_research_dump.py sdk
```

---

## 7. Known Limitations

1. **Retail stripped Schema metadata**: Current CS2 retail builds strip `MNetworkEnable`, `MNetworkVarNames`, and `MNetworkChangeCallback` strings from `client.dll`, `server.dll`, and `schemasystem.dll` (verified empirically: 0 occurrences on disk and in live `SchemaSystem`). The collector preserves full parsing support for builds that retain them.
2. **Static Schema `SchemaType*` pointers**: On disk, `SchemaClassFieldData_t::type` is `nullptr` until `InstallSchemaBindings` executes at runtime. Static mode captures confirmed class names, sizes, alignments, base classes, field names, and exact field offsets across 36 scopes (8,097 classes / 36,083 fields / 1,686 enums) and cross-annotates types from live/baseline schema data (tagged `inferred`) or `unknown`. Running in `--mode live` with `cs2.exe` yields 100% runtime-confirmed `SchemaType*` and `!GlobalTypes`.
3. **Live ConVar current values & min/max**: Static mode extracts 4,942+ ConVar/ConCommand registrations (`name`, `rva`, `flags`, `description`, `module`) directly from `.CRT$XCU` thunks; runtime-mutated `current_value` requires live mode.
4. **Stripped PDB symbols**: Retail CS2 DLLs ship without public PDBs. Unidentified vtable methods keep `name = "unknown"` alongside their verified index, RVA, calling convention, and (where decompiled) Hex-Rays prototype.

---

## 8. Updating After a New CS2 Patch

1. Update CS2 via Steam and verify `game/csgo/steam.inf` (`ClientVersion` / `PatchVersion`).
2. Run offline pattern verification:
   ```powershell
   $env:CS2_GAME_DIR = "<path-to-CS2>\game"
   python tools/verify/dbscan.py
   ```
3. Run the static research dump:
   ```powershell
   cargo run --bin cs2-sdk -- --run --mode static -o sdk --no-sound
   python tools/verify/validate_research_dump.py sdk/research
   ```
4. (Optional) Re-run headless IDA Pro Hex-Rays to generate `overrides/<new_build>.toml`:
   ```powershell
   python tools/ida/run_ida_analysis.py
   python tools/ida/summarize_ida.py tools/ida/out/<new_build> --emit-overrides overrides/<new_build>.toml
   ```
5. (Optional, with `cs2.exe` running) Run `--mode live` to refresh live `SchemaSystem` (`!GlobalTypes`) and self-heal any drifted patterns via `tools/verify/heal.py --apply`.
6. Run `cargo test` to verify zero regressions.
