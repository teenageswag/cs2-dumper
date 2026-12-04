# Schemas

Source 2 exposes runtime reflection for its classes and enums through `schemasystem.dll`.
`cs2-sdk` walks every `SchemaSystemTypeScope` **and** `global_scope` (`!GlobalTypes`),
producing one C++20 header per class under `sdk/<module>/<ClassName>.hpp` and one
`sdk/<module>/enums.hpp` per module.

On CS2 build 14201 this yields **5,108 classes** and **1,101 enums** across 19 modules
(`client`, `server`, `global_types`, `engine2`, `animationsystem`, `particles`, …).

## Class format & `SCHEMA_IN`

Each module lives in its own `namespace sdk::<module>`, so same-named classes in
`client.dll` and `server.dll` (which often have different sizes and field offsets) never collide:

```cpp
// sdk/client/C_CSPlayerPawn.hpp
namespace sdk::client {

class C_CSPlayerPawn : public C_CSPlayerPawnBase {
public:
    static constexpr std::uint32_t k_size = 0x3750;

    SCHEMA_IN("client.dll", "C_CSPlayerPawn", "m_ArmorValue", get_armor_value, std::int32_t)
    SCHEMA_IN("client.dll", "C_CSPlayerPawn", "m_bIsScoped", is_scoped, bool)
    SCHEMA_IN("client.dll", "C_CSPlayerPawn", "m_szLastPlaceName", get_last_place_name, std::array<char, 18>)
};

} // namespace sdk::client
```

`SCHEMA_IN(module, class, field, name, ...)` (defined in `sdk/runtime.hpp`) uses `__VA_ARGS__`
for the type (so multi-argument templates and `std::array<T, N>` require no helper `using`
aliases) and resolves the field offset once at runtime via `sdk::SchemaManager::require_offset(module, class, field)`.

## Type translation rules

- **Primitives**: `int32` → `std::int32_t`, `uint8` → `std::uint8_t`, `float32` → `float`, `float64` → `double`, `bool`, `char`, etc.
- **Fixed & multi-dimensional arrays**: `T[N]` → `std::array<T, N>`, `T[A][B]` → `std::array<std::array<T, B>, A>`. Element classes are only forward-declared; `#include` is emitted strictly for base classes and `enums.hpp`.
- **Nested templates**: parsed into an AST (`TypeExpr`) with full nesting (`CNetworkUtlVectorBase<CHandle<C_BaseEntity>>`, `CUtlHashtable<K, V>`).
- **Unresolved value types & `bitfield:N`**: never receive a typed `SCHEMA_IN` accessor. Instead they emit:
  ```cpp
  // unresolved: bitfield:4
  void* get_flags_ptr() {
      static const auto offset = ::sdk::SchemaManager::require_offset("client.dll", "Cls", "m_bFlags");
      return reinterpret_cast<void*>(reinterpret_cast<std::uintptr_t>(this) + offset);
  }
  ```
- **Unresolved pointer types** (`OpaqueType*`): emit `std::uintptr_t` with `/* unresolved: OpaqueType* */`.

## Accessor naming, `overrides.toml`, and `names.lock.toml`

1. Strip leading `m_`.
2. Strip a Hungarian prefix (`isz`, `vec`, `ang`, `fl`, `sz`, `nt`, `i`, `n`, `b`, `h`, `p`, `u`, `e`, `s`) only when followed by an ASCII uppercase letter or `_` (preserving words like `m_steamID` → `get_steam_id`).
3. Convert to `snake_case`; names starting with `is_` or `has_` stay unprefixed (`is_scoped`, `has_helmet`), others get `get_`.
4. Collisions within a class fall back to `get_<raw_field>`.
5. **`overrides.toml`** (`"Class::m_field" = "custom_name"`) has highest priority.
6. **`names.lock.toml`** records assigned names so existing accessors do not get renamed if a future CS2 update adds a colliding field.

## Inheritance & validation

- Base classes are resolved strictly from the same module, an explicit `parent_module`, or `global_types` (`!GlobalTypes`) — never via cross-module heuristics.
- Inherited fields are removed from derived classes **only** when both `raw_name` and `offset` match the ancestor; differing offsets are kept and reported in `manifest.json` (`build_report.shadowed_fields_diff_offset`).
- Every field is checked for `offset < k_size` (`build_report.out_of_bounds_fields`).
- Run `cs2-sdk.exe --diagnose-schemas` (or `GET /diagnose-schemas` on `live.exe`) to inspect raw `type_scopes`, `!GlobalTypes`, and base-class metadata on a live process.
