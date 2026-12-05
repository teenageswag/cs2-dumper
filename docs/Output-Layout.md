# Output Layout

`cs2-sdk` generates a clean, modular **C++23** SDK tree directly from the in-memory `SdkModel`.

## Default mode (`.h` + `.cpp`, compact per-module headers)

```text
sdk/
├── sdk.h / sdk.cpp                 # Single-include umbrella header + SDK::setup() / update_local_state()
├── README.md                       # Self-contained C++23 usage guide
├── manifest.json                   # Run metadata, mode flags, sdk_counts, build_report
├── cs2-sdk.log                     # Warning+ run log
├── core/
│   ├── log.h                       # Bundled vendor/logger wrapper (or #define SDK_EXTERNAL_LOGGER)
│   ├── macros.h                    # SDK_PAD / PAD, calling conventions
│   ├── fnv1a.h                     # Compile-time / runtime FNV-1a (32 & 64-bit)
│   ├── math.h                      # Vector2/3/4, QAngle, Matrix3x4, ViewMatrix, Color, Transform, Math::*
│   ├── types.h                     # Primitives, CHandle<T>, CUtlString, CStrongHandle, Hitbox/Hitgroup enums
│   └── memory.{h,cpp}              # PE-section-aware pattern scanner, rel32/rip, call_vmt, get_interface
├── vendor/logger/                  # Bundled C++23 logger headers
├── patterns/
│   └── patterns.h                  # sdk::Patterns::<PascalModule>::<SCREAMING_SNAKE_CASE>
├── schema/
│   └── schema.{h,cpp}              # SchemaManager + SCHEMA / SCHEMA_IN (mutable + const)
├── interfaces/
│   ├── interfaces.{h,cpp}          # sdk::Interfaces registry & setup()
│   ├── engine_client.{h,cpp}       # CEngineClient (pattern-backed)
│   ├── input_system.{h,cpp}        # CInputSystem (dynamic vtable slot)
│   ├── schema_system.{h,cpp}       # ISchemaSystem (pattern-backed + vtable fallback)
│   └── all_interfaces.h            # Optional full catalogue of RTTI vtable structs
├── convars/
│   └── convars.{h,cpp}             # CConVar + IEngineCvar (pattern-backed + linked-list fallback)
├── structs/
│   ├── utl_vector.h                # CUtlVector<T>, CNetworkUtlVectorBase<T>
│   ├── repeated_ptr_field.h        # Protobuf RepeatedPtrField<T>
│   ├── c_user_cmd.{h,cpp}          # CUserCmd, CCSGOUserCmd, CBaseUserCmdPB, CSubtickMoveStep, …
│   ├── c_csgo_input.{h,cpp}        # CCSGOInput (view angles, dynamic third-person offset)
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
│   └── trace_manager.{h,cpp}       # TraceManager (trace_line, is_visible, simulate_fire_bullet)
└── .state/                         # Internal state (never needed by C++ consumers)
    ├── patterns.json               # Prologue snapshots for signature self-healing (--previous)
    ├── status.json                 # Self-check results
    └── schema_diagnostics.json     # Written by --diagnose-schemas
```

## Optional emit modes

- **`--header-only`**: omits every `.cpp` file (including `vendor/logger/*.cpp`) and emits `inline` implementations directly inside headers / `*_impl.h` companions. Include `sdk.h` across any number of translation units with zero ODR violations.
- **`--per-class-headers`**: splits `classes/modules/<module>.h` into individual `classes/modules/<module>/<ClassName>.h` headers while keeping `classes/modules/<module>.h` as the module umbrella header.

## Namespaces

| Location | Namespace |
|---|---|
| `sdk.h`, `core/*`, `schema/*`, `interfaces/{interfaces,engine_client,input_system,schema_system}.h`, `convars/*`, `structs/*`, `functions/*` | `sdk::` |
| `patterns/patterns.h` | `sdk::Patterns::<PascalModule>::` |
| `interfaces/all_interfaces.h` | `sdk::interfaces::<module>::<Class>` |
| `classes/modules/<module>.h`, `classes/modules/<module>_enums.h` | `sdk::<module>::` (`sdk::client`, `sdk::server`, `sdk::global_types`, …) |
| `classes/entities.h`, `classes/players.h` | Short aliases in `sdk::` (`CCSPlayerPawn`, `CBaseEntity`, `CCSWeapon`, `CCSPlayerController`, …) |

## Guarantees

- **Deterministic**: all modules, classes (topological with alphabetical tie-breaking), fields, enums, and methods are deterministically sorted, and generated C++ files carry no wall-clock timestamps.
- **Clean compilation**: verified against `clang++ -std=c++23 -Wall -Wextra -Werror` in both split `.h + .cpp` and `--header-only` modes across all 33 real CS2 schema module headers.
- **No silent drops**: empty classes are preserved; enums with non-standard alignment log a warning with fallback width; out-of-bounds fields (`offset >= k_size`), skipped methods, unresolved bases, and shadowed fields with differing offsets are recorded in `manifest.json` (`build_report`).
