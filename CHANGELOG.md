# Changelog

Все заметные изменения публичного контракта и архитектуры `cs2-sdk` фиксируются здесь.

## v5.0.0 — 2026-12-08

### Десктопный GUI на Native Shell и сохранение CLI в одном `.exe`
- **Новый десктопный GUI на `Native Shell` (`nsh-core`/`nsh-base`/`nsh-platform-windows = 0.8.1`, чистый Rust без QuickJS/TSX)**:
  - Запускается при вызове `cs2-sdk.exe` без аргументов командной строки без мигания консольного окна (`#![windows_subsystem = "windows"]`).
  - Выполнен в строгом ASCII-стиле: встроенный моноширинный шрифт `JetBrains Mono` (`assets/JetBrainsMono-Regular.woff2`, fallback `Consolas`), 11-цветная палитра в `src/gui/theme.rs`, отсутствие скруглений, градиентов и эмодзи.
  - Все флаги и параметры CLI доступны в панели `[ PARAMS ]` с автосохранением в `cs2-sdk.toml`.
  - Фоновое выполнение дампа и диагностики схем без блокировки UI, кооперативная отмена (`CancelToken`), прогресс-бар и фильтрация лога.
  - Полное управление с клавиатуры (`Tab`/`Shift+Tab`, `Enter`/`Space`, `Ctrl+R`, `Ctrl+D`, `Ctrl+L`, `Esc`) и адаптивная раскладка при сужении окна (`< 760 pt`).
- **Режим CLI сохранён без изменений контракта**:
  - При передаче любых аргументов командной строки `cs2-sdk.exe` подключается к родительской консоли (`AttachConsole(ATTACH_PARENT_PROCESS)` с сохранением пайпов и перенаправлений в файл) и воспроизводит прежние флаги, формат вывода и коды возврата.
- **Разделение ядра и интерфейса**:
  - Выделен UI-независимый слой `src/events.rs` (`DumpEvent`, `SoundCue`, `CancelToken`); `src/pipeline.rs`, `src/analysis/`, `src/patterns/`, `src/checks.rs` больше не зависят от интерфейса.
  - Удалены `src/tui/`, `src/ui.rs` и зависимости `ratatui`, `crossterm`.
  - Добавлены модульные тесты ядра и headless-тесты GUI (`tests/gui_tests.rs` на `nsh-testing`).

## v4.1.0 — 2026-12-06

### Новый интерактивный TUI / CLI (`ratatui` + `crossterm`)
- **Запуск дампа по нажатию, а не сразу при открытии `.exe`**:
  - При обычном запуске `cs2-sdk.exe` (с автоматическим UAC на Windows) открывается интерактивный 4-вкладочный **TUI** в фирменной тёмно-золотой палитре; дамп запускается вручную по `Enter` / `D`.
  - Для скриптов, батников и CI добавлен флаг `--run` (и автоматический fallback в headless-режим, если stdout/stdin не TTY).
- **4 полноценных экрана TUI**:
  - **`[1] Dashboard`**: живой статус процесса `cs2.exe` (PID через WinAPI `CreateToolhelp32Snapshot`, без нагрузки на memflow) + индикатор прав `Admin`, меню действий (`Start SDK Dump`, `Run Schema Diagnostics`, `Settings`, `Open Output Folder`, `Exit`), карточка активного профиля и сводка последнего дампа из `manifest.json`/`.state/status.json`.
  - **`Live Dump Runner`**: фоновый запуск пайплайна без зависания интерфейса, 5-ступенчатый stepper с таймерами, плавный прогресс-бар сканирования паттернов и прокручиваемый лог с фильтром `[F]` (`Important` / `All` / `Warn/Err`), кнопками повторного запуска и открытия `sdk/` в Проводнике.
  - **`[2] Settings`**: редактирование всех 15 параметров (`Language`, `Output Mode`, `Class Layout`, `Output Directory`, `Target Process`, этапы пайплайна, пути `overrides.toml`/`methods.toml`/`names.lock.toml`/`previous`, звук, verbosity, memflow connector) с модальным редактором строк, сбросом на дефолты `[R]` и **автоматическим сохранением** в `cs2-sdk.toml`.
  - **`[3] Diagnostics`**: живой запуск `SchemaSystem` диагностики с таблицей `type_scopes` и `!GlobalTypes` + проверка локальных конфигов и прологов self-healing.
  - **`[4] Report`**: интерактивный просмотр всех self-checks из `.state/status.json` и счётчиков `BuildReport` из `manifest.json`.
