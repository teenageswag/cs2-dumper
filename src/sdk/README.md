# CS2 C++20 SDK — Руководство по использованию

Этот каталог содержит готовый header-only C++20 SDK для Counter-Strike 2.
Офсеты полей схемы разрешаются в рантайме по `(module, class, field)` через `SchemaManager`,
поэтому код на базе аксессоров переживает большинство обновлений игры без перегенерации.

## 1. Подключение и инициализация

Добавь каталог `sdk/` в include paths проекта (стандарт **C++20**) и подключи единый заголовок:

```cpp
#include <sdk.hpp>
```

При старте модуля (в `DllMain` / потоке инициализации) проверь готовность `SchemaManager`:

```cpp
bool init_sdk() {
    if (!sdk::SchemaManager::validate()) {
        // schemasystem.dll ещё не загружен или изменился layout SchemaSystem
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

## 2. Локальный игрок: Controller и Pawn

`CGameEntitySystem` (подключается автоматически из `impl/entity_system.hpp`) даёт доступ
к локальному контроллеру и списку сущностей, а `CHandle<T>::Get()` безопасно разыменовывает хендл:

```cpp
#include <sdk.hpp>

void inspect_local_player() {
    auto* controller = CGameEntitySystem::GetLocalPlayer();
    if (!controller) return;

    // Поля контроллера (CCSPlayerController наследует CBasePlayerController)
    std::uint64_t steam_id = controller->get_steam_id();
    const char* name       = controller->get_player_name().data(); // std::array<char, 128>
    bool pawn_alive        = controller->get_pawn_is_alive();
    (void)steam_id; (void)name;

    if (!pawn_alive) return;

    // Получение C_CSPlayerPawn из CHandle<C_CSPlayerPawn>
    auto* pawn = controller->get_player_pawn().Get();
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
        auto* controller = reinterpret_cast<sdk::client::CCSPlayerController*>(
            CGameEntitySystem::GetEntityByIndex(i)
        );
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

## 3. Интерфейсы (`CInputSystem`, `CEnginePVSManager`, `CPanoramaUIEngine`)

### Пример: переключение курсора / режима мыши (`SetRelativeMouseMode`)

**Способ 1 (рекомендуемый — переживает апдейты CS2 без перегенерации):**
получение через `sdk::get_interface<T>(module, interface_name)` (вызывает `CreateInterface`):

```cpp
#include <sdk.hpp>

void set_menu_mouse(bool menu_open) {
    static auto* input_system = sdk::get_interface<sdk::interfaces::inputsystem::CInputSystem>(
        "inputsystem.dll",
        "InputSystemVersion001"
    );
    if (!input_system) return;

    // false — освободить курсор (меню открыто), true — вернуть захват мыши в игру
    input_system->SetRelativeMouseMode(!menu_open);
}
```

**Способ 2 (через RVA текущего дампа из `offsets.hpp`):**

```cpp
auto base = sdk::module_base("inputsystem.dll");
if (base) {
    auto* input_system = reinterpret_cast<sdk::interfaces::inputsystem::CInputSystem*>(
        base + offsets::inputsystem::InputSystemVersion001
    );
    input_system->SetRelativeMouseMode(false);
}
```

### Другие типизированные интерфейсы из `interfaces.hpp`

```cpp
// Panorama UI
auto* panorama = sdk::get_interface<sdk::interfaces::panorama::CPanoramaUIEngine>(
    "panorama.dll", "PanoramaUIEngine001"
);
void* ui_engine = panorama ? panorama->GetUIEngine() : nullptr;

// Engine PVS Manager (через RVA из offsets.hpp — не зарегистрирован в CreateInterface)
if (auto engine_base = sdk::module_base("engine2.dll")) {
    auto* pvs = reinterpret_cast<sdk::interfaces::engine2::CEnginePVSManager*>(
        engine_base + offsets::engine2::pPVSManager
    );
    pvs->SetPvsEnabled(false);
}
```

Для произвольного vtable-вызова на любом объекте доступен `sdk::vfunc<Ret>(this_ptr, slot_index, args...)`:

```cpp
bool alive = sdk::vfunc<bool>(pawn, 155);
```

---

## 4. Сигнатуры (`patterns.hpp`) и поиск функций (`sdk::find`)

В `patterns.hpp` лежат IDA-паттерны в `pattern::<module>::<Name>`. Поиск в памяти делается через `sdk::find`:

```cpp
#include <sdk.hpp>

void* get_create_move_addr() {
    static void* addr = sdk::find("client.dll", pattern::client::CreateMove.data());
    return addr;
}

void* get_set_view_angles_addr() {
    static void* addr = sdk::find("client.dll", pattern::client::SetViewAngles.data());
    return addr;
}
```

---

## 5. Структуры движка (`engine/*.h`) и глобальные оффсеты (`offsets.hpp`)

Не-схемные структуры (`CCSGOInput`, `CUserCmd`, `CBaseUserCmdPB`, `CViewSetup`, `CSwapChainDx11` и др.) лежат в `engine/*.h` и уже подключены в `sdk.hpp`:

```cpp
#include <sdk.hpp>

sdk::QAngle read_view_angles() {
    auto client = sdk::module_base("client.dll");
    if (!client) return {};
    auto input_addr = client + CCSGOInput::kInstance_rva;
    return *reinterpret_cast<sdk::QAngle*>(input_addr + CCSGOInput::m_angViewAngles);
}
```

---

## 6. Нераспознанные поля, массивы и правила именования

- **Именование аксессоров**: `m_flFlashDuration` → `get_flash_duration()`, `m_bIsScoped` → `is_scoped()`, `m_bHasHelmet` → `has_helmet()`. При коллизии двух полей в одном классе используется `get_<сырое_имя>`.
- **Фиксированные массивы** (`T[N]`, `T[A][B]`): возвращаются как `std::array<T, N>&` (например `controller->get_player_name().data()`).
- **Нераспознанные типы по значению и `bitfield:N`**: не получают типизированный `SCHEMA_IN` — вместо этого генерируется `void* <name>_ptr()` с комментарием `// unresolved: <тип>`.
- **Указатели на нераспознанный тип**: генерируются с типом `std::uintptr_t` и комментарием `/* unresolved: <тип> */`.

---

## 7. Кастомизация и свой `SchemaManager`

- **Переименование полей**: добавь строки `"Class::m_field" = "my_name"` в `overrides.toml` перед запуском генератора.
- **Стабильность имён**: `names.lock.toml` автоматически сохраняет выданные имена между апдейтами CS2.
- **Методы классов**: описываются явно (`ret`, `args`, `signature`, опционально `is_vfunc = true`) в `methods.toml`.
- **Свой резолвер оффсетов**:
  - через колбэк: `sdk::SchemaManager::set_provider(&my_offset_lookup);`
  - или полной заменой класса: объяви свой `namespace sdk { class SchemaManager { ... }; }` и `#define SDK_CUSTOM_SCHEMA_MANAGER` до `#include <sdk.hpp>`.
