# CS2 C++23 SDK — Полное руководство разработчика

Этот каталог содержит готовый, самодостаточный **C++23 SDK** для Counter-Strike 2,
сгенерированный `cs2-sdk` напрямую из памяти живого процесса игры.

Ключевые особенности:
- **Устойчивость к обновлениям CS2**: оффсеты полей схемы (`SCHEMA` / `SCHEMA_IN`), `ConVar`,
  интерфейсы, `EntitySystem`, `HitboxSystem`, `TraceManager`, `CCSGOInput`, `CUserCmd` и методы
  классов резолвятся в рантайме через `SchemaManager`, `CreateInterface` и инструкционные паттерны
  `sdk::Patterns::*` — без жёстко зашитых RVA.
- **Чистая модульная архитектура**: вместо тысяч разрозненных файлов — понятная иерархия
  `core/`, `patterns/`, `schema/`, `interfaces/`, `convars/`, `structs/`, `classes/`, `functions/`.
- **Два режима сборки**:
  - **Split (`.h` + `.cpp`, по умолчанию)** — быстрая инкрементальная пересборка в больших проектах;
  - **Header-only (`--header-only`)** — нулевая настройка системы сборки, ODR-безопасно для любого числа `.cpp`.
- **Самодостаточность + опциональный логгер**: своя математика (`Colors`, `QAngle`, `TimeStamp`, `BoundingBox`, `world_to_screen`, `calc_entity_box`, `calc_player_box`), PE-секционный сканнер памяти, FNV-1a и опциональный логгер в `vendor/logger/` (отключается при генерации флагами `--no-vendor-logger` / `--no-logging` или на этапе компиляции через `SDK_EXTERNAL_LOGGER` / `SDK_DISABLE_LOGGING`).

---

## Содержание

