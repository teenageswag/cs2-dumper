# План переработки `cs2-sdk` в прямой генератор C++ SDK (обновлённый)

Документ подготовлен на фазе 2 (с учётом правок пользователя) на основе [docs/ANALYSIS.md](ANALYSIS.md).

---

## 1. Новая внутренняя модель данных (`src/sdk/model.rs`)

Модель строится **один раз** в памяти после завершения стадий чтения схемы (`analysis::schemas`), интерфейсов/vtable (`analysis::interfaces`, `analysis::vtables`), сканирования сигнатур (`patterns::scan_all`) и восстановления имён слотов (`analysis::recover_names` — после stage 3), и передаётся напрямую во все эмиттеры без промежуточного JSON.

- `SdkModel`: `build_number`, `modules: BTreeMap<String, Module>`, `interfaces: Vec<SdkInterface>`, `report: BuildReport`.
- `Module`: `raw_name` (например `"client.dll"`), `ns_name` (`"client"`), `classes: Vec<Class>` (в топологическом порядке), `enums: Vec<Enum>` (отсортированы по `cpp_name`).
- `Class`: `raw_name`, `cpp_name`, `module_raw`, `module_ns`, `size: u32`, `alignment: u8`, `base: Option<BaseClassRef>`, `fields: Vec<Field>`, `methods: Vec<Method>`, `metadata: Vec<String>`.
- `Field`: `raw_name`, `accessor_name`, `ty: TypeExpr`, `raw_type: String`, `offset: u32`, `metadata: Vec<String>`.
- `Enum`: `raw_name`, `cpp_name`, `module_ns`, `underlying: EnumUnderlying`, `members: Vec<EnumMember>`.
- `Method`: `name`, `ret`, `args: Vec<MethodArg>`, `kind: MethodKind` (`Pattern { module, pattern, rel32, extra_off }` | `Virtual { index }`), `source`.
- `BuildReport`: `skipped_methods`, `unresolved_bases`, `shadowed_fields_diff_offset`, `out_of_bounds_fields` (проверка `field.offset < class.size` для каждого поля), `warnings`.

---

## 2. Парсер типов (`src/sdk/type_parser.rs`) и правила эмита

Дерево `TypeExpr`: `Primitive(&'static str)`, `Named(String)`, `IntLiteral(i64)`, `Pointer(Box<TypeExpr>)`, `Array { elem, len }`, `Template { name, args }`, `Unresolved(String)`.

