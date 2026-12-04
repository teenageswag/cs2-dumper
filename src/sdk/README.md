# CS2 C++20 SDK — Руководство по использованию

Этот каталог содержит готовый header-only C++20 SDK для Counter-Strike 2.
Интерфейсы (`sdk::Interfaces::*`), `EntitySystem`, кэш `ConVar`'ов и офсеты схемы (`SchemaManager`)
инициализируются автоматически одним вызовом `sdk::setup()` — без ручных `get_interface(...)` и жёстких RVA.

## 1. Подключение и инициализация

Добавь каталог `sdk/` в include paths проекта (стандарт **C++20**) и подключи единый заголовок:

```cpp
#include <sdk.hpp>
```

При старте модуля (в потоке инициализации после инжекта) вызови **`sdk::setup()`**:

```cpp
bool init_sdk() {
    // Автоматически находит все интерфейсы (CreateInterface + паттерн-синглтоны),
    // настраивает EntitySystem, загружает офсеты из SchemaSystem_001 и собирает кэш ConVar'ов.
    if (!sdk::setup()) {
        return false;
    }
    return true;
}
```

Если нужен только один модуль (быстрее компиляция), можно подключать точечно:

```cpp
#include <client/C_CSPlayerPawn.hpp>
#include <client/CCSPlayerController.hpp>
#include <interfaces.hpp>
```

---

## 2. Готовые интерфейсы (`sdk::Interfaces`)

После `sdk::setup()` все указатели уже заполнены в `sdk::Interfaces` — вызывать `sdk::get_interface(...)` вручную больше не нужно:

### Переключение мыши / курсора (`CInputSystem`)

```cpp
void set_menu_mouse(bool menu_open) {
    if (!sdk::Interfaces::input_system) return;

    // false — освободить курсор (меню открыто), true — вернуть захват мыши в игру
    sdk::Interfaces::input_system->SetRelativeMouseMode(!menu_open);
    // или в snake_case:
    // sdk::Interfaces::input_system->set_relative_mouse_mode(!menu_open);
}
```

### Проверка состояния игры (`CEngineClient`)

```cpp
bool in_match() {
    auto* engine = sdk::Interfaces::engine_client;
    return engine && engine->is_connected() && engine->is_in_game();
}
```

### Углы обзора (`CCSGOInput` — найден автоматически по паттерну)

```cpp
void read_and_set_angles() {
    auto* input = sdk::Interfaces::csgo_input;
    if (!input) return;

    sdk::QAngle angles = input->get_view_angles();
    input->set_view_angles(angles);
}
```

### Работа с ConVar'ами в рантайме (`CCvar`)

```cpp
bool is_sv_cheats_enabled() {
    auto* cvar = sdk::Interfaces::convar;
    if (!cvar) return false;

    if (auto* sv_cheats = cvar->get_convar("sv_cheats")) {
        return sv_cheats->value.bool_val;
    }
    return false;
}
```

### Panorama UI и PVS Manager (и все остальные ~100+ интерфейсов)

```cpp
// Panorama UI
void* ui_engine = sdk::Interfaces::panorama_ui_engine
    ? sdk::Interfaces::panorama_ui_engine->GetUIEngine()
    : nullptr;

// Engine PVS Manager (найден автоматически по паттерну pPVSManager)
if (sdk::Interfaces::pvs_manager) {
    sdk::Interfaces::pvs_manager->SetPvsEnabled(false);
}
```

> В `sdk::Interfaces` доступны статические указатели на **все** обнаруженные интерфейсы CS2 (`schema_system`, `input_system`, `engine_client`, `convar`, `csgo_input`, `pvs_manager`, `panorama_ui_engine`, `source2_client`, `prediction`, `inventory_manager`, `client_mode`, `material_system`, `scene_system`, `resource_system`, `network_system`, `localize` и др.). Вызов `sdk::Interfaces::setup()` идемпотентен — его можно вызывать повторно после подгрузки новых DLL (например `server.dll`).

Для произвольного vtable-вызова на любом объекте также доступен `sdk::vfunc<Ret>(this_ptr, slot_index, args...)`:

```cpp
bool alive = sdk::vfunc<bool>(pawn, 155);
```

---

## 3. Локальный игрок: Controller и Pawn (`sdk::EntitySystem`)

`sdk::EntitySystem` (из `impl/entity_system.hpp`, также доступен по алиасу `CGameEntitySystem`) резолвит глобальные слоты через паттерны (`pGameEntitySystem`, `pLocalPlayerController`), а `CHandle<T>::Get()` безопасно разыменовывает хендлы:

