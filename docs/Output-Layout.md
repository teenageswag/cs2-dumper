# Output Layout

`cs2-sdk` generates a clean, modular **C++23** SDK tree directly from the in-memory `SdkModel`.
On every dump, previously generated files inside `<output>` are cleaned automatically before
writing new output, while preserving `<output>/.state/` and `<output>/cs2-sdk.log`.

---

## 1. Comparing Emit Modes

| Feature | Default (`Split`) | `--header-only` | `--per-class-headers` |
|---|---|---|---|
| Implementation files | 16 `.cpp` files | **0 `.cpp` files** (all `inline`) | 16 `.cpp` (or 0 with `--header-only`) |
| Schema class headers | 1 `<mod>.h` + 1 `<mod>_enums.h` per DLL (~33 files) | Same (~33 files) | 1 `.h` per schema class (~5,000+ files) + `<mod>.h` umbrella |
| Build system setup | Add `sdk/*.cpp` (excluding `vendor/logger/`) | Include path only (`#include <sdk.h>`) | Same as Split / Header-only |
| Best for | Fast incremental C++23 builds | Zero-setup projects / prototypes | Projects including single classes individually |

> `--header-only` and `--per-class-headers` can be combined freely (in TUI `[2] Settings` or via CLI flags).

---

## 2. Default Tree (`sdk/`)

```text
sdk/
├── sdk.h / sdk.cpp                 # Single-include umbrella header + SDK::setup() / update_local_state()
├── README.md                       # Embedded Russian C++23 developer guide (from src/sdk/README.md)
├── manifest.json                   # Build number, emit flags, module list, sdk_counts, build_report
├── cs2-sdk.log                     # Warning+ dump log
├── core/
│   ├── log.h                       # Bundled vendor/logger wrapper (or #define SDK_EXTERNAL_LOGGER)
│   ├── macros.h                    # SDK_PAD / PAD, calling conventions
│   ├── fnv1a.h                     # Compile-time / runtime FNV-1a (32 & 64-bit)
│   ├── math.h                      # Vector2/3/4, QAngle, Matrix3x4, ViewMatrix, Color, Transform, Math::*
│   ├── types.h                     # Primitives, CHandle<T>, CUtlString, CStrongHandle, Hitbox/HitGroup enums
│   └── memory.{h,cpp}              # PE-section-aware pattern scanner, rel32/rip, call_vmt, get_interface
├── vendor/logger/                  # Bundled C++23 logger headers (console, file, rotating, JSON sinks)
├── patterns/
│   └── patterns.h                  # sdk::Patterns::<PascalModule>::<SCREAMING_SNAKE_CASE>
├── schema/
│   └── schema.{h,cpp}              # SchemaManager + SCHEMA / SCHEMA_IN (mutable + const)
├── interfaces/
│   ├── interfaces.{h,cpp}          # sdk::Interfaces registry & idempotent setup()
│   ├── engine_client.{h,cpp}       # CEngineClient (pattern-backed)
│   ├── input_system.{h,cpp}        # CInputSystem (dynamic vtable slot)
│   ├── schema_system.{h,cpp}       # ISchemaSystem (pattern-backed + vtable fallback)
│   └── all_interfaces.h            # Optional full catalogue of RTTI vtable structs
├── convars/
│   └── convars.{h,cpp}             # CConVar, CVarValue, FCVAR_*, IEngineCvar (patterns + linked-list fallback)
├── structs/
│   ├── utl_vector.h                # CUtlVector<T>, CNetworkUtlVectorBase<T>
│   ├── repeated_ptr_field.h        # Protobuf RepeatedPtrField<T>
│   ├── c_user_cmd.{h,cpp}          # CUserCmd, CCSGOUserCmd, CBaseUserCmdPB, CSubtickMoveStep, CUserCmdArray
│   ├── c_csgo_input.{h,cpp}        # CCSGOInput (view angles + dynamic third-person offset)
│   ├── c_view_setup.h              # CViewSetup
│   └── c_swap_chain_dx11.h         # CSwapChainDx11
├── classes/
│   ├── entities.{h,cpp}            # Entity facade + short aliases + built-in helpers
│   ├── players.{h,cpp}             # Player facade + short aliases + built-in helpers
│   └── modules/
│       ├── <module>_enums.h        # Enum definitions in namespace sdk::<module>
│       └── <module>.h              # Topologically ordered schema classes in namespace sdk::<module>
├── functions/
│   ├── functions.{h,cpp}           # Functions::setup() and shared engine function wrappers
│   ├── entity_system.{h,cpp}       # EntitySystem (local player/pawn, index & handle resolvers)
│   ├── hitbox_system.{h,cpp}       # HitboxSystem (bone/hitbox transforms & world positions)
│   ├── trace_manager.{h,cpp}       # TraceManager (trace_line, is_visible, simulate_fire_bullet)
│   └── view_math.{h,cpp}           # Math::world_to_screen, calc_entity_box, calc_player_box, get_view_matrix
└── .state/                         # Internal state (never needed by C++ consumers)
    ├── patterns.json               # Prologue snapshots for signature self-healing (--previous)
    ├── status.json                 # Self-check results (viewed in TUI [4] Report)
    └── schema_diagnostics.json     # Written by Diagnostics tab / --diagnose-schemas
```