- Таблица примитивов: `bool`, `char`, `int8`/`uint8`..`int64`/`uint64` → `std::int*_t`/`std::uint*_t`, `float32` → `float`, `float64` → `double`, `void`, `intptr_t`/`uintptr_t`/`size_t`.
- **Никаких `FixedArray` и никаких `#include` элементов массивов**: массивы `T[N]` эмитятся как `std::array<T, N>` (многомерные — вложенными `std::array`), а для всех схемных классов-полей достаточно forward declaration. `#include` класса генерируется **только для базового класса** (и `enums.hpp` для enum'ов).
- **Нераспознанные типы по значению и `bitfield:N`** НЕ получают типизированный `SCHEMA_IN` — вместо этого эмитится:
  ```cpp
  // unresolved: <raw_type>
  void* <name>_ptr() {
      static const auto offset = SchemaManager::require_offset("<module>", "<class>", "<field>");
      return reinterpret_cast<void*>(reinterpret_cast<std::uintptr_t>(this) + offset);
  }
  ```
- **`std::uintptr_t` используется только для указателей на нераспознанный тип** (например `UnknownType*` → `SCHEMA_IN(..., std::uintptr_t) /* unresolved: UnknownType* */`).

---

## 3. Макрос `SCHEMA_IN`, `runtime.hpp` и подключаемый `SchemaManager`

- `src/sdk/runtime.hpp` строится на базе проверенного `src/output/macros_base.hpp` (все Source 2 базовые типы, `CHandle<T>`, `CUtlVector<T>`, математические типы) + `sdk::find()`, `sdk::vfunc()` и подключаемый `SchemaManager`.
- Макрос `SCHEMA_IN` всегда несёт имя модуля и принимает тип через `__VA_ARGS__` (никаких `using`-алиасов для типов с запятыми):
  ```cpp
  #define SCHEMA_IN(module_name, class_name, field_name, var_name, ...) \
  __VA_ARGS__& var_name() { \
      static const auto offset = ::sdk::SchemaManager::require_offset(module_name, class_name, field_name); \
      return *reinterpret_cast<__VA_ARGS__*>(reinterpret_cast<std::uintptr_t>(this) + offset); \
  }
  ```
- `SchemaManager`:
  - Кэш по ключу `(module, class, field)`.
  - Подключаемый провайдер (`SchemaManager::set_provider(...)` / `#ifndef SDK_CUSTOM_SCHEMA_MANAGER`) плюс встроенная `inline` реализация через `SchemaSystem_001` (`find_type_scope_for_module`).
  - `SchemaManager::validate()` при старте (проверяет инициализацию и валидирует зарегистрированные поля, возвращает `bool`).

---

## 4. Правила генерации, именования, методов и базы

1. **Имена аксессоров и стабильность (`src/sdk/naming.rs`)**:
   - Приоритет: `overrides.toml` → `names.lock.toml` → автогенерация (срез `m_`, срез венгерского префикса перед заглавной/`_`, `snake_case`, без `get_` для `is_`/`has_`).
   - При коллизии нового поля с уже закреплённым в `names.lock.toml` сохраняется старое имя, новое получает `get_<raw_field>`. При коллизии двух новых полей оба получают `get_<raw_field>`.
   - `names.lock.toml` хранит все выданные имена в детерминированном порядке.
2. **Удаление унаследованных полей**:
   - Поле исключается из наследника **только если у предка совпали и `raw_name`, и `offset`**. Если `raw_name` совпало, но `offset` отличается — поле остаётся + предупреждение в `BuildReport`.
3. **Разрешение базовых классов и диагностика**:
   - Диагностическая стадия (`--diagnose-schemas` в `cs2-sdk` и `GET /diagnose-schemas` в `src/bin/live.rs`) печатает все `type_scopes`, содержимое `global_scope` (`!GlobalTypes`) и сырые поля `base_classes` (`has_base_class`, `parent_name`, `parent_module`).
   - До получения результатов диагностики база разрешается **только внутри того же модуля, из `global_scope` (`!GlobalTypes`) или по явно прочитанному `parent_module`**. Никаких эвристических приоритетов между модулями; если база не найдена — `base = None` + `log::warn!` + запись в `BuildReport`.
4. **Методы (`src/sdk/methods.rs`)**:
   - Эмитятся **только методы с явными `ret`/`args`** (из `methods.toml` или явных аннотаций в `src/patterns/database.rs`). Сырые Hex-Rays прототипы не используются как источник типов.
   - Виртуальные методы не хранят хардкодный индекс: индекс слота vtable вычисляется при дампе по привязанной сигнатуре через `VTableMap` / `recover_names` (совпадение RVA слота vtable с RVA найденного `PatternHit`). Если паттерн или слот не найдены — метод не эмитится, а логируется в `BuildReport::skipped_methods`.
5. **Правки в `src/analysis/schemas.rs`**:
   - Не удалять пробелы в строке типа и увеличить буфер чтения до 512 байт (256 для имён).
   - Исправить `Enum::size` (хранить реальный байтовый размер `binding.size` отдельно от `enumerator_count`), читать значения enumerator'ов по размеру со знаком (`i8`/`i16`/`i32`/`i64`), не отбрасывать молча enum'ы с нестандартным `alignment`.
   - Читать `base_class_count` (`has_base_class`) и `parent_module`, а также обходить `type_scope.global_scope` (`!GlobalTypes`).
   - При ошибке чтения одного поля не терять весь класс — логировать и пропускать только сбойное поле.

---

## 5. Выходное дерево `sdk/`, внутреннее состояние `.state/` и совместимость

- **Внутреннее состояние `<out>/.state/`**:
  - `patterns.json` и данные для `checks.rs` (`weapons.json`) пишутся **всегда** в `<out>/.state/`.
  - `--previous` по умолчанию указывает на `<out>/.state` (с fallback на `<previous>/patterns/patterns.json` для старых дампов).
- **Дерево `sdk/`**:
  ```text
  sdk/
    sdk.hpp                 // umbrella: runtime.hpp + <module>/module.hpp + доп. заголовки
    runtime.hpp             // статичный файл на базе macros_base.hpp
    interfaces.hpp          // интерфейсы (vtable-классы)
    offsets.hpp             // глобальные RVA
    patterns.hpp            // IDA-паттерны
    buttons.hpp             // (если сдамплены)
    convars.hpp             // (если сдамплены)
    protobufs.hpp           // (если сдамплены)
    engine/*.h              // структуры движка
    impl/entity_system.hpp  // хелперы CGameEntitySystem
    manifest.json           // минимальный манифест + BuildReport
    .state/                 // внутреннее состояние для self-healing и checks.rs
    <module>/
      module.hpp
      enums.hpp
      <ClassName>.hpp
  ```
- **Обратная совместимость**:
  - Флаг `--legacy-json` (и `--format legacy`) сохраняет генерацию старых JSON/заголовков в `include/` для `cs2-sdk.com`, `discord-bot` и `tools/verify/heal.py`.
  - Флаг `--layout` — задокументированная заглушка (схема не отдаёт размеры типов полей из `SchemaType`).
  - Все изменения контракта фиксируются в `CHANGELOG.md`.

---

## 6. Этапы реализации и список файлов

- **3.1**: `Cargo.toml` (`toml = "0.8"`), `src/lib.rs`, `src/sdk/type_parser.rs`, `src/sdk/naming.rs` (включая `overrides.toml` и `names.lock.toml`).
- **3.2**: правки `src/analysis/schemas.rs` и `src/source2/schema_system/` + диагностическая стадия (`--diagnose-schemas` и `/diagnose-schemas` в `src/bin/live.rs`).
- **3.3**: `src/sdk/model.rs`, `src/sdk/methods.rs`, расширение `Pattern` / `PatternHit` в `src/patterns/mod.rs` и `database.rs`, `src/sdk/builder.rs` (включая проверку `offset < k_size`, наследование, vfunc-резолв по vtable RVA).
- **3.4**: `src/sdk/runtime.hpp` (на базе `macros_base.hpp` + `SCHEMA_IN` + подключаемый `SchemaManager` + `validate()`) и `src/sdk/emitter.rs` + `src/sdk/mod.rs`.
- **3.5**: интеграция в `src/main.rs` (стадия `sdk` после stage 3, `.state/`, доп. заголовки в `sdk/` и `sdk.hpp`, `--legacy-json`, `--layout`, `--diagnose-schemas`) + `CHANGELOG.md`.
- **4**: фикстуры (в т.ч. тест на одноимённые `client`/`server` классы с разными `module` в `SCHEMA_IN`), unit-тесты, golden-тесты (`tests/golden/`), `clang++ -fsyntax-only -std=c++20`, `cargo build --release`, `cargo clippy`, `cargo test`.