- **Опциональный `vendor/logger` и опциональные логи SDK**:
  - Добавлены флаги `--no-vendor-logger` (не копировать файлы `vendor/logger/` в `sdk/`) и `--no-logging` (выключить все внутренние логи SDK; также доступен C++ макрос `#define SDK_DISABLE_LOGGING`), а также обе опции в TUI `[2] Settings` и `cs2-sdk.toml`. При `--no-vendor-logger --no-logging` сгенерированный SDK компилируется даже на чистом C++20.
- **Расширенная математика, `Colors`, `TimeStamp` и `functions/view_math.{h,cpp}`**:
  - `core/math.h`: обновлён `QAngle` (`pitch`/`yaw`/`roll` + `x`/`y`/`z`, `normalize`, `clamp_for_player_view`, `static_assert`), добавлены `Color`/`Colors` (ARGB/Hex/HSV + опциональный `ToImColor()` при подключённом ImGui), `BoundingBox`, `Matrix2x4`, `Matrix3x3`, `ViewMatrix`, `Transform::to_matrix3x4(origin)`, `TICK_INTERVAL`, `time_to_ticks`, `ticks_to_time`, `round_to_ticks`, обновлён `TimeStamp` (`normalize`, `to_time`), добавлены `Math::calc_segments`, `Math::vector_transform`, `Math::calc_angle`, `Math::normalize_angle`, `Math::clamp_angle`.
  - `C_BaseEntity::compute_hitbox_surrounding_box(mins, maxs)` через паттерн `C_BaseEntity_ComputeHitboxSurroundingBox`.
  - Новый модуль `functions/view_math.{h,cpp}` (`functions/view_math_impl.h` в `--header-only`): `Math::get_view_matrix`, `Math::get_screen_size` (ImGui / `pWindowWidth`+`pWindowHeight` / WinAPI fallback), `Math::world_to_screen`, `Math::calc_entity_box`, `Math::calc_player_box` (точная проекция капсулы по `HITBOX_HEAD` с fallback по `m_fFlags`/`m_flDuckAmount`).
- **Мультиязычность (`EN` / `RU`)**: английский по умолчанию с мгновенным переключением на русский в Settings (`src/tui/i18n.rs`).
- **Архитектура**: вынесены `src/config.rs` (`AppConfig`), `src/pipeline.rs` (`run_dump`, `run_diagnose_schemas`), `src/process_probe.rs` и потокобезопасная event-шина `UiEvent` в `src/ui.rs` (`AtomicBool` вместо `static mut NO_SOUND`). Покрыто юнит-тестами рендера на `ratatui::backend::TestBackend` и автосохранения конфига.

## v4.0.0 — 2026-12-06

### Полная переработка генерируемого SDK (C++23, устойчивость к обновлениям, удаление legacy)