1. [Требования и подключение к проекту](#1-требования-и-подключение-к-проекту)
2. [Полная структура каталога `sdk/`](#2-полная-структура-каталога-sdk)
3. [Макросы конфигурации и встроенный логгер](#3-макросы-конфигурации-и-встроенный-логгер)
4. [Инициализация и жизненный цикл (`SDK::setup`)](#4-инициализация-и-жизненный-цикл-sdksetup)
5. [Интерфейсы (`sdk::Interfaces`)](#5-интерфейсы-sdkinterfaces)
6. [Сущности, игроки, оружие и ESP-цикл (`EntitySystem`)](#6-сущности-игроки-оружие-и-esp-цикл-entitysystem)
7. [Хитбоксы, трассировка и пробитие (`HitboxSystem`, `TraceManager`)](#7-хитбоксы-трассировка-и-пробитие-hitboxsystem-tracemanager)
8. [Структуры движка (`CUserCmd`, `CCSGOInput`, `CViewSetup`, `CSwapChainDx11`)](#8-структуры-движка-cusercmd-ccsgoinput-cviewsetup-cswapchaindx11)
9. [Математика, память и паттерны (`Math`, `Memory`, `Patterns`, `FNV1A`)](#9-математика-память-и-паттерны-math-memory-patterns-fnv1a)
10. [Схема, правила именования и кастомизация генератора](#10-схема-правила-именования-и-кастомизация-генератора)
11. [Частые проблемы и их решение (Troubleshooting)](#11-частые-проблемы-и-их-решение-troubleshooting)

---

## 1. Требования и подключение к проекту

- **Платформа**: Windows x64 (DLL / internal-модуль в пространстве `cs2.exe`).
- **Стандарт C++**: **C++23** (`/std:c++23` в MSVC 2022+, `-std=c++23` в Clang 17+) при включённом `vendor/logger/`, или **C++20** при генерации с `--no-vendor-logger --no-logging`.

### Сравнение режимов генерации

| Режим генератора | Файлы реализации | Когда выбирать |
|---|---|---|
| По умолчанию (`Split`) | 16 `.cpp` файлов в `sdk/` | Основной режим для средних и крупных проектов: ускоряет перекомпиляцию ваших `.cpp` |
| `--header-only` | Нет `.cpp` (все реализации `inline`) | Быстрый прототип, header-only проект или простейшая интеграция без правки CMake/`.vcxproj` |
| `--per-class-headers` | По одному `.h` на каждый класс схемы | Если нужно точечно подключать отдельные классы без всего `classes/modules/client.h` |

### Вариант A — CMake (Split-режим по умолчанию)

```cmake
file(GLOB_RECURSE CS2_SDK_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/sdk/*.cpp"
)
# vendor/logger полностью header-only; пустые .cpp-заглушки внутри него исключаем
list(FILTER CS2_SDK_SOURCES EXCLUDE REGEX ".*/vendor/logger/.*")

target_sources(my_module PRIVATE ${CS2_SDK_SOURCES})
target_include_directories(my_module PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/sdk")
target_compile_features(my_module PRIVATE cxx_std_23)
```

### Вариант B — Visual Studio (`.vcxproj`, Split-режим)

1. `Project Properties → C/C++ → Language → C++ Language Standard` → **ISO C++23 Standard (`/std:c++23`)**.
2. `Project Properties → C/C++ → General → Additional Include Directories` → добавь путь к папке `sdk`.
3. Добавь в проект `.cpp` файлы из `sdk/` (`sdk.cpp`, `core/memory.cpp`, `schema/schema.cpp`,
   `interfaces/*.cpp`, `convars/convars.cpp`, `structs/*.cpp`, `classes/*.cpp`, `functions/*.cpp`).
   Файлы из `vendor/logger/*.cpp` добавлять **не нужно**.

### Вариант C — `--header-only`

Сгенерируй SDK с включённым `Output Mode: Header-only (.h)` в TUI (`[2] Settings`) или флагом `--run --header-only`:
1. Включи **C++23** и добавь `sdk/` в include directories.
2. Просто напиши `#include <sdk.h>` в любых `.cpp` файлах проекта — никаких дополнительных `.cpp` подключать не требуется.

### Точечное подключение заголовков

Единый заголовок `#include <sdk.h>` подключает все базовые подсистемы и клиентские классы (`client.dll`).
Если в конкретном `.cpp` нужны только типы, математика или классы другого модуля:

```cpp
#include <core/math.h>               // Vector3, QAngle, ViewMatrix, Math::*
#include <patterns/patterns.h>       // sdk::Patterns::*
#include <classes/modules/server.h>  // sdk::server::*
#include <interfaces/all_interfaces.h> // все ~100+ RTTI vtable-интерфейсов
```

---

## 2. Полная структура каталога `sdk/`

```text
sdk/
├── sdk.h / sdk.cpp                 # Единый заголовок + SDK::setup(), SDK::update_local_state(), k_build
├── README.md                       # Это руководство
├── manifest.json                   # Билд CS2, режим генерации, статистика и BuildReport
├── core/
│   ├── log.h                       # Обёртка над vendor/logger/logger.h (или SDK_EXTERNAL_LOGGER)
│   ├── macros.h                    # SDK_PAD / PAD, соглашения вызовов
│   ├── fnv1a.h                     # Compile-time и runtime FNV-1a (32 и 64 бита)
│   ├── math.h                      # Vector2/3/4, QAngle, Matrix3x4, ViewMatrix, Color, Transform, Math::*
│   ├── types.h                     # Примитивы, CHandle<T>, CUtlString, CStrongHandle, Hitbox/HitGroup
│   └── memory.{h,cpp}              # PE-секционный сканнер, rel32/rip, call_vmt, get_interface
├── vendor/logger/                  # Встроенный C++23 логгер (console / file / rotating / JSON sinks)
├── patterns/
│   └── patterns.h                  # Все IDA-паттерны в sdk::Patterns::<PascalModule>::<CONST>
├── schema/
│   └── schema.{h,cpp}              # SchemaManager + макросы SCHEMA / SCHEMA_IN (mutable + const)
├── interfaces/
│   ├── interfaces.{h,cpp}          # Реестр sdk::Interfaces::* и Interfaces::setup()
│   ├── engine_client.{h,cpp}       # CEngineClient (is_in_game, is_connected, get_level_name*)
│   ├── input_system.{h,cpp}        # CInputSystem (set_relative_mouse_mode с динамическим слотом)
│   ├── schema_system.{h,cpp}       # ISchemaSystem (паттерны + vtable fallback)
│   └── all_interfaces.h            # Опциональный каталог всех vtable-интерфейсов CS2
├── convars/
│   └── convars.{h,cpp}             # CConVar, CVarValue, FCVAR_*, IEngineCvar (паттерны + linked-list fallback)
├── structs/
│   ├── utl_vector.h                # CUtlVector<T>, CNetworkUtlVectorBase<T> (static_assert sizeof == 0x18)
│   ├── repeated_ptr_field.h        # Protobuf RepeatedPtrField<T>
│   ├── c_user_cmd.{h,cpp}          # CUserCmd, CCSGOUserCmd, CBaseUserCmdPB, CSubtickMoveStep, CUserCmdArray
│   ├── c_csgo_input.{h,cpp}        # CCSGOInput (углы обзора + динамическое смещение third-person)
│   ├── c_view_setup.h              # CViewSetup (камера, FOV, origin, angles)
│   └── c_swap_chain_dx11.h         # CSwapChainDx11 (m_p_swap_chain на +0x170)
├── classes/
│   ├── entities.{h,cpp}            # Фасад сущностей, короткие алиасы и встроенные хелперы
│   ├── players.{h,cpp}             # Фасад игроков, короткие алиасы и встроенные хелперы
│   └── modules/
│       ├── <module>_enums.h        # Enum'ы модуля в namespace sdk::<module>
│       └── <module>.h              # Классы модуля в топологическом порядке (sdk::<module>)
└── functions/
    ├── functions.{h,cpp}           # Functions::setup() и общие обёртки движка
    ├── entity_system.{h,cpp}       # EntitySystem (local player/pawn, поиск по индексу и CHandle)
    ├── hitbox_system.{h,cpp}       # HitboxSystem (позиции и трансформации хитбоксов/костей)
    ├── trace_manager.{h,cpp}       # TraceManager (trace_line, is_visible, simulate_fire_bullet)
    └── view_math.{h,cpp}           # Math::world_to_screen, calc_entity_box, calc_player_box, get_view_matrix
```

---

## 3. Макросы конфигурации и встроенный логгер

Определяются **до** `#include <sdk.h>` или через флаги компилятора (`/D` / `-D`):

| Макрос | Поведение |
|---|---|
| `SDK_DISABLE_LOGGING` | Полностью отключает все внутренние вызовы логов SDK (`SDK_LOG_*` → no-op) и не подключает `logger.h`. Аналог флага генератора `--no-logging`. |
| `SDK_EXTERNAL_LOGGER` | Заставляет `core/log.h` подключать `<logger/logger.h>` из вашего проекта вместо встроенного `vendor/logger/logger.h`. Удобно вместе с `--no-vendor-logger`. |
| `SDK_NO_EXCEPTIONS` | Отключает `throw std::out_of_range` / `std::invalid_argument` в `SchemaManager::require_offset` и `Color::from_hex`. Возвращает безопасный `static thread_local` dummy-объект. |

### Пример настройки встроенного логгера

```cpp
#include <sdk.h>

void init_logging() {
    auto& log = logger::Logger::instance();
    log.add_sink(std::make_shared<logger::ConsoleSink>());
    log.add_sink(std::make_shared<logger::FileSink>("cs2-module.log"));
    log.set_level(logger::Level::Info);
}
```

---

## 4. Инициализация и жизненный цикл (`SDK::setup`)

Вызови `sdk::SDK::setup()` один раз в потоке инициализации вашего DLL после загрузки основных модулей CS2:

```cpp
#include <sdk.h>

bool on_attach() {
    if (!sdk::SDK::setup()) {
        return false;
    }
    return true;
}
```

Что делает `SDK::setup()` под капотом:
1. `Interfaces::setup()` — находит все интерфейсы через `CreateInterface` (`engine2.dll`, `inputsystem.dll`, `schemasystem.dll`, `tier0.dll`, `client.dll`, …) и паттерн-синглтоны (`CCSGOInput`, `CEnginePVSManager`). Вызов идемпотентен — его безопасно повторять после подгрузки новых DLL (например, `server.dll`).
2. `SchemaManager::setup()` — обходит `ISchemaSystem` и кэширует оффсеты всех классов по ключу `(module, class, field)`.
3. `Interfaces::convar->setup()` — индексирует все `CConVar` в O(1) FNV-1a таблицу.
4. `Functions::setup()` — подготавливает кэш рантайм-функций (`EntitySystem`, `HitboxSystem`, `TraceManager`).

В начале каждого игрового кадра / `CreateMove` удобно вызывать:

```cpp
sdk::SDK::update_local_state();
// Обновляет кэш:
//   sdk::SDK::local_player_pawn       (CCSPlayerPawn*)
//   sdk::SDK::predicted_eye_position  (Vector3)
//   sdk::SDK::cam_view_angles         (QAngle)
```

---

## 5. Интерфейсы (`sdk::Interfaces`)

После `SDK::setup()` все ключевые указатели доступны напрямую в `sdk::Interfaces`:

| Указатель | Тип | Основные методы |
|---|---|---|
| `Interfaces::engine_client` | `CEngineClient*` | `is_in_game()`, `is_connected()`, `get_level_name()`, `get_level_name_short()` |
| `Interfaces::input_system` | `CInputSystem*` | `set_relative_mouse_mode(bool)` (слот извлекается из паттерна `RELATIVE_MOUSE_MODE`) |
| `Interfaces::convar` | `IEngineCvar*` | `setup()`, `get_convar(name)`, `find_var(name)`, `convar_count()` |
| `Interfaces::schema_system` | `ISchemaSystem*` | `global_type_scope()`, `find_type_scope_for_module(module)` |
| `Interfaces::csgo_input` | `CCSGOInput*` | `get_view_angles()`, `set_view_angles(QAngle)`, `is_in_third_person()`, `set_in_third_person(bool)` |

### Работа с ConVar (`IEngineCvar`)

```cpp
void inspect_convars() {
    auto* cvar = sdk::Interfaces::convar;
    if (!cvar) return;

    if (auto* sv_cheats = cvar->get_convar("sv_cheats")) {
        bool enabled = sv_cheats->value.bool_val;
        (void)enabled;
    }
    if (auto* mp_teammates = cvar->get_convar("mp_teammates_are_enemies")) {
        bool ffa = mp_teammates->value.bool_val;
        (void)ffa;
    }
    if (auto* sens = cvar->get_convar("sensitivity")) {
        float s = sens->value.float_val;
        (void)s;
    }
}
```

### Остальные ~100+ интерфейсов и ручной vtable-вызов

```cpp
#include <sdk.h>
#include <interfaces/all_interfaces.h>

void extra_interfaces() {
    // Прямой CreateInterface для любого модуля:
    auto* client = sdk::Memory::get_interface<sdk::interfaces::client::CSource2Client>(
        "client.dll", "Source2Client002"
    );
    (void)client;

    // Произвольный вызов слота vtable:
    // auto res = sdk::Memory::call_vmt<bool>(obj, slot_index, arg1, arg2);
}
```

---

## 6. Сущности, игроки, оружие и ESP-цикл (`EntitySystem`)

### Короткие алиасы в `namespace sdk`

Все классы каждого модуля живут в своём `namespace sdk::<module>` (`sdk::client`, `sdk::server`,
`sdk::global_types`, …), поэтому одноимённые классы из `client.dll` и `server.dll` никогда не
конфликтуют. Для частых клиентских классов подключены короткие алиасы прямо в `namespace sdk`:

| Короткий алиас (`sdk::`) | Полный тип (`sdk::client::`) |
|---|---|
| `CEntityInstance` | `CEntityInstance` |
| `CBaseEntity` | `C_BaseEntity` |
| `CBaseModelEntity` | `C_BaseModelEntity` |
| `CBasePlayerPawn` | `C_BasePlayerPawn` |
| `CCSPlayerController` | `CCSPlayerController` |
| `CCSPlayerPawn` | `C_CSPlayerPawn` |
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

### Встроенные хелперы на ключевых классах

| Класс | Встроенные методы |
|---|---|
| `CEntityInstance` / `CBaseEntity` | `as<T>()` (mutable + `const`), `get_schema_class_binding()`, `is_entity_player_controller()`, `is_entity_player()`, `is_entity_alive()`, `get_eye_position()`, `get_shoot_position(tick_fraction)`, `compute_hitbox_surrounding_box(mins, maxs)` |
| `CCSWeapon` (`C_CSWeaponBase`) | `get_weapon_data()` (через паттерн `WeaponVDataOffset`), `can_fire()` |
| `CPlayerItemServices` | `has_player_armor(hit_group, pawn = nullptr)` |
| `CPlayerMovementServices` | `get_duck_amount()` |
| `CCSPlayerController` | `get_local_player()`, `set_tick_base(tick_base)` |
| `CCSPlayerPawn` | `get_local_player()`, `get_interpolation_timing(a, b)`, `get_hitbox_set(index = 0)`, `hitbox_to_world_transform(...)`, `get_cs_item_services()`, `get_cs_movement_services()`, `get_cs_weapon_services()` |

### Полный пример перебора всех игроков (ESP / Radar)

```cpp
#include <sdk.h>

void iterate_players() {
    using namespace sdk;

    if (!Interfaces::engine_client || !Interfaces::engine_client->is_in_game()) {
        return;
    }

    auto* local_ctrl = EntitySystem::get_local_player();
    auto* local_pawn = EntitySystem::get_local_pawn();
    if (!local_ctrl || !local_pawn) return;

    const auto local_team = local_pawn->get_team_num();

    for (int i = 1; i <= 64; ++i) {
        auto* ctrl = EntitySystem::get_entity_by_index<CCSPlayerController>(i);
        if (!ctrl || ctrl == local_ctrl || !ctrl->get_pawn_is_alive()) continue;

        auto* pawn = EntitySystem::get_entity_by_handle<CCSPlayerPawn>(ctrl->get_player_pawn());
        if (!pawn || pawn == local_pawn || !pawn->is_entity_alive()) continue;

        const bool is_enemy = (pawn->get_team_num() != local_team);
        const auto* cpawn   = pawn; // const-корректный доступ к схеме
        const int hp        = cpawn->get_health();
        const int armor     = cpawn->get_armor_value();
        const bool scoped   = cpawn->is_scoped();
        const char* name    = ctrl->get_player_name().data();

        // Позиция в мире и проверка dormancy
        Vector3 origin{};
        if (auto* node = pawn->get_game_scene_node()) {
            if (node->is_dormant()) continue;
            origin = node->get_abs_origin();
        }

        // Активное оружие и vdata
        if (auto* ws = pawn->get_weapon_services()) {
            if (auto* wep = EntitySystem::get_entity_by_handle<CCSWeapon>(ws->get_active_weapon())) {
                if (auto* vdata = wep->get_weapon_data()) {
                    const int clip = wep->get_clip1();
                    const int dmg  = vdata->get_damage();
                    (void)clip; (void)dmg;
                }
            }
        }

        (void)is_enemy; (void)hp; (void)armor; (void)scoped; (void)name; (void)origin;
    }
}
```

---

## 7. Хитбоксы, трассировка и пробитие (`HitboxSystem`, `TraceManager`)

```cpp
#include <sdk.h>

void check_visibility_and_damage(sdk::CCSPlayerPawn* target) {
    using namespace sdk;

    auto* local = EntitySystem::get_local_pawn();
    if (!local || !target) return;

    const Vector3 eye = local->get_eye_position();

    // 1. Мировая позиция головы цели
    auto head_pos = HitboxSystem::get_hitbox_position(target, HITBOX_HEAD);
    if (!head_pos) return;

    // 2. Прямая видимость через TraceShape
    if (auto visible = TraceManager::is_visible(eye, *head_pos, local, target); visible && *visible) {
        // Цель видна напрямую
    }

    // 3. Симуляция прострела стены (Autowall / FireBullet)
    if (auto* ws = local->get_weapon_services()) {
        if (auto* wep = EntitySystem::get_entity_by_handle<CCSWeapon>(ws->get_active_weapon())) {
            PenetrationData pen{};
            if (TraceManager::simulate_fire_bullet(local, wep, eye, *head_pos, target, pen)) {
                // pen.damage — итоговый урон с учётом брони, хитгруппы и пробития
                // pen.penetrated / pen.penetration_count / pen.hitbox
            }
        }
    }
}
```

---

## 8. Структуры движка (`CUserCmd`, `CCSGOInput`, `CViewSetup`, `CSwapChainDx11`)

Все не-схемные структуры движка лежат в `structs/` и защищены compile-time `static_assert`:

### `CUserCmd` (кнопки, subtick, `set_input_history`)

```cpp
#include <sdk.h>

void on_create_move() {
    using namespace sdk;

    auto* ctrl = EntitySystem::get_local_player();
    auto* pawn = EntitySystem::get_local_pawn();
    if (!ctrl || !pawn) return;

    CUserCmd* cmd = CUserCmd::get_user_cmd(ctrl);
    if (!cmd || !cmd->csgo_user_cmd.base_user_cmd) return;

    // Чтение/модификация кнопок
    if (cmd->button_state.value & IN_JUMP) {
        // ...
    }

    // Обновление углов в input history
    if (QAngle* view = Interfaces::csgo_input->get_view_angles()) {
        cmd->set_input_history(view, ctrl, pawn, 0.0f);
    }
}
```

### `CCSGOInput` (углы обзора и третье лицо)

```cpp
if (auto* input = sdk::Interfaces::csgo_input) {
    if (sdk::QAngle* ang = input->get_view_angles()) {
        sdk::QAngle target = *ang;
        input->set_view_angles(target);
    }
    input->set_in_third_person(true);
}
```

### `CViewSetup` и `CSwapChainDx11`

- `sdk::CViewSetup` (`structs/c_view_setup.h`): поля `fov`, `fov_viewmodel`, `origin`, `angles`, `aspect_ratio` для хука `OverrideView`.
- `sdk::CSwapChainDx11` (`structs/c_swap_chain_dx11.h`): `m_p_swap_chain` (`void*` / `IDXGISwapChain*`) на смещении `+0x170` для хука `Present` / `ResizeBuffers`.

---

## 9. Математика, память и паттерны (`Math`, `Memory`, `Patterns`, `FNV1A`)

### Паттерны и PE-секционный сканнер

Все паттерны из базы экспортируются как `inline constexpr std::string_view` в `sdk::Patterns::<PascalModule>::<SCREAMING_SNAKE_CASE>`:

```cpp
#include <sdk.h>

void* get_create_move() {
    return sdk::Memory::find_pattern("client.dll", sdk::Patterns::Client::CREATE_MOVE);
}

void* resolve_global_from_rip() {
    auto* hit = sdk::Memory::find_pattern("client.dll", sdk::Patterns::Client::P_CSGO_INPUT_INSTANCE);
    return hit ? sdk::Memory::resolve_relative_address(hit, 3, 7) : nullptr;
}
```

### Математика, World-to-Screen, BoundingBox, `Colors` и `TimeStamp`

```cpp
#include <sdk.h>

void math_demo(sdk::CCSPlayerPawn* pawn, sdk::CBaseEntity* ent) {
    using namespace sdk;

    // 1. Углы, нормализация, кламп и сегменты окружности
    QAngle aim = Math::calc_angle(Vector{0.f, 0.f, 0.f}, Vector{100.f, 20.f, 5.f});
    Math::normalize_angle(aim);
    Math::clamp_angle(aim);
    int segs = Math::calc_segments(25.0f); // [16..128]

    // 2. World-to-Screen (автоматически берёт pViewMatrix и размер экрана из ImGui / engine2 / WinAPI)
    Vector2D screen{};
    if (Math::world_to_screen(Vector{10.f, 20.f, 30.f}, &screen)) {
        // screen.x, screen.y
    }

    // 3. BoundingBox для игрока (точная капсула по HITBOX_HEAD) и произвольной сущности
    BoundingBox player_box{}, ent_box{};
    if (pawn && Math::calc_player_box(pawn, player_box)) {
        // player_box.x, y, w, h
    }
    if (ent && Math::calc_entity_box(ent, ent_box, /*compute=*/true)) {
        // ent_box.x, y, w, h
    }

    // 4. Тики и TimeStamp
    int ticks = time_to_ticks(0.25f);
    float sec = round_to_ticks(ticks_to_time(ticks));
    TimeStamp ts(sec);
    float exact = ts.to_time();

    // 5. Colors (ARGB, Hex, HSV, опционально ToImColor() если подключён ImGui)
    Colors gold = Colors::FromHex("#FBAC18");
    auto hsv = gold.ToHSV();
    Colors shifted = Colors::FromHSV(hsv.hueDegrees + 30.f, hsv.saturation, hsv.value, 200);
    (void)segs; (void)exact; (void)shifted;
}
```

### Compile-time FNV-1a

```cpp
constexpr std::uint32_t h = sdk::FNV1A::Hash("CCSPlayerController");
```

---

## 10. Схема, правила именования и кастомизация генератора

### Правила генерации аксессоров

| Исходное поле схемы | Сгенерированный метод | Правило |
|---|---|---|
| `m_flFlashDuration` (`float32`) | `get_flash_duration()` | Снимается венгерский префикс `fl`, добавляется `get_` |
| `m_iMVPs` (`int32`) | `get_mvps()` | Акронимы во множественном числе нормализуются (`MVPs` → `mvps`) |
| `m_bIsScoped` (`bool`) | `is_scoped()` | Bool-префиксы `is_`, `has_`, `can_`, `should_` остаются без `get_` |
| `m_szPlayerName` (`char[128]`) | `get_player_name()` → `std::array<char, 128>&` | Фиксированные массивы маппятся на `std::array` (mutable + `const`) |
| `m_bFlags` (`bitfield:4`) | `get_flags_ptr()` → `void*` | Битовые поля и нераспознанные value-типы никогда не получают ложный тип |
| `m_pOpaque` (`UnknownType*`) | `get_opaque()` → `std::uintptr_t` | Нераспознанный указатель с комментарием `/* unresolved: ... */` |
| Коллизия имён в одном классе | `get_<сырое_имя>` | Плюс `names.lock.toml` фиксирует имена между обновлениями CS2 |

### Файлы кастомизации рядом с `cs2-sdk.exe`

- **`overrides.toml`** — переименование отдельных полей:
  ```toml
  "CGameSceneNode::m_bDormant" = "is_dormant"
  "C_CSWeaponBase::m_bInReload" = "is_reloading"
  ```
- **`methods.toml`** — добавление явных C++ методов на классы схемы (обычных, `is_static`, `is_const`, `is_vfunc`):
  ```toml
  [[method]]
  signature = "C_BaseEntity_UpdateSubclass"
  class = "C_BaseEntity"
  module = "client"
  method = "update_subclass"
  ret = "void"
  args = []
  ```
- **`names.lock.toml`** — обновляется автоматически после дампа и предотвращает случайный ренейм существующих геттеров при появлении новых полей в апдейтах CS2.

---

## 11. Частые проблемы и их решение (Troubleshooting)

| Проблема | Причина | Решение |
|---|---|---|
| Ошибка компиляции на `<expected>` / `std::formattable` | Включён C++17 или C++20 | Переключи проект на **C++23** (`/std:c++23` или `-std=c++23`) |
| `LNK2005` / multiple definition при линковке | В проект попали `.cpp` из `vendor/logger/` или смешались файлы split и `--header-only` | Исключи `vendor/logger/*.cpp` из списка компиляции, либо перегенерируй чистый `--header-only` |
| Конфликт логгеров | В проекте уже подключён свой `logger/logger.h` | Добавь `#define SDK_EXTERNAL_LOGGER` до `#include <sdk.h>` |
| Исключение `std::out_of_range` при вызове геттера схемы | `SDK::setup()` не вызывался, либо Valve переименовала/удалила поле | Убедись, что вызван `SDK::setup()`. Если исключения отключены в проекте, добавь `-DSDK_NO_EXCEPTIONS` |
| `Interfaces::*` возвращает `nullptr` | `SDK::setup()` вызван до полной загрузки DLL игры | Вызывай `SDK::setup()` после загрузки `client.dll` / `engine2.dll`; при подгрузке `server.dll` повторно вызови `Interfaces::setup()` |
| После патча CS2 перестал находиться паттерн | Valve изменила пролог функции | Перезапусти `cs2-sdk.exe`: self-healing автоматически переякорит сдвинувшиеся прологи через `.state/patterns.json` |
