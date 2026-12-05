# Schemas & Customization

Source 2 exposes runtime reflection for its classes and enums through `schemasystem.dll`.
`cs2-sdk` walks every `SchemaSystemTypeScope` **and** `global_scope` (`!GlobalTypes`),
emitting clean C++23 schema definitions under `sdk/classes/modules/` (compact per-module
`<module>.h` + `<module>_enums.h` by default, or one file per class with `--per-class-headers`).

---

## 1. Per-Module Namespaces + Short Aliases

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

For ergonomics, `classes/entities.h` and `classes/players.h` expose short aliases for the most
commonly used `client.dll` classes directly in `namespace sdk`:

| Short Alias (`sdk::`) | Underlying Type (`sdk::client::`) |
|---|---|
| `CEntityInstance` | `CEntityInstance` |
| `CBaseEntity` | `C_BaseEntity` |
| `CBaseModelEntity` | `C_BaseModelEntity` |
| `CBasePlayerPawn` | `C_BasePlayerPawn` |
| `CCSPlayerController` | `CCSPlayerController` |
| `CCSPlayerPawn` | `C_CSPlayerPawn` |
| `CCSPlayerControllerInGameMoneyServices` | `CCSPlayerController_InGameMoneyServices` |
| `CCSWeapon` | `C_CSWeaponBase` |
| `CCSWeaponGun` | `C_CSWeaponBaseGun` |
| `CCSWeaponBaseVData` | `CCSWeaponBaseVData` |
| `CC4` | `C_C4` |
| `CPlayerWeaponServices` | `CPlayer_WeaponServices` |
| `CPlayerItemServices` | `CCSPlayer_ItemServices` |
| `CPlayerMovementServices` | `CPlayer_MovementServices` |
| `CGameSceneNode` | `CGameSceneNode` |
| `CSkeletonInstance` | `CSkeletonInstance` |
| `CModelState` | `CModelState` |
| `CCollisionProperty` | `CCollisionProperty` |

---

## 2. `SCHEMA`, `SCHEMA_IN`, and Missing-Field Safety

Defined in `sdk/schema/schema.h`:
- `SCHEMA_IN(module, class, field, name, ...)` resolves the offset once at runtime via `sdk::SchemaManager::require_offset(module, class, field)` and generates **both mutable (`T& name()`) and `const` (`const T& name() const`)** accessors.
- `SCHEMA(class, field, name, ...)` is a shorthand for `"client.dll"`.
- Uses `__VA_ARGS__` for the type, so multi-argument templates (`CUtlHashtable<K, V>`) and `std::array<T, N>` require no helper `using` aliases.

### What happens if a field is missing at runtime?
- **Default**: `SchemaManager::require_offset` logs the missing `(module, class, field)` through `core/log.h` and throws `std::out_of_range` — it **never** silently dereferences `this + 0`.
- **With `-DSDK_NO_EXCEPTIONS`**: logs the error and returns a reference to a zero-initialized `static thread_local` dummy object instead of throwing.

---

## 3. Built-In Ergonomic Helpers

Key `client.dll` classes automatically receive pattern-backed / schema-backed helper methods
declared in `classes/modules/client.h` and implemented in `classes/entities.cpp` /
`classes/players.cpp` (or inline in `--header-only` mode):

| Class | Built-In Helper Methods |
|---|---|
| `CEntityInstance` | `as<T>()` (mutable & `const`), `get_schema_class_binding()`, `is_entity_player_controller()`, `is_entity_player()` |
| `C_BaseEntity` | `as<T>()` (mutable & `const`), `get_schema_class_binding()`, `is_entity_player_controller()`, `is_entity_player()`, `is_entity_alive()`, `get_eye_position()`, `get_shoot_position(float tick_fraction = 0.0f)` |
| `C_CSWeaponBase` | `get_weapon_data()` (pattern-resolved `WeaponVDataOffset`), `can_fire()` |
| `CCSPlayer_ItemServices` | `has_player_armor(int hit_group, const C_CSPlayerPawn* pawn = nullptr)` |
| `CPlayer_MovementServices` | `get_duck_amount()` |
| `CCSPlayerController` | `static get_local_player()`, `set_tick_base(std::uint32_t tick_base)` |
| `C_CSPlayerPawn` | `static get_local_player()`, `get_interpolation_timing(int a, int b)`, `get_hitbox_set(int index = 0)`, `hitbox_to_world_transform(...)`, `get_cs_item_services()`, `get_cs_movement_services()`, `get_cs_weapon_services()` |