```cpp
#include <sdk.hpp>

void inspect_local_player() {
    if (!sdk::Interfaces::engine_client || !sdk::Interfaces::engine_client->is_in_game()) {
        return;
    }

    auto* controller = sdk::EntitySystem::get_local_player();
    if (!controller) return;

    // Поля контроллера (CCSPlayerController наследует CBasePlayerController)
    std::uint64_t steam_id = controller->get_steam_id();
    const char* name       = controller->get_player_name().data(); // std::array<char, 128>
    bool pawn_alive        = controller->get_pawn_is_alive();
    (void)steam_id; (void)name;

    if (!pawn_alive) return;

    // Получение C_CSPlayerPawn напрямую или через CHandle
    auto* pawn = sdk::EntitySystem::get_local_pawn(); // эквивалентно controller->get_player_pawn().Get()
    if (!pawn) return;

    // Поля из всей цепочки наследования: C_BaseEntity -> C_BasePlayerPawn -> C_CSPlayerPawnBase -> C_CSPlayerPawn
    int   hp      = pawn->get_health();
    int   team    = pawn->get_team_num();
    int   armor   = pawn->get_armor_value();
    bool  scoped  = pawn->is_scoped();
    float flash   = pawn->get_flash_duration();

    // Позиция в мире через CGameSceneNode
    if (auto* node = pawn->get_game_scene_node()) {
        sdk::Vector origin = node->get_abs_origin();
        bool dormant       = node->get_dormant();
        (void)origin; (void)dormant;
    }

    // Активное оружие через CPlayer_WeaponServices
    if (auto* weapons = pawn->get_weapon_services()) {
        auto* active = weapons->get_active_weapon().Get();
        (void)active;
    }

    (void)hp; (void)team; (void)armor; (void)scoped; (void)flash;
}
```

### Перебор всех игроков в матче

```cpp
void for_each_player() {
    for (int i = 1; i <= 64; ++i) {
        auto* controller = sdk::EntitySystem::get_entity_by_index<sdk::client::CCSPlayerController>(i);
        if (!controller) continue;

        auto* pawn = controller->get_player_pawn().Get();
        if (!pawn || pawn->get_health() <= 0) continue;

        int team = pawn->get_team_num(); // 2 = T, 3 = CT
        (void)team;
    }
}
```

> **Про `client` и `server`:** классы каждого модуля лежат в своём namespace (`sdk::client::*`, `sdk::server::*`, `sdk::global_types::*`). Одноимённые классы (например `CBasePlayerController`) не конфликтуют и передают правильное имя DLL в `SCHEMA_IN`.

---

## 4. Сигнатуры (`patterns.hpp`) и поиск функций (`sdk::find`)

В `patterns.hpp` лежат IDA-паттерны в `pattern::<module>::<Name>`. Поиск в памяти делается через `sdk::find` / `sdk::find_rel32`:

```cpp
#include <sdk.hpp>

void* get_create_move_addr() {
    static void* addr = sdk::find("client.dll", pattern::client::CreateMove.data());
    return addr;
}
```

---

## 5. Структуры движка (`engine/*.h`) и глобальные оффсеты (`offsets.hpp`)

Не-схемные структуры (`CCSGOInput`, `CUserCmd`, `CBaseUserCmdPB`, `CViewSetup`, `CSwapChainDx11` и др.) лежат в `engine/*.h` и уже подключены в `sdk.hpp`.

---

## 6. Нераспознанные поля, массивы и правила именования

- **Именование аксессоров**: `m_flFlashDuration` → `get_flash_duration()`, `m_bIsScoped` → `is_scoped()`, `m_bHasHelmet` → `has_helmet()`. При коллизии двух полей в одном классе используется `get_<сырое_имя>`.
- **Фиксированные массивы** (`T[N]`, `T[A][B]`): возвращаются как `std::array<T, N>&` (например `controller->get_player_name().data()`).
- **Нераспознанные типы по значению и `bitfield:N`**: не получают типизированный `SCHEMA_IN` — вместо этого генерируется `void* <name>_ptr()` с комментарием `// unresolved: <тип>`.
- **Указатели на нераспознанный тип**: генерируются с типом `std::uintptr_t` и комментарием `/* unresolved: <тип> */`.

---

## 7. Кастомизация, диагностика и свой `SchemaManager`

- **Логгер диагностики** (опционально): `sdk::set_logger([](const char* lvl, const char* msg) { ... });` — если не задан, SDK полностью «молчалив» и не тянет внешних зависимостей.
- **Переименование полей**: добавь строки `"Class::m_field" = "my_name"` в `overrides.toml` перед запуском генератора.
- **Стабильность имён**: `names.lock.toml` автоматически сохраняет выданные имена между апдейтами CS2.
- **Методы классов**: описываются явно (`ret`, `args`, `signature`, опционально `is_vfunc = true`) в `methods.toml`.
- **Свой резолвер оффсетов**:
  - через колбэк: `sdk::SchemaManager::set_provider(&my_offset_lookup);`
  - или полной заменой класса: объяви свой `namespace sdk { class SchemaManager { ... }; }` и `#define SDK_CUSTOM_SCHEMA_MANAGER` до `#include <sdk.hpp>`.
