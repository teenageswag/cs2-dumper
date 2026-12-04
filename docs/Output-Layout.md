# Output Layout

## Default mode: C++20 SDK (`--format sdk`, output `sdk/`)

Generated directly from the in-memory `SdkModel` without intermediate JSON:

```text
sdk/
├── sdk.hpp                   # single-include umbrella header (defines sdk::k_build)
├── runtime.hpp               # static header-only runtime (copied from src/sdk/runtime.hpp)
├── README.md                 # static usage guide with C++20 examples
├── manifest.json             # minimal run metadata, stage flags, sdk_counts, build_report
├── cs2-sdk.log               # warning+ run log
├── interfaces.hpp            # sdk::interfaces::<module>::<Class> pure-virtual vtable structs
├── offsets.hpp               # offsets::<module>::Name resolved globals
├── patterns.hpp              # pattern::<module>::Name IDA byte patterns
├── buttons.hpp               # button::<name> kbutton table
├── convars.hpp               # ConVar / ConCommand header
├── protobufs.hpp             # pb::<module>::<Message> packed layouts
├── engine/
│   └── <struct>.h            # drop-in headers: ccsgoinput.h, cusercmd.h, cswapchaindx11.h, …
├── impl/
│   └── entity_system.hpp     # CGameEntitySystem helpers & CHandle<T>::Get() resolvers
├── <module>/                 # client, server, global_types, engine2, animationsystem, …
│   ├── module.hpp            # #include "enums.hpp" + topologically ordered class headers
│   ├── enums.hpp             # enum class definitions in namespace sdk::<module>
│   └── <ClassName>.hpp       # one class per file in namespace sdk::<module>
└── .state/                   # internal state (always written, never required by C++ consumers)
    ├── patterns.json         # prologue snapshots for signature self-healing (--previous)
    ├── weapons.json          # weapon snapshot read by checks.rs
    ├── status.json           # self-check results
    └── schema_diagnostics.json # written by --diagnose-schemas
```

### Namespaces in `sdk/`

| Header | Namespace |
|---|---|
| `runtime.hpp` | `sdk::` (also exports Source 2 math/container types at global scope) |
| `<module>/<ClassName>.hpp`, `<module>/enums.hpp` | `sdk::<module>::` (`sdk::client`, `sdk::server`, `sdk::global_types`, …) |
| `interfaces.hpp` | `sdk::interfaces::<module>::<Class>` |
| `offsets.hpp` | `offsets::<module>::<Name>` |
| `patterns.hpp` | `pattern::<module>::<Name>` |
| `buttons.hpp` | `button::<name>` |
| `protobufs.hpp` | `pb::<module>::<Message>` |
| `engine/<struct>.h` | `<Struct>::` (`CCSGOInput::`, `CUserCmd::`, …) |
| `impl/entity_system.hpp` | `CGameEntitySystem` (global struct) |

### Guarantees

- **Deterministic**: all modules, classes (topological with alphabetical tie-breaking), fields, enums, and methods are deterministically sorted, and `.hpp` headers carry no wall-clock timestamps.
- **Self-compiling C++20**: every header has `#pragma once`, uses only `#include` for base classes and `enums.hpp`, and forward-declares all other class references.
- **No silent drops**: classes with 0 fields are always emitted; enums with non-standard alignment log a warning with fallback width; out-of-bounds fields (`offset >= k_size`), skipped methods, unresolved bases, and shadowed fields with differing offsets are recorded in `manifest.json` (`build_report`).

---

## Legacy mode (`--legacy-json` or `--format legacy`, output `include/`)

JSON catalogues are no longer emitted by default. Pass `--legacy-json` (alongside `--format sdk`) or `--format legacy` to generate the full v2.1.x `include/` contract required by `cs2-sdk.com`, `discord-bot`, and `tools/verify/heal.py`:

- `include/patterns/patterns.{json,hpp}`
- `include/offsets/offsets.{json,hpp}`, `offsets_all.json`
- `include/schemas/<module>_dll.hpp`, `schemas.json`
- `include/interfaces/{interfaces.hpp,vtables.json}`
- `include/protobufs/protobufs.{hpp,json}`
- `include/engine/{engine_structs.json,*.h}`
- `include/{convars,weapons,gameevents,entities,buttons,verified_features,cs2.hpp,macros.hpp,status.json,manifest.json}`