---

## 4. Type Translation Rules

| Source 2 Schema Type | Generated C++23 Type |
|---|---|
| `int8`..`int64`, `uint8`..`uint64`, `float32`, `float64`, `bool`, `char` | `std::int8_t`..`std::int64_t`, `std::uint8_t`..`std::uint64_t`, `float`, `double`, `bool`, `char` |
| `T[N]`, `T[A][B]` | `std::array<T, N>`, `std::array<std::array<T, B>, A>` |
| Nested templates (`CNetworkUtlVectorBase<CHandle<C_BaseEntity>>`, `CUtlHashtable<K, V>`) | Parsed via full recursive AST (`TypeExpr`) with qualified inner types |
| Unresolved value types & `bitfield:N` | `void* <name>_ptr()` + `const void* <name>_ptr() const` + `// unresolved: <type>` |
| Unresolved pointer types (`OpaqueType*`) | `std::uintptr_t` + `/* unresolved: OpaqueType* */` |

---

## 5. Accessor Naming, `overrides.toml`, `names.lock.toml`, and `methods.toml`

### Naming Pipeline
1. Strip leading `m_`.
2. Strip Hungarian prefixes (`isz`, `vec`, `ang`, `fl`, `sz`, `nt`, `un`, `ui`, `ul`, `ub`, `us`, `arr`, `pch`, `psz`, `ch`, `rt`, `ms`, `v`, `q`, `f`, `i`, `n`, `b`, `h`, `p`, `u`, `e`, `s`) **only** when followed by an ASCII uppercase letter or `_` (preserving `m_steamID` → `get_steam_id`).
3. Normalize plural acronyms (`m_iMVPs` → `get_mvps`) and convert to `snake_case`; names starting with `is_`, `has_`, `can_`, or `should_` stay unprefixed (`is_scoped`, `has_helmet`), others get `get_`.
4. Built-in helper names are reserved before field resolution; collisions within a class fall back to `get_<raw_field>`.

### `overrides.toml` — Manual Accessor Renaming

Highest priority over automatic naming:

```toml
"CGameSceneNode::m_bDormant" = "is_dormant"
"C_CSWeaponBase::m_bInReload" = "is_reloading"
"C_CSWeaponBase::m_bReloadVisuallyComplete" = "is_reloading_single"
"C_PlantedC4::m_bBombTicking" = "is_planted"
```

### `methods.toml` — Binding Explicit C++ Class Methods

Class methods are never guessed from Hex-Rays prototypes. Declare them explicitly with `ret`,
`args`, `signature`, and optional `is_static`, `is_const`, or `is_vfunc`:

```toml
[[method]]
signature = "C_BaseEntity_UpdateSubclass"
class = "C_BaseEntity"
module = "client"
method = "update_subclass"
ret = "void"
args = []

[[method]]
signature = "C_CSPlayerPawn_IsAlive"
class = "C_CSPlayerPawn"
module = "client"
method = "is_alive_vfunc"
ret = "bool"
args = []
is_const = true
is_vfunc = true
```

### `names.lock.toml` — Cross-Update Name Stability

Automatically updated on each dump so an existing accessor is never silently renamed if a future
CS2 patch adds a second field whose stripped name would otherwise collide.

---

## 6. Inheritance & Validation

- Base classes resolve strictly within the same module, via explicit `parent_module`, or in `global_types` (`!GlobalTypes`) — never via cross-module guesswork.
- Inherited fields are deduplicated **only** when both `raw_name` and `offset` match the ancestor; differing offsets are kept and reported in `manifest.json` (`build_report.shadowed_fields_diff_offset`).
- Every field is verified for `offset < k_size` (`build_report.out_of_bounds_fields`).
- Use the **`[3] Diagnostics`** tab in the TUI (or `cs2-sdk.exe --diagnose-schemas` / `GET /diagnose-schemas` on `live.exe`) to inspect raw `type_scopes`, `!GlobalTypes`, and cross-module bases live.
