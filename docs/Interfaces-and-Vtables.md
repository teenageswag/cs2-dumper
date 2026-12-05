# Interfaces and Vtables

Every Source 2 DLL exports `CreateInterface`, and every registered interface
(`Source2Client002`, `InputSystemVersion001`, `Source2EngineToClient001`,
`SchemaSystem_001`, `VEngineCvar007`, …) is a C++ object with a vtable. `cs2-sdk`
enumerates registrations, walks each primary vtable, recovers the implementing class name
from MSVC RTTI, and also discovers vtable-only singletons reached via `p*` patterns.

## Modular runtime interfaces (`sdk/interfaces/`)

Instead of one monolithic file, runtime interfaces are split cleanly under `sdk/interfaces/`:

- **`interfaces/interfaces.{h,cpp}`** — `sdk::Interfaces` registry with typed `static inline`
  pointers (`engine_client`, `input_system`, `convar`, `schema_system`, `csgo_input`,
  `pvs_manager`, `panorama_ui_engine`, `source2_client`, …) and idempotent `Interfaces::setup()`.
- **`interfaces/engine_client.{h,cpp}`** — `sdk::CEngineClient` (`is_in_game()`,
  `is_connected()`, `get_level_name()`, `get_level_name_short()`), backed by `engine2.dll`
  patterns (`sdk::Patterns::Engine2::*`).
- **`interfaces/input_system.{h,cpp}`** — `sdk::CInputSystem` (`set_relative_mouse_mode(bool)`),
  resolving the vtable slot dynamically from `Patterns::Inputsystem::RELATIVE_MOUSE_MODE`
  (no hardcoded vtable index).
- **`interfaces/schema_system.{h,cpp}`** — `sdk::ISchemaSystem` (`global_type_scope()`,
  `find_type_scope_for_module(name)`), resolved via `schemasystem.dll` patterns with
  vtable fallback, plus `static_assert`-checked `CSchemaClassBinding` / `CSchemaSystemTypeScope`.
- **`interfaces/all_interfaces.h`** — optional header containing pure-virtual vtable structs
  for every discovered RTTI interface under `namespace sdk::interfaces::<module>::<Class>`.

## Automatic resolution via `sdk::SDK::setup()` / `sdk::Interfaces::setup()`

```cpp
#include <sdk.h>

void frame(bool show_cursor) {
    using namespace sdk;

    if (Interfaces::input_system) {
        Interfaces::input_system->set_relative_mouse_mode(!show_cursor);
    }

    if (Interfaces::engine_client && Interfaces::engine_client->is_in_game()) {
        if (QAngle* angles = Interfaces::csgo_input->get_view_angles()) {
            (void)*angles;
        }
    }

    if (Interfaces::convar) {
        if (auto* sv_cheats = Interfaces::convar->get_convar("sv_cheats")) {
            (void)sv_cheats->value.bool_val;
        }
    }
}
```

For unlisted interfaces, `sdk::Memory::get_interface<T>(module, name)` is available in
`core/memory.h`.

## Dynamic vfunc resolution for schema class methods

Virtual methods declared in `methods.toml` (`is_vfunc = true`) do **not** store hardcoded
vtable slot numbers. At dump time, `cs2-sdk` matches the bound signature's RVA against
`VTableMap` (after `analysis::recover_names`) and emits
`::sdk::Memory::call_vmt<Ret>(this, idx, ...)` with the live slot index for that build.

> **Note:** Only the primary vtable (`*(void**)instance`) is walked. Classes reached solely
> via a secondary vtable (multiple inheritance) are not covered.
