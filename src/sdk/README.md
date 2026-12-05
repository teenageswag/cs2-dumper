# CS2 C++23 SDK — Руководство по использованию

Этот каталог содержит готовый, самодостаточный **C++23 SDK** для Counter-Strike 2,
сгенерированный утилитой `cs2-sdk` напрямую из памяти игры.

- **Устойчив к обновлениям**: все смещения полей схемы (`SCHEMA` / `SCHEMA_IN`), `ConVar`,
  интерфейсы, `EntitySystem`, `HitboxSystem`, `TraceManager` и методы классов резолвятся
  в рантайме через `SchemaManager`, `CreateInterface` и `sdk::Patterns::*` — без жёстких RVA.
- **Два режима генерации**:
  - по умолчанию: модульные пары **`.h` + `.cpp`** (быстрая компиляция);
  - с флагом `--header-only`: полностью **header-only** (`.h` с inline-реализациями, без `.cpp`).
- **Встроенный C++23 логгер**: лежит в `vendor/logger/` и подключается через `core/log.h`
  (можно подменить внешним через `#define SDK_EXTERNAL_LOGGER`).

---

## 1. Структура `sdk/`

```text
sdk/
├── sdk.h / sdk.cpp                 # Единая точка входа: #include <sdk.h>, SDK::setup()
├── core/                           # Самодостаточное ядро: log.h, macros.h, fnv1a.h, math.h,
│                                   #   types.h, memory.{h,cpp} (PE-секционный сканнер)
├── vendor/logger/                  # Встроенный C++23 логгер
├── patterns/patterns.h             # IDA-паттерны: sdk::Patterns::<Module>::<CONST>
├── schema/schema.{h,cpp}           # SchemaManager + макросы SCHEMA / SCHEMA_IN (mutable + const)
├── interfaces/                     # CEngineClient, CInputSystem, ISchemaSystem, Interfaces::*
│   └── all_interfaces.h            # Опциональный каталог всех vtable-интерфейсов CS2
├── convars/convars.{h,cpp}         # CConVar + IEngineCvar (паттерновый + fallback по списку)
├── structs/                        # Реальные C++ структуры движка (с static_assert):
│                                   #   utl_vector.h, repeated_ptr_field.h, c_user_cmd.{h,cpp},
│                                   #   c_csgo_input.{h,cpp}, c_view_setup.h, c_swap_chain_dx11.h
├── classes/
│   ├── entities.{h,cpp}            # Фасад сущностей + короткие алиасы и встроенные хелперы
│   ├── players.{h,cpp}             # Фасад игроков + короткие алиасы и встроенные хелперы
│   └── modules/<mod>{,_enums}.h    # Все классы и enum'ы по модулям (sdk::<module>::*)
└── functions/                      # Functions, EntitySystem, HitboxSystem, TraceManager
```

---

## 2. Подключение к проекту (C++23)

### Вариант A — по умолчанию (`.h` + `.cpp`)

1. Добавь каталог `sdk/` в include paths (`/I sdk` или `-Isdk`) и включи стандарт **C++23** (`/std:c++23` в MSVC / `-std=c++23` в Clang).
2. Добавь `.cpp`-файлы из `sdk/` в сборку (например, через CMake):

```cmake
file(GLOB_RECURSE CS2_SDK_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/sdk/*.cpp"
)
# vendor/logger — header-only, его пустые .cpp-заглушки можно не добавлять
list(FILTER CS2_SDK_SOURCES EXCLUDE REGEX ".*/vendor/logger/.*")

target_sources(my_module PRIVATE ${CS2_SDK_SOURCES})
target_include_directories(my_module PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/sdk")
target_compile_features(my_module PRIVATE cxx_std_23)
```

### Вариант B — `--header-only`

Сгенерируй SDK командой `cs2-sdk.exe --header-only`, добавь `sdk/` в include paths (стандарт **C++23**) и просто подключи `#include <sdk.h>` — никаких `.cpp` добавлять не нужно.

### Опциональные макросы конфигурации

Задаются **до** `#include <sdk.h>` (или через `-D`):

- `SDK_EXTERNAL_LOGGER` — использовать свой `<logger/logger.h>` вместо встроенного `vendor/logger/logger.h`.
- `SDK_NO_EXCEPTIONS` — отключить `throw std::out_of_range` при ненайденном поле схемы (вернёт безопасный `static thread_local` dummy-объект с записью в лог).

---

## 3. Инициализация и базовое использование

