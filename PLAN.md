# PLAN: Comprehensive CS2 SDK & Source 2 Architecture Dumper

## 1. Repository Audit & Baseline Findings

### 1.1 Existing Codebase (`cs2-sdk` v5.0.0)
- **Language & Toolchain**: Rust (edition 2024), `pelite` 0.10, `iced-x86` 1.21, `memflow` 0.2 + `memflow-native`, `clap` 4.5, `serde`/`serde_json`/`toml`, `nsh-*` Native Shell GUI.
- **Current Execution Model**: Strictly **live-process only** (`memflow` attach to `cs2.exe`). No static/offline PE analysis of installed CS2 DLLs or VPK archives.
- **Current Pipeline (`src/pipeline.rs`)**:
  1. `analysis::analyze_all`:
     - `buttons.rs` — linked list walk of `KeyButton` in `client.dll`.
     - `interfaces.rs` — walks loaded modules exporting `CreateInterface`, reads `s_pInterfaceRegs` linked list via RIP-rel resolution.
     - `offsets.rs` — `pelite` pattern scan across 5 hardcoded modules (`client.dll`, `engine2.dll`, `inputsystem.dll`, `matchmaking.dll`, `soundsystem.dll`).
     - `schemas.rs` — reads `ISchemaSystem` in `schemasystem.dll`, walks `type_scopes` + `global_scope` (`!GlobalTypes`). Missing `static_fields` (`SchemaStaticFieldData`), full `SchemaType` category/atomic metadata, and rich metadata values beyond `MNetworkChangeCallback` / `MNetworkVarNames`.
     - `vtables.rs` — walks primary vtable of `CreateInterface` singletons only (up to 256 slots), uses `rtti.rs` for `TypeDescriptor` class name ONLY (ignores `ClassHierarchyDescriptor`, `BaseClassDescriptor`, multiple inheritance, secondary vtables, and non-interface classes).
  2. `patterns::scan_all` — PE-section-aware IDA pattern scanner over 597 entries in `src/patterns/database.rs` with `iced-x86` pattern synthesis and prologue self-healing.
  3. `manual_iface::discover` — discovers vtable-only singletons from `p*` pattern hits.
  4. `analysis::protobufs` — scans ONLY 4 modules (`client.dll`, `engine2.dll`, `networksystem.dll`, `server.dll`) in live memory for `DescriptorTable` + `FileDescriptorProto`, parses only message names/fields (ignores enums, package, syntax, imports, oneofs, filename), and ONLY uses results internally in `checks.rs` (does not export `.json`, `.hpp`, or `.proto`).
  5. `sdk::build_model` + `sdk::write_sdk` — emits C++23 SDK under `sdk/` (`sdk.h`, `core/`, `patterns/patterns.h`, `schema/`, `interfaces/`, `convars/`, `structs/`, `classes/`, `functions/`, `manifest.json`, `.state/`).

### 1.2 Baseline Metrics
- **Installed CS2 Version (Static Target)**:
  - Path: `D:\Applications\Usual\Steam\steamapps\common\Counter-Strike Global Offensive\game`
  - `steam.inf`: `ClientVersion=2000952`, `ServerVersion=2000952`, `PatchVersion=1.42.0.1`, `SourceRevision=11314713`, `VersionDate=Dec 07 2026 13:47:54`
  - Installed binaries: **111 DLLs** (`game/bin/win64/*.dll` + `game/csgo/bin/win64/*.dll`), of which **57 DLLs export `CreateInterface`**, **52 DLLs export `InstallSchemaBindings`**, and **18 DLLs embed Protobuf `FileDescriptorProto` blobs**.
  - `pak01_dir.vpk`: `csgo/pak01_dir.vpk` (8.18 MB, VPK v2) + `core/pak01_dir.vpk` (85 KB, VPK v2).
  - IDA Pro: `D:\Applications\Utilities\IDA Pro\idat.exe` (IDA Professional 9.3, **Hex-Rays x64 decompiler verified available in headless mode**).