#### 1. Новый паттерн-движок на `iced-x86` и `sdk::Patterns::*`
- **Инструкционно-точный синтезатор паттернов (`src/patterns/mod.rs`)**: заменён наивный побайтовый `relocatable_mask()` на декодирование целых x86-64 инструкций через `iced-x86`. Автоматически маскируются все RIP-relative смещения (`[rip+disp32]`, `FF 15`/`FF 25`, SSE/AVX), относительные `call`/`jmp` и смещения полей/стека без обрезки посередине инструкции.
- **Расширена база паттернов (`src/patterns/database.rs`)**: добавлено 14 рантайм-паттернов подсистем (`CCvar_GetFirstConvarIndex`, `CCvar_GetNextConvarIndex`, `CCvar_GetConvarByIndex`, `CSchemaSystem_FindTypeScopeForModule`, `CSchemaSystem_GlobalTypeScope`, `CCSGOInput_ThirdPersonOffset`, `C_CSWeaponBase_WeaponVDataOffset`, `CPlayerMovementServices_SetPredictionData`, `CPlayerMovementServices_ResetPredictionData`, `C_BaseEntity_CalculateShootPosition`, `C_CSPlayerPawn_GetInterpolationTiming`, `C_CSPlayerPawn_HitboxToWorldTransform`, `pUserCmdArray`, `CreateEntityByName_Client`).
- **Новый `patterns/patterns.h`**: все паттерны экспортируются как `inline constexpr std::string_view` в `sdk::Patterns::<PascalModule>::<SCREAMING_SNAKE_CASE>`.

#### 2. Модульная структура SDK (`.h` + `.cpp` по умолчанию, `--header-only` опционально)
- **Компактная иерархия `sdk/`** вместо тысяч разрозненных файлов:
  - `sdk.h` / `sdk.cpp` (`SDK::setup()`, `SDK::update_local_state()`);
  - `core/` (`log.h`, `macros.h`, `fnv1a.h`, `math.h`, `types.h`, PE-секционный `memory.{h,cpp}`);
  - `vendor/logger/` — встроенный C++23 логгер (подменяется через `#define SDK_EXTERNAL_LOGGER`);
  - `schema/schema.{h,cpp}` — `SchemaManager` с `std::out_of_range` (и безопасным fallback под `SDK_NO_EXCEPTIONS`), `SCHEMA` и `SCHEMA_IN` с **mutable + `const`** перегрузками;
  - `interfaces/` — модульные `engine_client`, `input_system` (динамический vtable-слот), `schema_system` (паттерны + vtable fallback), `interfaces` и опциональный `all_interfaces.h`;
  - `convars/convars.{h,cpp}` — `IEngineCvar` через паттерны `tier0.dll` + fallback по связному списку;
  - `structs/` — настоящие C++ структуры движка с `static_assert`: `CUtlVector`, `RepeatedPtrField`, `CUserCmd` + `CCSGOUserCmd` + `CBaseUserCmdPB` + `CSubtickMoveStep`, `CCSGOInput`, `CViewSetup`, `CSwapChainDx11`;
  - `classes/` — компактные помодульные `classes/modules/<mod>{,_enums}.h` (или `--per-class-headers`), фасады `classes/entities.{h,cpp}` и `classes/players.{h,cpp}` с короткими алиасами в `namespace sdk` (`CCSPlayerPawn`, `CBaseEntity`, `CCSWeapon`, `CCSPlayerController`, …) и встроенными хелперами (`as<T>()`, `get_eye_position()`, `get_weapon_data()`, `can_fire()`, `has_player_armor()`, …);
  - `functions/` — `Functions`, `EntitySystem`, `HitboxSystem`, `TraceManager` — полностью паттерновые, без жёстких RVA.
- **Улучшена очистка имён (`src/sdk/naming.rs`)**: расширены венгерские префиксы (`un`, `ui`, `ul`, `ub`, `us`, `arr`, `v`, `q`, `f`, `pch`, `psz`, `ch`, `rt`, `ms`, …), нормализация акронимов во множественном числе (`m_iMVPs` → `get_mvps`), bool-префиксы `can_`/`should_`.
- **Заполнены `methods.toml` и `overrides.toml`** типовыми методами и идиоматичными именами.