```cpp
#include <sdk.h>

bool on_attach() {
    // 1. Один вызов: инициализирует Interfaces, SchemaManager, ConVar-кэш и Functions
    if (!sdk::SDK::setup()) {
        return false;
    }
    return true;
}

void on_frame(bool menu_open) {
    using namespace sdk;

    // Обновляет SDK::local_player_pawn, predicted_eye_position, cam_view_angles
    SDK::update_local_state();

    // Курсор / мышь (CInputSystem — слот резолвится динамически через паттерн)
    if (Interfaces::input_system) {
        Interfaces::input_system->set_relative_mouse_mode(!menu_open);
    }

    if (!Interfaces::engine_client || !Interfaces::engine_client->is_in_game()) {
        return;
    }

    // Локальный игрок через EntitySystem + короткие алиасы (CCSPlayerController / CCSPlayerPawn)
    auto* controller = EntitySystem::get_local_player();
    auto* pawn       = EntitySystem::get_local_pawn();
    if (!controller || !pawn) return;

    int hp      = pawn->get_health();
    int armor   = pawn->get_armor_value();
    bool scoped = pawn->is_scoped();
    Vector3 eye = pawn->get_eye_position();

    // Const-корректный доступ к схеме и касты через as<T>()
    const CCSPlayerPawn* cpawn = pawn;
    int hp_const = cpawn->get_health();
    auto* base   = pawn->as<CBaseEntity>();

    // Оружие и vdata (смещение WeaponVData резолвится паттерном)
    if (auto* ws = pawn->get_weapon_services()) {
        if (auto* wep = EntitySystem::get_entity_by_handle<CCSWeapon>(ws->get_active_weapon())) {
            if (auto* vdata = wep->get_weapon_data(); vdata && wep->can_fire()) {
                float dmg = static_cast<float>(vdata->get_damage());
                (void)dmg;
            }
        }
    }

    // ConVar в рантайме
    if (Interfaces::convar) {
        if (auto* sv_cheats = Interfaces::convar->get_convar("sv_cheats")) {
            bool cheats = sv_cheats->value.bool_val;
            (void)cheats;
        }
    }

    (void)hp; (void)hp_const; (void)armor; (void)scoped; (void)eye; (void)base;
}
```

---

## 4. Хитбоксы, трассировка и `CUserCmd`

```cpp
#include <sdk.h>

void aim_example(sdk::CCSPlayerPawn* target, sdk::CUserCmd* cmd) {
    using namespace sdk;

    auto* local = EntitySystem::get_local_pawn();
    if (!local || !target) return;

    Vector3 eye = local->get_eye_position();
    if (auto head = HitboxSystem::get_hitbox_position(target, HITBOX_HEAD)) {
        auto vis = TraceManager::is_visible(eye, *head, local, target);
        if (vis && *vis && cmd) {
            QAngle ang = Math::calc_angle(eye, *head);
            cmd->set_input_history(&ang, EntitySystem::get_local_player(), target, 0.0f);
        }
    }
}
```

---

## 5. Модульные пространства имён и короткие алиасы

- Каждый модуль Source 2 живёт в своём namespace (`sdk::client::*`, `sdk::server::*`, `sdk::global_types::*`, `sdk::engine2::*`, ...).
- Одноимённые классы в `client.dll` и `server.dll` (например `CBasePlayerController`) не конфликтуют и передают точное имя DLL в `SCHEMA_IN`.
- Наиболее частые клиентские классы имеют короткие алиасы прямо в `namespace sdk` (через `classes/entities.h` и `classes/players.h`):
  `CEntityInstance`, `CBaseEntity`, `CBaseModelEntity`, `CBasePlayerPawn`, `CCSPlayerPawn`,
  `CCSPlayerController`, `CCSWeapon`, `CCSWeaponGun`, `CCSWeaponBaseVData`, `CC4`,
  `CPlayerWeaponServices`, `CPlayerItemServices`, `CPlayerMovementServices`,
  `CGameSceneNode`, `CSkeletonInstance`, `CModelState`, `CCollisionProperty`.
- Для остальных модулей просто подключи нужный заголовок:
  ```cpp
  #include <classes/modules/server.h>
  sdk::server::CBasePlayerController* srv_ctrl = ...;
  ```

---

## 6. Паттерны (`sdk::Patterns`) и `Memory`

Все найденные сигнатуры экспортированы как `std::string_view` в `patterns/patterns.h`:

```cpp
#include <sdk.h>

void* find_create_move() {
    return sdk::Memory::find_pattern("client.dll", sdk::Patterns::Client::CREATE_MOVE);
}
```

---

## 7. Правила именования и кастомизация генератора

- **Именование аксессоров**: `m_flFlashDuration` → `get_flash_duration()`, `m_bIsScoped` → `is_scoped()`, `m_bHasHelmet` → `has_helmet()`, `m_iMVPs` → `get_mvps()`. При коллизии двух полей в одном классе используется `get_<сырое_имя>`.
- **Фиксированные массивы** (`T[N]`, `T[A][B]`): возвращаются как `std::array<T, N>&` (и `const std::array<T, N>&` для `const`-объектов).
- **Нераспознанные типы по значению и `bitfield:N`**: возвращают `void* <name>_ptr()` с комментарием `// unresolved: <тип>`.
- **Указатели на нераспознанный тип**: возвращают `std::uintptr_t` с комментарием `/* unresolved: <тип> */`.
- **Конфиги генератора**:
  - `overrides.toml` — ручное переименование полей (`"Class::m_field" = "my_name"`).
  - `names.lock.toml` — фиксация выданных имён между обновлениями CS2.
  - `methods.toml` — явные методы классов (`ret`, `args`, `signature`, `is_static`, `is_const`, `is_vfunc`).
