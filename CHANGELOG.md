# Changelog

Все заметные изменения публичного контракта и архитектуры `cs2-sdk` фиксируются здесь.

## Unreleased (ветка `sdk-rewrite`)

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