---

## 3. Exact `.cpp` Translation Units in Split Mode

When compiling in default Split mode, the SDK produces **17 `.cpp` files**:

1. `sdk.cpp`
2. `core/memory.cpp`
3. `schema/schema.cpp`
4. `interfaces/interfaces.cpp`
5. `interfaces/engine_client.cpp`
6. `interfaces/input_system.cpp`
7. `interfaces/schema_system.cpp`
8. `convars/convars.cpp`
9. `structs/c_csgo_input.cpp`
10. `structs/c_user_cmd.cpp`
11. `classes/entities.cpp`
12. `classes/players.cpp`
13. `functions/functions.cpp`
14. `functions/entity_system.cpp`
15. `functions/hitbox_system.cpp`
16. `functions/trace_manager.cpp`
17. `functions/view_math.cpp`

> `vendor/logger/*.cpp` are empty compatibility stubs and should be excluded from your build. In `--header-only` mode, none of these `.cpp` files (nor the logger stubs) are emitted.

---

## 4. Namespaces

| Location | Namespace |
|---|---|
| `sdk.h`, `core/*`, `schema/*`, `interfaces/{interfaces,engine_client,input_system,schema_system}.h`, `convars/*`, `structs/*`, `functions/*` | `sdk::` |
| `patterns/patterns.h` | `sdk::Patterns::<PascalModule>::` |
| `interfaces/all_interfaces.h` | `sdk::interfaces::<module>::<Class>` |
| `classes/modules/<module>.h`, `classes/modules/<module>_enums.h` | `sdk::<module>::` (`sdk::client`, `sdk::server`, `sdk::global_types`, …) |
| `classes/entities.h`, `classes/players.h` | Short aliases in `sdk::` (`CCSPlayerPawn`, `CBaseEntity`, `CCSWeapon`, `CCSPlayerController`, …) |
| `vendor/logger/*` | `logger::` |

---

## 5. `manifest.json` & Guarantees

Every dump writes `<output>/manifest.json` with:
- `generated_at`, `process`, `build_number`, `modules`
- `header_only`, `per_class_headers`
- `offsets_ok`, `signatures_ok`, `sdk_ok`, `checks_ok`
- `signature_counts` (`found`, `total`)
- `sdk_counts` (`files`, `modules`, `classes`, `enums`, `methods`, `interfaces`)
- `build_report` (`skipped_methods`, `unresolved_bases`, `shadowed_fields_diff_offset`, `out_of_bounds_fields`)

Guarantees:
- **Deterministic**: all modules, classes (topological with alphabetical tie-breaking), fields, enums, and methods are deterministically sorted, and generated C++ files contain zero wall-clock timestamps.
- **Clean compilation**: verified against `clang++ -std=c++23 -Wall -Wextra -Werror` in both Split and `--header-only` modes (including 2-TU ODR linking) across all 33 real CS2 schema module headers.
- **No silent drops**: empty classes are preserved; enums with non-standard alignment log a warning with fallback width; every anomaly is surfaced in `build_report`.
