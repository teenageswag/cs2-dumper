# Schemas

Source 2 exposes runtime reflection for its classes and enums through `schemasystem.dll`.
`cs2-sdk` walks every `SchemaSystemTypeScope` **and** `global_scope` (`!GlobalTypes`),
emitting clean C++23 schema definitions under `sdk/classes/modules/` (compact per-module
`<module>.h` + `<module>_enums.h` by default, or one file per class with `--per-class-headers`).

## Per-module namespaces + short aliases

Each DLL lives in its own `namespace sdk::<module>` (`sdk::client`, `sdk::server`,
`sdk::global_types`, `sdk::engine2`, …), so same-named classes in `client.dll` and
`server.dll` (which often have different sizes and field offsets) never collide:

```cpp
// sdk/classes/modules/client.h
namespace sdk::client {

class C_CSPlayerPawn : public C_CSPlayerPawnBase {
public:
    static constexpr std::uint32_t k_size = 0x3750;

    SCHEMA_IN("client.dll", "C_CSPlayerPawn", "m_ArmorValue", get_armor_value, std::int32_t)
    SCHEMA_IN("client.dll", "C_CSPlayerPawn", "m_bIsScoped", is_scoped, bool)
    SCHEMA_IN("client.dll", "C_CSPlayerPawn", "m_szLastPlaceName", get_last_place_name, std::array<char, 18>)
    // ...plus built-in ergonomic helpers and methods from methods.toml
};

} // namespace sdk::client
```

For ergonomics, `classes/entities.h` and `classes/players.h` expose short aliases for common
`client.dll` classes directly in `namespace sdk`:
- `CEntityInstance`, `CBaseEntity`, `CBaseModelEntity`, `CBasePlayerPawn`
- `CCSPlayerController`, `CCSPlayerPawn`, `CCSPlayerControllerInGameMoneyServices`
- `CCSWeapon`, `CCSWeaponGun`, `CCSWeaponBaseVData`, `CC4`
- `CPlayerWeaponServices`, `CPlayerItemServices`, `CPlayerMovementServices`
- `CGameSceneNode`, `CSkeletonInstance`, `CModelState`, `CCollisionProperty`

## `SCHEMA` and `SCHEMA_IN` macros

Defined in `sdk/schema/schema.h`:
- `SCHEMA_IN(module, class, field, name, ...)` resolves the offset once at runtime via `sdk::SchemaManager::require_offset(module, class, field)` and emits **both mutable (`T& name()`) and `const` (`const T& name() const`)** overloads.
- `SCHEMA(class, field, name, ...)` is a shorthand for `"client.dll"`.
- Uses `__VA_ARGS__` for the type, so multi-argument templates and `std::array<T, N>` need no helper `using` aliases.
- If a field is missing at runtime, `SchemaManager::require_offset` logs the error via `core/log.h` and throws `std::out_of_range` (never dereferencing `this + 0`). When compiled with `-DSDK_NO_EXCEPTIONS`, it returns a safe `static thread_local` zero-initialized dummy instead.

## Type translation rules

- **Primitives**: `int32` → `std::int32_t`, `uint8` → `std::uint8_t`, `float32` → `float`, `float64` → `double`, `bool`, `char`, etc.
- **Fixed & multi-dimensional arrays**: `T[N]` → `std::array<T, N>`, `T[A][B]` → `std::array<std::array<T, B>, A>`.
- **Nested templates**: parsed into an AST (`TypeExpr`) with full nesting (`CNetworkUtlVectorBase<CHandle<C_BaseEntity>>`, `CUtlHashtable<K, V>`).
- **Unresolved value types & `bitfield:N`**: never receive a typed `SCHEMA_IN` accessor. Instead they emit `void* <name>_ptr()` (and `const void* <name>_ptr() const`) with a `// unresolved: <type>` comment.
- **Unresolved pointer types** (`OpaqueType*`): emit `std::uintptr_t` with `/* unresolved: OpaqueType* */`.

## Built-in ergonomic helpers

Key client classes automatically receive pattern-backed / schema-backed helper methods declared in `classes/modules/client.h` and implemented in `classes/entities.cpp` / `classes/players.cpp` (or inline in `--header-only` mode):
- `CEntityInstance` / `C_BaseEntity`: `as<T>()`, `get_schema_class_binding()`, `is_entity_player_controller()`, `is_entity_player()`, `is_entity_alive()`, `get_eye_position()`, `get_shoot_position(tick_fraction)`
- `C_CSWeaponBase`: `get_weapon_data()` (pattern-resolved `WeaponVDataOffset`), `can_fire()`
- `CCSPlayer_ItemServices`: `has_player_armor(hit_group, pawn)`
- `CPlayer_MovementServices`: `get_duck_amount()`
- `CCSPlayerController`: `get_local_player()`, `set_tick_base(tick_base)`
- `C_CSPlayerPawn`: `get_local_player()`, `get_interpolation_timing(a, b)`, `get_hitbox_set(index)`, `hitbox_to_world_transform(...)`, `get_cs_item_services()`, `get_cs_movement_services()`, `get_cs_weapon_services()`

## Accessor naming, `overrides.toml`, and `names.lock.toml`

1. Strip leading `m_`.
2. Strip Hungarian prefixes (`isz`, `vec`, `ang`, `fl`, `sz`, `nt`, `un`, `ui`, `ul`, `ub`, `us`, `arr`, `pch`, `psz`, `ch`, `rt`, `ms`, `v`, `q`, `f`, `i`, `n`, `b`, `h`, `p`, `u`, `e`, `s`) only when followed by an ASCII uppercase letter or `_` (preserving words like `m_steamID` → `get_steam_id`).
3. Normalize plural acronyms (`m_iMVPs` → `get_mvps`) and convert to `snake_case`; names starting with `is_`, `has_`, `can_`, or `should_` stay unprefixed (`is_scoped`, `has_helmet`), others get `get_`.
4. Built-in helper names are reserved before field resolution; collisions within a class fall back to `get_<raw_field>`.
5. **`overrides.toml`** (`"Class::m_field" = "custom_name"`) has highest priority.
6. **`names.lock.toml`** records assigned names so existing accessors never get renamed if a future CS2 update adds a colliding field.

## Inheritance & validation

- Base classes are resolved strictly from the same module, an explicit `parent_module`, or `global_types` (`!GlobalTypes`) — never via cross-module heuristics.
- Inherited fields are removed from derived classes **only** when both `raw_name` and `offset` match the ancestor; differing offsets are kept and reported in `manifest.json` (`build_report.shadowed_fields_diff_offset`).
- Every field is checked for `offset < k_size` (`build_report.out_of_bounds_fields`).
- Run `cs2-sdk.exe --diagnose-schemas` (or `GET /diagnose-schemas` on `live.exe`) to inspect raw `type_scopes`, `!GlobalTypes`, and base-class metadata on a live process.