#### 3. Удаление legacy-формата (Breaking)
- Полностью удалены `--format legacy`, `--legacy-json`, `--legacy-output`, каталог `src/output/*`, `src/patterns/offsets_writer.rs` и legacy-волкеры `src/analysis/{convars,entities,gameevents,weapons,schema_lookup}.rs`.
- `cs2-sdk` теперь генерирует исключительно C++23 SDK (`--header-only`, `--per-class-headers`).
- Проверка компиляции и линковки подтверждена `clang++ -std=c++23 -Wall -Wextra -Werror` в обоих режимах (split `.h + .cpp` и `--header-only`, включая проверку отсутствия нарушений ODR между несколькими TU и компиляцию всех 33 модулей схем CS2).

## v3.1.0 — 2026-12-05

### Автоматическая инициализация SDK (`sdk::setup()` и `sdk::Interfaces`)
- **`sdk::Interfaces` (`sdk/interfaces.hpp`)**: генерируется готовый класс со `static inline` указателями на все обнаруженные интерфейсы (`schema_system`, `input_system`, `engine_client`, `convar`, `csgo_input`, `pvs_manager`, `panorama_ui_engine` и все остальные 100+ интерфейсов) и методом `sdk::Interfaces::setup()`, который сам вызывает `CreateInterface` и `sdk::find_rel32` (для паттерн-синглтонов вроде `CCSGOInput` / `CEnginePVSManager`) без ручных `sdk::get_interface(...)`.
- **Единая точка входа `sdk::setup()` (`sdk/sdk.hpp`)**: одним вызовом инициализирует `sdk::Interfaces::setup()`, `sdk::EntitySystem::setup()`, `sdk::SchemaManager::validate()` и кэш `ConVar`'ов (`sdk::Interfaces::convar->setup()`).
- **Готовые inline-методы на ключевых интерфейсах** (невиртуальные — не меняют layout vtable):
  - `CEngineClient`: `is_in_game()`, `is_connected()` (по актуальным паттернам из дампа);
  - `CCSGOInput`: `get_view_angles()`, `set_view_angles()` (по актуальным паттернам `GetViewAngles` / `SetViewAngles`);
  - `CCvar`: `setup()`, `get_convar(name)`, `find_var(name)` с FNV-1a кэшем живых `sdk::CConVar*`;
  - `CSchemaSystem`: `global_type_scope()`, `find_type_scope_for_module(name)`;
  - snake_case-алиасы `set_relative_mouse_mode()`, `set_pvs_enabled()`, `get_ui_engine()`.
- **Паттерновый `sdk::EntitySystem` (`sdk/impl/entity_system.hpp`)**: резолвит `pGameEntitySystem` и `pLocalPlayerController` через `sdk::find_rel32` (с fallback на `offsets.hpp`), добавлены `setup()`, `get_local_player()`, `get_local_pawn()`, `get_entity_by_index<T>()`, `get_entity_by_handle<T>()` при сохранении обратной совместимости с `CGameEntitySystem`.
- **Исправления `sdk/runtime.hpp`**:
  - Исправлен memory layout `CUtlVector<T>` (`size` на `+0x0`, `data_ptr` на `+0x8`, `sizeof == 0x18`, подтверждено `static_assert`) и `CNetworkUtlVectorBase<T>`.
  - `SchemaManager::init()` / `setup()` теперь использует проверенный обход `CSchemaSystemTypeScope::p_declared_classes` (`+0x470`/`+0x478`) с fallback на `UtlTsHash` (`+0x560`), добавлены `get_offset() -> std::optional<std::ptrdiff_t>`, `sdk::fnv1a::hash`, `RepeatedPtrField<T>`, операторы `Vector`/`QAngle`, `PAD(size)` и опциональный `sdk::set_logger(...)`.
- **Новые паттерны в базе (`src/patterns/database.rs`)**:
  - `gameoverlayrenderer64.dll`: `DXGISwapChain_Present`, `DXGISwapChain_ResizeBuffers`, `DXGICreateSwapChain`
  - `inputsystem.dll`: `RelativeMouseMode`
  - `client.dll`: `MouseInput`

## v3.0.0 — 2026-12-04

