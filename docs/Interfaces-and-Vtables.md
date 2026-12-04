# Interfaces and Vtables

Every Source 2 DLL exports `CreateInterface`, and every registered interface
(`Source2Client002`, `EngineTraceClient001`, `InputSystemVersion001`, `PanoramaUIEngine001`, …)
is a C++ object with a vtable. `cs2-sdk` enumerates registrations, walks each primary vtable,
recovers the implementing class name from MSVC RTTI, and also discovers vtable-only
singletons reached via `p*` patterns (such as `CEnginePVSManager`).

## `sdk/interfaces.hpp`

Generated under `namespace sdk::interfaces::<module>::<Class>` in exact vtable-slot order:

```cpp
namespace sdk::interfaces::inputsystem {

// interfaces: InputSystemVersion001
struct CInputSystem {
    virtual void method_0() = 0; // slot 0
    // ...
    virtual void SetRelativeMouseMode(bool enabled) = 0; // slot 76
    // ...
};

} // namespace sdk::interfaces::inputsystem
```

### Automatic resolution via `sdk::Interfaces` (recommended)

You do **not** need to call `sdk::get_interface(...)` or add module RVAs manually.
`sdk/interfaces.hpp` generates `sdk::Interfaces` with pre-typed `static inline` pointers for every
discovered interface (both `CreateInterface`-registered and pattern-backed singletons like
`CCSGOInput` and `CEnginePVSManager`). Call `sdk::setup()` once (or `sdk::Interfaces::setup()`),
then use the pointers directly:

```cpp
#include <sdk.hpp>

void frame(bool show_cursor) {
    sdk::Interfaces::input_system->SetRelativeMouseMode(!show_cursor);

    if (sdk::Interfaces::engine_client->is_in_game()) {
        sdk::QAngle angles = sdk::Interfaces::csgo_input->get_view_angles();
        (void)angles;
    }

    if (auto* sv_cheats = sdk::Interfaces::convar->get_convar("sv_cheats")) {
        (void)sv_cheats->value.bool_val;
    }

    if (sdk::Interfaces::pvs_manager) {
        sdk::Interfaces::pvs_manager->SetPvsEnabled(false);
    }
}
```

Calling `sdk::Interfaces::setup()` is idempotent — calling it again fills in pointers for any DLLs
loaded later (e.g. `server.dll`) without overwriting already-resolved pointers.

### Manual `sdk::get_interface<T>(module, name)`

For custom or unlisted interfaces, `sdk::get_interface<T>(module, name)` remains available in `sdk/runtime.hpp`.

## Dynamic vfunc resolution for schema class methods

Virtual methods declared in `methods.toml` (`is_vfunc = true`) do **not** store hardcoded
vtable slot numbers. Instead, at dump time `cs2-sdk` matches the bound signature's RVA
against `VTableMap` (after `analysis::recover_names`) and emits `::sdk::vfunc<Ret>(this, idx, ...)`
with the live slot index for that build.

## Legacy `interfaces/vtables.json`

When running with `--legacy-json` (or `--format legacy`), `include/interfaces/vtables.json`
and `include/interfaces/interfaces.hpp` (`ifc::<module>::<Class>`) are still emitted in the
v2.1.x format for `cs2-sdk.com` and tooling.

> **Note:** Only the primary vtable (`*(void**)instance`) is walked. Classes reached solely
> via a secondary vtable (multiple inheritance) are not covered.