- **Previous Live Dump Baseline (`include/`, v2.1.11, build `14201` / client `2000950`)**:
  - Interfaces: **110** across **31** modules; **6,880** vtable method slots; **34** named methods (0.49%); **0** reconstructed prototypes/calling-conventions/provenance.
  - Non-Schema RTTI classes: **0** (only 12 hand-coded structs in `engine_structs.json`).
  - Schemas: **18** modules, **3,300** classes, **17,078** fields, **569** enums (no `static_fields`, no `!GlobalTypes` in that dump).
  - Global Offsets: **32** across **5** modules.
  - Patterns: **578** entries (**528** unique functions); current `database.rs` has **597** entries (**594** match CS2 DLLs on `2000952`, 3 live in Steam's `GameOverlayRenderer64.dll`, 1 multi-hit `CreateEntityByName_Client`).
  - Protobufs: **4** modules, **1,993** messages, **0** `.proto` files emitted, **0** exported JSON/HPP in v5.0.0.
  - ConVars/ConCommands: **4,140** convars + **1,191** commands in old v2.1.11; **0** dumped in v5.0.0.
  - GameEvents: **273** in old v2.1.11; **0** dumped in v5.0.0.
  - VPK Resources (`items_game`, paint kits, definition indices): **0**.
  - Build Metadata (SHA-256, PE timestamps, `steam.inf`): **0**.

### 1.3 Comparison with Public Projects
| Capability | `a2x/cs2-dumper` | `neverlosecc/source2gen` | `cs2-sdk` v5.0.0 (Before) | Target Architecture (After) |
|---|---|---|---|---|
| Execution mode | Live (`memflow`) | Internal DLL | Live (`memflow`) | **Static PE/VPK + Live (`memflow`) + Auto** |
| Interfaces & VTables | `CreateInterface` list (live, RVAs only) | None | Live `CreateInterface` + primary vtable (34 named) | **All 57+ DLLs statically + live, full RTTI, signatures/prototypes, confidence/source** |
| Non-Schema RTTI Classes | None | None | Single-vtable name only | **Full MSVC RTTI graph (COL/CHD/BCD), all vtables, static layout recovery + HPP/JSON** |
| Schema System | Live `SchemaSystem` (classes/enums/offsets) | Internal `SchemaSystem` (classes, enums, `static_fields`, metadata) | Live `SchemaSystem` + `!GlobalTypes` | **Live + Static PE `SchemaClassInfoData`/`SchemaEnumInfoData` + `static_fields` + full metadata** |
| Globals & Functions | ~30 `dw*` offsets + buttons | None | 32 `dw*` + 597 patterns | **Structured `GlobalObjectsCollector` + `FunctionCollector` with provenance & build binding** |
| Protobufs & `.proto` | None | None | Internal 4-module check only | **All 18+ DLLs -> full `.proto` files + JSON + HPP + Net/SVC/CLC/UserMsg/GameEvents** |
| ConVars & Resources | None | None | C++ wrapper only | **Static + live ConVar/ConCommand + native VPK v2 (`items_game`, paint kits, gameevents)** |
| Build Provenance | Build number | None | Build number | **`steam.inf`, build number, all DLL SHA-256 / PE timestamps / image sizes** |

---

## 2. Target Architecture

### 2.1 Shared Binary & Provenance Layer
- `src/binary/`:
  - `pe_image.rs`: Unified PE64 loader (reads on-disk DLLs mapped to virtual layout just like live images, plus PE header metadata, exports, sections, timestamps, debug PDB info, SHA-256). Eliminates duplicate PE parsing across collectors.
  - `game_dir.rs`: Automatic CS2 & Steam installation discovery (CLI `--game-dir`, `CS2_GAME_DIR` env, Steam registry `HKCU/HKLM` + `libraryfolders.vdf`, fallback common paths), `steam.inf` parser, module locator (`game/bin/win64`, `game/csgo/bin/win64`, Steam root for `GameOverlayRenderer64.dll`).
  - `vpk.rs`: Native Valve VPK v2 archive reader (directory tree parser + chunk extraction from `pak01_dir.vpk` / `pak01_NNN.vpk`).
  - `keyvalues.rs`: Native Valve KeyValues (VDF) text parser for `items_game.txt` and `*.gameevents`.
- `src/provenance.rs`:
  - `Confidence` enum: `Confirmed`, `Inferred`, `Unknown`
  - `DataSource` enum: `Schema`, `Rtti`, `Decompile`, `Pattern`, `Override`, `Pe`, `Protobuf`, `Vpk`
  - `VersionedOverrides`: loads `overrides/common.toml` + `overrides/<build>.toml` (version-bound overrides for interface method names/prototypes, class layouts/sizes/fields, global types, and function definitions).

### 2.2 Modular Collector Architecture (`src/collectors/`)
Each collector implements a common `Collector` trait with:
- Unique `id()` (`metadata`, `interfaces`, `vtables`, `rtti`, `class_layouts`, `schemas`, `globals`, `functions`, `convars`, `network`, `resources`)
- Independent `collect(&mut CollectorContext) -> Result<CollectorOutput>`
- Fault isolation (a collector error logs & records `status: "error"` without stopping remaining collectors)
- Deterministic normalization (sorted maps/vecs, canonical RVAs, deduplicated entries)
- CLI enable/disable (`--collectors a,b,c`, `--skip-collector x`, `--mode static|live|auto`, `--game-dir <path>`, `--research-out <dir>`)

Collectors:
1. **`BuildMetadataCollector`**: `steam.inf`, build number, Steam/CS2 paths, all DLLs (name, relative path, preferred image base, image size, file size, PE timestamp, PDB info, SHA-256).
2. **`InterfaceCollector`**: Discovers ALL `CreateInterface`-exporting modules (57+ DLLs statically via `InterfaceReg::InterfaceReg` constructor xref analysis + `iced-x86` decoding of factory functions `lea`/`mov` to instance RVAs, plus live `memflow` walk when running).
3. **`VTableCollector`**: Resolves vtables for every interface (statically via constructor vftable writes / RTTI COL matching + live dereference), extracts all virtual method slots, RVA, target module, symbolic/pattern/export/string/IDA-verified names, prototypes, return type, argument types, calling convention, confidence, and source.
4. **`RTTICollector`**: Full MSVC x64 RTTI scanner across all Source 2 DLLs — scans `.rdata`/`.data` for valid `RTTICompleteObjectLocator` (`signature == 1 && self_rva == col_rva`), decodes `TypeDescriptor` (including full template demangling!), `ClassHierarchyDescriptor`, `BaseClassArray`, `BaseClassDescriptor` (`mdisp`, `pdisp`, `vdisp`), binds primary & secondary vtables, counts virtual methods, and tags subsystems (Panorama, SceneSystem, RenderSystemDX11, InputSystem, EntitySystem, ResourceSystem, MaterialSystem, AnimationSystem, NetworkSystem, SoundSystem, etc.).
5. **`ClassLayoutCollector`**: Builds structured C++ layouts for non-schema classes (focusing on Panorama `CUIEngine`/`CUIPanel`, SceneSystem `CSceneWorld`/`CSceneObject`/`CSceneAnimatableObject`, RenderSystem `CTextureDx11`, Input/Entity/Resource/Material/Animation systems, plus all RTTI classes with recovered sizes/fields) combining static `operator new` / constructor size analysis (`iced-x86`), IDA Hex-Rays research overrides, and verified engine structs. Emits JSON + `.hpp` with explicit padding, per-field confidence/source, and `static_assert(sizeof/offsetof)` ONLY for `confirmed` facts.
6. **`SchemaCollector`**: Audits & expands Source 2 Schema collection:
   - Live mode: adds `static_fields` (`SchemaStaticFieldData`), full `SchemaType` details (category, atomic category, array/template structure), full metadata (`MNetworkEnable`, `MNetworkVarNames`, `MNetworkChangeCallback`, `MNetworkUserGroup`, `MNetworkPriority`, `MNetworkEncoder`, etc.).
   - Static mode: extracts static `SchemaClassInfoData_t` + `SchemaEnumInfoData_t` tables directly from `.data`/`.rdata` of all 52 `InstallSchemaBindings`-exporting DLLs (names, sizes, alignments, fields & offsets, enums & values, base counts, metadata) + integrates baseline/live schema enrichments where available, clearly tagging `source` & `confidence`.
7. **`GlobalObjectsCollector`**: Structured inventory of engine globals (`Entity System`, `Entity List`, `Local Player Controller`, `Local Player Pawn`, `Global Vars`, `View Matrix`, `CCSGOInput`, `Game Rules`, `Schema System`, `Prediction`, `ViewRender`, `GlowManager`, `PlantedC4`, `WeaponC4`, `Sensitivity`, `BuildNumber`, `NetworkGameClient`, `WindowWidth/Height`, `InputSystem`, `GameTypes`, `SoundSystem`, `CVar`, `PanoramaUIEngine`, etc.) with `name`, `inferred_type`, `module`, `rva`, `discovery_method`, `pattern`, `resolve_method`, `confidence`, `source`, `build_number`.
8. **`FunctionCollector`**: Comprehensive catalog of engine functions & extension/hook points (`CreateMove`, `FrameStageNotify`, `OverrideView`, `GetMatricesForView`, `Present`, `ResizeBuffers`, ray tracing, bones, hitboxes, models, game events, plus all 597 database entries), cross-linked with vtable indices, prototypes, calling conventions, confidence, source, and build number. Fixes `GameOverlayRenderer64.dll` static lookup & tightens ambiguous `CreateEntityByName_Client`.
9. **`ConVarCollector`**: Extracts ConVars and ConCommands statically across CS2 DLLs (via `CConVar`/`ConCommand` constructor registration analysis + `ConVarRef` string-ref recovery) and dynamically via `IEngineCvar` in live mode (name, type, default value, flags, min/max, description, RVA, module, confidence, source).
10. **`NetworkCollector`**: Scans ALL 18+ protobuf-bearing CS2 DLLs statically (or live) for `DescriptorTable` + complete `FileDescriptorProto` (filename, package, syntax, dependencies/imports, top-level & nested messages, enums, oneofs, fields, default values, wire types, in-memory offsets, object sizes, has-bits), extracts Net/SVC/CLC/UserMessage enums & VPK `*.gameevents`, and generates valid `.proto` files + JSON + C++ `.hpp`.
11. **`ResourceCollector`**: Native VPK v2 parser over `csgo/pak01_dir.vpk` and `core/pak01_dir.vpk` extracting `scripts/items/items_game.txt` (weapons, items, definition indices, prefabs, paint kits, sticker kits, music kits, rarities, item sets, attributes), `resource/*.gameevents`, and VPK directory metadata.

### 2.3 Export Layer (`src/export/`)
Preserves 100% backward compatibility with the existing `sdk/` C++23 layout, AND exports structured research artifacts into modular subdirectories under `<output>/research/` (or `<research-out>`):
```text
<output>/
├── sdk.h / sdk.cpp / core/ / classes/ / ...   # Existing backward-compatible C++23 SDK
├── manifest.json                               # Enhanced with build metadata & collector summary
└── research/
    ├── metadata/build_metadata.json
    ├── interfaces/{interfaces.json, interfaces.hpp}
    ├── vtables/{vtables.json, vtables.hpp}
    ├── rtti/{rtti_summary.json, <module>.json, hierarchy.hpp}
    ├── classes/{non_schema_classes.json, <subsystem>.hpp}
    ├── schemas/{schemas_summary.json, <module>.json, <module>.hpp}
    ├── globals/{globals.json, globals.hpp}
    ├── functions/{functions.json, functions.hpp}
    ├── convars/{convars.json, convars.hpp}
    ├── network/{protobufs.json, net_messages.json, gameevents.json, protobufs.hpp, proto/*.proto}
    └── resources/{items_game.json, paint_kits.json, weapons.json, vpk_inventory.json, items_game.hpp}
```

### 2.4 Reproducible Headless IDA Pro Research Pipeline (`tools/ida/`)
- `tools/ida/run_ida_analysis.py` — orchestrator that finds `idat.exe`/`idat64.exe`, analyzes priority CS2 DLLs into a local cache directory (never polluting Steam), and produces structured JSON reports + verified versioned overrides.
- `tools/ida/analyze_module.py` — IDAPython + Hex-Rays script recovering:
  - Interface vtable method prototypes, calling conventions, return/arg types, string-ref hints, and cross-call names
  - Non-schema class constructor sizes (`operator new` / stack allocs) and field accesses (`this + offset`) for key classes (`CUIEngine`, `CUIPanel`, `CSceneWorld`, `CSceneObject`, `CSceneAnimatableObject`, `CTextureDx11`, `CInputSystem`, `CGameEntitySystem`, `CResourceSystem`, `CMaterialSystem2`, `CAnimationSystem`, `CSchemaSystem`, etc.)
  - Verification of ambiguous patterns (`CreateEntityByName_Client`) and key hook points (`CreateMove`, `FrameStageNotify`, `OverrideView`, `GetMatricesForView`, `Present`, `ResizeBuffers`, tracing, bones, hitboxes).

---

## 3. Implementation Stages & Verification Plan

| Stage | Scope | Verification & Commit |
|---|---|---|
| **Stage 1** | Core foundation: `src/provenance.rs`, `src/binary/{pe_image,game_dir,vpk,keyvalues}.rs`, `src/collectors/mod.rs` (trait, context, runner, fault isolation), `BuildMetadataCollector`, CLI flags (`--mode`, `--game-dir`, `--collectors`, `--skip-collector`, `--research-out`), `tools/verify/dbscan.py` regex fix | `cargo test`, run static metadata dump on CS2 `2000952`, validate JSON, commit |
| **Stage 2 (P0)** | `InterfaceCollector` (all 57+ `CreateInterface` DLLs statically + live), `VTableCollector` (full slots, RTTI, calling conventions, prototypes, confidence/source), `RTTICollector` (full MSVC x64 COL/CHD/BCD hierarchy + template demangler + subsystem classifier), `ClassLayoutCollector` (non-schema classes + padding + confirmed-only `static_assert`), JSON + HPP exporters | `cargo test`, run dump on CS2 `2000952`, check RTTI/vtable consistency & uniqueness, commit |
| **Stage 3 (P1)** | `SchemaCollector` (audit live `static_fields` + full `SchemaType`/metadata + static PE schema table extractor across 52 DLLs), `GlobalObjectsCollector` (all engine globals with full metadata + build binding), `FunctionCollector` (all 597+ functions & hook points + `GameOverlayRenderer64.dll` + tighten `CreateEntityByName_Client`), JSON + HPP exporters | `cargo test`, run dump on CS2 `2000952`, verify RVA bounds & zero ambiguous patterns, commit |
| **Stage 4 (P2)** | `ConVarCollector` (static + live ConVars/ConCommands), `NetworkCollector` (all 18+ protobuf DLLs -> full `.proto` generator + JSON + HPP + net/svc/clc/usermsg + VPK gameevents), `ResourceCollector` (VPK v2 + `items_game.txt` weapons, definition indices, paint kits, sticker kits, music kits, VPK inventory) | `cargo test`, run dump on CS2 `2000952`, validate `.proto` syntax & JSON/HPP outputs, commit |
| **Stage 5 (IDA)** | Reproducible headless IDA Pro 9.3 + Hex-Rays scripts (`tools/ida/`), run on key CS2 DLLs (`rendersystemdx11.dll`, `scenesystem.dll`, `panorama.dll`, `inputsystem.dll`, `materialsystem2.dll`, `resourcesystem.dll`, `animationsystem.dll`, `engine2.dll`, `client.dll`), generate versioned `overrides/2000952.toml`, re-run dumper to confirm enriched coverage | Verify IDA-confirmed prototypes/sizes/fields appear cleanly with `source: "decompile"` / `"override"` and `confidence: "confirmed"`, commit |
| **Stage 6 (QA & Docs)** | Comprehensive automated test suite (PE parser, RTTI/COL/CHD/BCD parser, template demangler, VPK v2, KeyValues, protobuf wire & `.proto` emitter, collectors, JSON/HPP validity, normalization determinism), full end-to-end dump & comparison vs baseline & public dumpers, update `README.md` & `docs/` | `cargo test`, `cargo clippy --all-targets`, full static dump verification, final commit & report |