### Изменения публичного контракта (Breaking by default, сохранена совместимость через флаги)
- **Новый формат вывода по умолчанию (`--format sdk`, каталог `sdk/`)**:
  - Вместо `include/` с JSON-каталогами и плоскими заголовками `schemas/<module>_dll.hpp` дампер по умолчанию генерирует готовый header-only C++20 SDK напрямую из разобранной модели в памяти (`SdkModel`):
    - `sdk/sdk.hpp` (единый umbrella-заголовок, подключающий модули, интерфейсы, `offsets.hpp`, `patterns.hpp`, `buttons.hpp`, `convars.hpp`, `protobufs.hpp`, `engine/*.h`, `impl/entity_system.hpp`);
    - `sdk/runtime.hpp` (статичный файл на базе `macros_base.hpp` с `SCHEMA_IN`, подключаемым `sdk::SchemaManager` + `validate()`, `sdk::find()`, `sdk::vfunc()`, `CHandle`, `CUtlVector`, базовыми типами);
    - `sdk/<module>/module.hpp`, `sdk/<module>/enums.hpp`, `sdk/<module>/<ClassName>.hpp` в отдельных `namespace sdk::<module>` без глобальной потери одноимённых классов между `client.dll` и `server.dll`;
    - минимальный `sdk/manifest.json` с `sdk_counts` и `build_report`.
  - **JSON-каталоги больше не пишутся по умолчанию в корень вывода**:
    - Внутреннее состояние для self-healing и `checks.rs` (`patterns.json`, `weapons.json`, `status.json`) всегда пишется в `<out>/.state/`. Флаг `--previous` по умолчанию указывает на `<out>/.state` (с fallback на `<previous>/patterns/patterns.json`).
    - Для обратной совместимости с `cs2-sdk.com`, `discord-bot` и `tools/verify/heal.py` добавлены флаги `--legacy-json` (пишет полный прежний контракт `patterns/patterns.json`, `offsets/offsets.json`, `schemas/*.hpp`, `schemas/schemas.json` и каталоги в `--legacy-output include`) и `--format legacy`.
- **Новые макросы и правила генерации**:
  - Аксессоры генерируются через `SCHEMA_IN(module, class, field, name, ...)` с `__VA_ARGS__` (без вспомогательных `using`-алиасов) и кэшем `SchemaManager` по `(module, class, field)`.
  - Нераспознанные типы по значению и `bitfield:N` не получают типизированный `SCHEMA_IN` — вместо этого эмитится `void* <name>_ptr()` + комментарий. `std::uintptr_t` используется только для указателей на нераспознанный тип.
  - Стабильность имён аксессоров поддерживается через `names.lock.toml` (`--names-lock`) и ручные переопределения `overrides.toml` (`--overrides`).
  - Методы эмитятся только при наличии явных `ret`/`args` (`methods.toml` или явные поля на `Pattern`); сырые Hex-Rays прототипы не используются как источник типов. Индекс виртуальных методов вычисляется динамически при дампе через `VTableMap` / RVA привязанной сигнатуры.
- **Улучшения чтения схемы (`src/analysis/schemas.rs`)**:
  - Сохраняются пробелы в строках типов, буфер увеличен до 512 байт (256 для имён).
  - Исправлен `Enum::size` (хранит реальный байтовый размер вместо `enumerator_count`), значения enumerator'ов читаются по размеру со знаком, enum'ы с нестандартным `alignment` логируются с fallback вместо молчаливого пропуска.
  - Читаются `base_class_count`, `parent_module` и `global_scope` (`!GlobalTypes`).
  - Добавлена диагностическая стадия `--diagnose-schemas` (и `GET /diagnose-schemas` в `src/bin/live.rs`).
- **Режим `--layout`**:
  - Задокументированная заглушка: текущий `SchemaType` не читает байтовые размеры типов полей из памяти игры, поэтому генерация `struct` с padding и `static_assert(sizeof(T) == k_size)` отклоняется с явным пояснением.
