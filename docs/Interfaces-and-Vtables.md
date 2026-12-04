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

### Calling an interface (recommended: runtime `CreateInterface`)

`sdk::get_interface<T>(module, name)` (in `sdk/runtime.hpp`) resolves the singleton via
`CreateInterface` at runtime, so it survives CS2 updates without regenerating offsets:

```cpp
#include <sdk.hpp>

void toggle_cursor(bool show_cursor) {
    static auto* input = sdk::get_interface<sdk::interfaces::inputsystem::CInputSystem>(
        "inputsystem.dll", "InputSystemVersion001"
    );
    if (input) {
        input->SetRelativeMouseMode(!show_cursor);
    }
}
```

### Calling via `offsets.hpp` RVA (including vtable-only singletons)

For interfaces not exposed via `CreateInterface` (like `CEnginePVSManager`), use the RVA
in `sdk/offsets.hpp`:

```cpp
if (auto engine_base = sdk::module_base("engine2.dll")) {
    auto* pvs = reinterpret_cast<sdk::interfaces::engine2::CEnginePVSManager*>(
        engine_base + offsets::engine2::pPVSManager
    );
    pvs->SetPvsEnabled(false);
}
```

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
