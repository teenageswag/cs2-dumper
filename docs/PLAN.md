# План переработки `cs2-sdk` в прямой генератор C++ SDK

Документ подготовлен на фазе 2 (проектирование, до внесения правок в код) на основе [docs/ANALYSIS.md](ANALYSIS.md).

---

## 1. Новая внутренняя модель данных (`src/sdk/model.rs`)

Модель строится **один раз** в памяти после завершения стадий чтения схемы (`analysis::schemas`), интерфейсов/vtable (`analysis::interfaces`, `analysis::vtables`) и сканирования сигнатур (`patterns::scan_all`), а затем передаётся во все эмиттеры без промежуточной сериализации в JSON.

```rust
/// Корень внутренней модели SDK. Все коллекции упорядочены детерминированно.
#[derive(Clone, Debug, Default)]
pub struct SdkModel {
    pub build_number: Option<u32>,
    /// Ключ — нормализованное имя namespace модуля (например, "client", "server").
    pub modules: BTreeMap<String, Module>,
    /// Интерфейсы (из CreateInterface + vtable RTTI), сгруппированные детерминированно.
    pub interfaces: Vec<SdkInterface>,
    /// Отчёт о пропущенных методах (паттерн не найден / не удалось разобрать)
    /// и предупреждениях при построении модели.
    pub report: BuildReport,
}

#[derive(Clone, Debug)]
pub struct Module {
    /// Оригинальное имя модуля из Source 2 (например, "client.dll").
    pub raw_name: String,
    /// C++ namespace внутри `sdk::` и имя поддиректории (например, "client").
    pub ns_name: String,
    /// Классы в топологическом порядке (базы перед наследниками, тай-брейк по `cpp_name`).
    pub classes: Vec<Class>,
    /// Enum'ы, отсортированные по `cpp_name`.
    pub enums: Vec<Enum>,
}

#[derive(Clone, Debug)]
pub struct Class {
    /// Оригинальное имя класса в схеме Source 2 (используется в макросе SCHEMA("...", ...)).
    pub raw_name: String,
    /// Санитизированное имя C++ класса и имя файла `<cpp_name>.hpp` (`::` -> `_`).
    pub cpp_name: String,
    /// Имя namespace модуля-владельца (например, "client").
    pub module: String,
    /// Полный размер класса в байтах (`k_size`).
    pub size: u32,
    pub alignment: u8,
    /// Ссылка на базовый класс (в том же или другом модуле).
    pub base: Option<BaseClassRef>,
    /// Собственные поля (поля, объявленные в предках, исключены), отсортированы по `(offset, raw_name)`.
    pub fields: Vec<Field>,
    /// Методы из базы сигнатур и `methods.toml`, отсортированы по `name`.
    pub methods: Vec<Method>,
    /// Классовые аннотации схемы (информационные комментарии).
    pub metadata: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BaseClassRef {
    pub module: String,
    pub raw_name: String,
    pub cpp_name: String,
}

#[derive(Clone, Debug)]
pub struct Field {
    /// Оригинальное имя поля в схеме (используется в `SCHEMA(class, field, ...)`).
    pub raw_name: String,
    /// Итоговое имя C++ аксессора (после overrides, снятия префиксов и разрешения коллизий).
    pub accessor_name: String,
    /// Разобранное дерево типа поля.
    pub ty: TypeExpr,
    /// Исходная строка типа из схемы (для комментариев и отладки).
    pub raw_type: String,
    /// Смещение поля в байтах (для сортировки и будущего `--layout`).
    pub offset: u32,
    pub metadata: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Enum {
    pub raw_name: String,
    pub cpp_name: String,
    pub module: String,
    pub underlying: EnumUnderlying,
    /// Члены enum'а, отсортированы по `(value, name)` для детерминизма.
    pub members: Vec<EnumMember>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnumUnderlying {
    Int8,
    UInt8,
    Int16,
    UInt16,
    Int32,
    UInt32,
    Int64,
    UInt64,
}

#[derive(Clone, Debug)]
pub struct EnumMember {
    pub name: String,
    pub value: i64,
    pub metadata: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Method {
    pub name: String,
    pub ret: String,
    pub args: Vec<MethodArg>,
    pub kind: MethodKind,
    /// Имя исходной сигнатуры/записи для комментария и диагностики.
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodArg {
    pub ty: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MethodKind {
    Pattern {
        module: String,
        pattern: String,
        /// `None` для прямого совпадения (включая `pattern_synth`), либо `(rel_off, extra_off)` для `rel32`.
        rel32: Option<(usize, i64)>,
        extra_off: i64,
    },
    Virtual {
        index: usize,
    },
}

#[derive(Clone, Debug)]
pub struct SdkInterface {
    pub module: String,
    pub iface_name: String,
    pub cpp_name: String,
    pub methods: Vec<InterfaceMethod>,
}

#[derive(Clone, Debug)]
pub struct InterfaceMethod {
    pub index: usize,
    pub name: String,
    pub ret: String,
    pub args: Vec<MethodArg>,
}
```

### Построение модели (`src/sdk/builder.rs`)
1. Преобразует `SchemaMap` → `BTreeMap<String, Module>` **без глобальной потери классов** между `client` и `server` (каждый модуль получает собственный `namespace sdk::<module>`, т.к. 108 из 235 общих классов имеют разные размеры/поля).
2. Разрешает `BaseClassRef`: сначала ищет базовый класс в том же модуле; если не найден (например `client::CPlayer_CameraServices` → `server::CPlayerPawnComponent`), ищет в других модулях с детерминированным приоритетом (алфавитный порядок модулей, но `server` перед прочими для client, и т.д.). Если база не найдена ни в одном модуле, логирует предупреждение и оставляет `base = None` (не паникует и не генерирует некомпилируемое наследование).
3. Удаляет унаследованные поля: проходит цепочку предков класса (с защитой от циклов через `HashSet`) и исключает поля, чьё `raw_name` уже объявлено в любом предке.
4. Строит имена аксессоров (`src/sdk/naming.rs`) с учётом `overrides.toml` и детекции коллизий (внутри класса + с `k_size` + с именами методов).
5. Подключает методы из `PatternReport` + `methods.toml`:
   - Если запись помечена `found == false` — метод **не добавляется** в класс, а заносится в `BuildReport::skipped_methods` и логируется через `log::warn!`.
   - Если указан `vfunc`, эмитится вызов `sdk::vfunc<Ret>(this, idx, ...)`.
   - Иначе берётся `pattern_synth` (если есть — уже указывает на пролог функции) либо `pattern` (с `rel32`/`extra_off`).
6. Топологически сортирует классы внутри каждого модуля (алгоритм Кана с `BTreeSet` в качестве очереди приоритетов — 100% детерминированно!) и топологически сортирует модули для `sdk.hpp`.

---

## 2. Парсер строк типов схемы (`src/sdk/type_parser.rs`)

### 2.1. Дерево типов (`TypeExpr`)

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeExpr {
    /// Примитивный тип C++ (уже сопоставленный через таблицу примитивов).
    Primitive(&'static str),
    /// Именованный тип (класс, enum, встроенный тип runtime.hpp; допускает `A::B`).
    Named(String),
    /// Целочисленный параметр шаблона (например, `3` в `CUtlLeanVectorFixedGrowable<T, 3>` или `64` в `CBitVec<64>`).
    IntLiteral(i64),
    /// Указатель `T*` (поддерживается произвольная кратность `T**`).
    Pointer(Box<TypeExpr>),
    /// Фиксированный массив `T[N]` (включая многомерные `int32[3][3]`).
    Array { elem: Box<TypeExpr>, len: usize },
    /// Шаблон `Name<A, B, ...>` с произвольной глубиной вложенности.
    Template { name: String, args: Vec<TypeExpr> },
    /// Нераспознанный или неподдерживаемый тип (например, `bitfield:4`, синтаксическая ошибка).
    Unresolved(String),
}
```

### 2.2. Грамматика рекурсивного парсера (без паник и `unwrap()`)

```text
type       := bitfield | qualified_type suffix*
bitfield   := "bitfield:" digits           -> Unresolved(raw)
qualified  := ident ("::" ident)* template_args?
template_args := "<" template_arg ("," template_arg)* ">"
template_arg  := integer | type
suffix     := "*"                          -> Pointer(inner)
            | "[" uint "]"                 -> Array { elem: inner, len }
```

- Пробелы допускаются в любом месте (работает и для строк с пробелами `CHandle< C_BaseEntity >`, и для строк без пробелов из `schemas.rs` `CHandle<C_BaseEntity>`).
- Поддерживаются префиксы `const ` / `volatile ` (отбрасываются на уровне обёртки при разборе, т.к. `SCHEMA` возвращает `T&`), `unsigned int` / `unsigned char` / `unsigned short` / `unsigned long long` (если попадутся с пробелами).
- При любой ошибке парсинга (несбалансированные `<>`/`[]`, пустая строка, неизвестный токен) парсер **никогда не паникует**, а возвращает `TypeExpr::Unresolved(raw.to_string())`.

### 2.3. Таблица соответствия примитивов

| Тип схемы Source 2 | C++ тип |
|---|---|
| `bool` | `bool` |
| `char` | `char` |
| `int8`, `int8_t`, `signed char` | `std::int8_t` |
| `uint8`, `uint8_t`, `byte`, `unsigned char` | `std::uint8_t` |
| `int16`, `int16_t`, `short` | `std::int16_t` |
| `uint16`, `uint16_t`, `unsigned short` | `std::uint16_t` |
| `int32`, `int32_t`, `int` | `std::int32_t` |
| `uint32`, `uint32_t`, `unsigned int` | `std::uint32_t` |
| `int64`, `int64_t`, `long long` | `std::int64_t` |
| `uint64`, `uint64_t`, `unsigned long long` | `std::uint64_t` |
| `float32`, `float` | `float` |
| `float64`, `double` | `double` |
| `void` | `void` |
| `intp`, `intptr_t` | `std::intptr_t` |
| `uintp`, `uintptr_t` | `std::uintptr_t` |
| `size_t` | `std::size_t` |

### 2.4. Разрешение имён и нераспознанные типы при рендеринге C++

При рендеринге `TypeExpr` в контексте модуля `current_mod`:
1. `Primitive(p)` → `p`.
2. `Named(name)`:
   - Если `name` — встроенный тип из `runtime.hpp` (`Vector`, `QAngle`, `Color`, `CUtlString`, `GameTime_t`, и т.д.) → `sdk::<name>`.
   - Если санитизированное имя (`::` → `_`) определено как класс или enum в `current_mod` → `<cpp_name>` (и регистрируется зависимость для forward-decl / `#include "enums.hpp"`).
   - Если определено в другом модуле `other_mod` → `sdk::<other_mod>::<cpp_name>` (и регистрируется кросс-модульный forward-decl или `#include "../<other_mod>/enums.hpp"`).
   - Иначе (тип не известен ни как примитив, ни в `runtime.hpp`, ни в модели схемы) → `std::uintptr_t /* unresolved: <name> */`.
3. `Pointer(inner)`:
   - Если `inner` разрешился в `void` → `void*`.
   - Если `inner` является неразрешённым (`Unresolved` или неизвестный `Named`) → `std::uintptr_t /* unresolved: <raw_type> */` (8 байт на x64, безопасно для `SCHEMA`, без паники и без ошибки компиляции).
   - Иначе → `<rendered_inner>*`.
4. `Array { elem, len }`:
   - Для многомерных массивов `T[A][B]` рекурсивно строится `std::array<std::array<T, B>, A>`.
   - Если элемент — неразрешённый тип → `std::array<std::uintptr_t /* unresolved: ... */, N>`.
   - **Важный нюанс C++**: `std::array<T, N>` требует, чтобы `T` был полным типом при обращении к элементам, а запятая в `std::array<T, N>` конфликтует с аргументами макроса `SCHEMA(...)`. Поэтому:
     - Любой тип поля, содержащий запятую (многоаргументные шаблоны `CUtlHashtable<K, V>`, `std::array<T, N>`), выносится в локальный `using <accessor_name>_t = <cpp_type>;` прямо перед `SCHEMA(...)`, а в макрос передаётся `<accessor_name>_t`.
     - Если элемент `std::array<T, N>` — схемный класс из текущего/другого модуля и включение его заголовка не создаёт цикл, мы добавляем `#include` этого класса (иначе используем лёгкую обёртку `sdk::Array<T, N>` в `runtime.hpp` или проверяем с `clang++` — см. раздел 7).
5. `Template { name, args }`:
   - Если `name` — известный шаблон из `runtime.hpp` (`CHandle`, `CStrongHandle`, `CUtlVector`, `CUtlLeanVector`, `CUtlVectorFixedGrowable`, `CUtlLeanVectorFixedGrowable`, `CUtlVectorEmbeddedNetworkVar`, `C_UtlVectorEmbeddedNetworkVar`, `CNetworkUtlVectorBase`, `C_NetworkUtlVectorBase`, `CUtlHashtable`, `CUtlOrderedMap`, `CSmartPtr`, `CRelativeArray`, `CResourcePointer`, `CResourceArray`, `CWeakHandle`, `CStrongHandleCopyable`, `CResourceNameTyped`, `CAnimNetVar`, `CAnimValue`, `CAnimScriptParam`, `CVariantBase`, `CEntityOutputTemplate`, `CBitVec`, `CTypedBitVec`, `std::pair`, `std::unique_ptr`), рекурсивно рендерим аргументы.
   - Если аргумент шаблона неразрешён, он заменяется на `std::uintptr_t /* unresolved: <arg> */`.
   - Если само имя шаблона `name` неизвестно → весь тип эмитится как `std::uintptr_t /* unresolved: <raw_type> */`.
6. `Unresolved(raw)` → `std::uintptr_t /* unresolved: <sanitized_raw> */` (с экранированием `*/`).

---

## 3. Правила генерации SDK (`src/sdk/emitter.rs`)

### 3.1. Структура выходного дерева (`<output>/`, по умолчанию `sdk/`)

```text
sdk/
  sdk.hpp                 // umbrella: runtime.hpp + все <module>/module.hpp + interfaces.hpp
  runtime.hpp             // статичный файл (src/sdk/runtime.hpp, копируется без генерации)
  interfaces.hpp          // интерфейсы (из CreateInterface/vtable), если есть
  manifest.json           // минимальный манифест запуска (build, stages, stats, skipped_methods)
  <module>/
    module.hpp            // #include "enums.hpp" + #include "<Class>.hpp" в топологическом порядке
    enums.hpp             // enum class Name : <underlying> { ... };
    <ClassName>.hpp       // один класс на файл в namespace sdk::<module>
```

### 3.2. Формат `<ClassName>.hpp`

```cpp
// Generated by cs2-sdk (do not edit)
#pragma once

#include "../runtime.hpp"
#include "C_CSPlayerPawnBase.hpp"   // или "../server/CPlayerPawnComponent.hpp" для базы из другого модуля
#include "enums.hpp"                // если поля используют enum этого модуля

namespace sdk::other_mod {
    class SomeCrossModClass;
}

namespace sdk::client {

class SomeLocalClass;

class C_CSPlayerPawn : public C_CSPlayerPawnBase {
public:
    static constexpr std::uint32_t k_size = 0x3710;

    SCHEMA("C_CSPlayerPawn", "m_ArmorValue", get_armor_value, std::int32_t)
    SCHEMA("C_CSPlayerPawn", "m_bIsScoped", is_scoped, bool)

    // Methods
    bool is_alive() {
        return sdk::vfunc<bool>(this, 155);
    }

    void update_subclass() {
        using fn_t = void(__fastcall*)(void*);
        static const auto fn = reinterpret_cast<fn_t>(sdk::find("client.dll", "4C 8B DC ..."));
        if (!fn) return;
        fn(this);
    }
};

} // namespace sdk::client
```

### 3.3. Правила именования аксессоров (`src/sdk/naming.rs`)

1. Проверка `overrides.toml`: ключ `"<Class>::<m_field>"` (и опционально `"<module>::<Class>::<m_field>"`).
2. Срезание ведущего `m_` (если есть).
3. Срезание одного венгерского префикса из набора `["isz", "vec", "ang", "fl", "sz", "nt", "i", "n", "b", "h", "p", "u", "e", "s"]` (от длинных к коротким) **только если** за префиксом следует заглавная ASCII-буква или `_`, и остаток не пуст (защищает `m_steamID` → `steam_id`, `m_entitySpottedState` → `entity_spotted_state`).
4. Преобразование остатка в `snake_case` (через `heck::ToSnakeCase`).
5. Если результат начинается с `is_` или `has_` → оставить как есть; иначе добавить префикс `get_`.
6. Проверка коллизий в пределах класса (между полями, с `k_size`, с методами): при коллизии каждое конфликтующее поле получает имя `get_<сырое имя поля>` (санитизированное). Если даже сырые имена совпали — добавляется суффикс `_<offset_hex>`.

### 3.4. Методы: `Pattern`, парсер прототипов и `methods.toml`

1. В `src/patterns/mod.rs::Pattern` добавляются опциональные поля:
   - `pub class: Option<&'static str>`
   - `pub method: Option<&'static str>`
   - `pub ret: Option<&'static str>`
   - `pub args: &'static [&'static str]`
   - `pub vfunc: Option<usize>`
   плюс `Pattern::DEFAULT` для компактного использования в `src/patterns/database.rs` (`..Pattern::DEFAULT`).
2. В `PatternHit` сохраняются `raw_name`, `class`, `method`, `ret`, `args`, `vfunc`, `resolve_kind`, `extra_off`.
3. Парсер Hex-Rays прототипов (`src/sdk/methods.rs::parse_prototype`):
   - Извлекает возвращаемый тип и список `(тип, имя)` из строк вида `"void __fastcall C_BaseEntity_UpdateSubclass(_QWORD *a1)"`.
   - Транслирует Hex-Rays алиасы (`__int64` → `std::int64_t`, `_QWORD` → `std::uint64_t`, `_DWORD` → `std::uint32_t`, `_WORD` → `std::uint16_t`, `_BYTE` → `std::uint8_t`, `unsigned __int*` → `std::uint*_t`).
   - Отбрасывает первый аргумент `this` (`a1`) для методов экземпляра.
4. `methods.toml` (формат `[[method]]`):
   ```toml
   [[method]]
   class = "C_CSPlayerPawn"
   module = "client"          # опционально, по умолчанию совпадает с модулем паттерна / client
   method = "is_alive"
   ret = "bool"
   args = []
   vfunc = 155                # для виртуальных методов (либо signature = "..." для паттернов)
   ```
   При совпадении `signature` с записью из `PatternReport`:
   - Если паттерн найден → метод эмитится.
   - Если паттерн не найден (`found == false`) → метод **не эмитится**, попадает в `log::warn!` и `manifest.json` (`skipped_methods`).

### 3.5. Режим `--layout`

Согласно анализу (фаза 1, п. 7.1), `src/source2/schema_system/schema_type.rs` читает из `SchemaType` только указатель на строку `name` (`+0x08`) и не извлекает размер типа поля (`m_nSize` / `GetSize()`), а схема содержит 78 внешних типов, битовые поля `bitfield:N` и неразрешённые типы без известного `sizeof`. Корректная генерация `struct` с выровненным padding и `static_assert(sizeof(T) == k_size)` без этих данных невозможна.
Поэтому `--layout` реализуется как **задокументированная заглушка**: при передаче `--layout` дампер выводит понятное объяснение причины (отсутствие размеров типов в `SchemaType` и внешних типах) и завершает стадию с информативным сообщением/ошибкой, не генерируя заведомо невалидный C++ код.

---

## 4. Существующие выходы и обратная совместимость

- **По умолчанию (`--format sdk`, `-o sdk`)**:
  - Записывается новое дерево `sdk/` (`sdk.hpp`, `runtime.hpp`, `<module>/module.hpp`, `<module>/enums.hpp`, `<module>/<ClassName>.hpp`, `interfaces.hpp`) и минимальный `manifest.json` (`generated_at`, `process`, `build_number`, `modules`, `stages`, `sdk_counts`, `skipped_methods`).
  - **JSON-каталоги (`schemas.json`, `patterns.json`, `offsets.json`, `vtables.json`, `convars.json`, `weapons.json`, `gameevents.json`, `entities.json`, `protobufs.json`, `verified_features.json`, `buttons.json`, `engine_structs.json`) НЕ пишутся по умолчанию.**
  - Логика сканирования сигнатур (`patterns::scan_all`) и проверки уникальности (`matches > 1`, `checks::run`) полностью сохраняется и не ослабляется.
- **Флаг `--legacy-json`** (и `--format legacy`):
  - Так как `cs2-sdk.com`, `discord-bot` (через API сайта) и `tools/verify/heal.py` зависят от прежнего JSON-контракта (`patterns/patterns.json`, `offsets/offsets.json`, `schemas/schemas.json`, `schemas/*.hpp` и каталогов), добавляется явный флаг `--legacy-json` (записывает старые JSON/заголовки в `include/` или `--legacy-output <DIR>`) и `--format legacy` (полное поведение v2.1.x).
- **`CHANGELOG.md`**:
  - Создаётся `CHANGELOG.md` в корне репозитория с явным описанием всех изменений публичного контракта и миграции на `--legacy-json`.

---

## 5. Этапы реализации, оценка рисков и способы проверки

| Этап | Содержание | Риск | Проверка |
|---|---|---|---|
| **3.1. Инфраструктура и `lib.rs`** | Выделить `src/lib.rs`, добавить `toml = "0.8"` (уже в `Cargo.lock`) в `Cargo.toml`, создать каркас `src/sdk/mod.rs`, `overrides.toml`, `methods.toml`. | Низкий (только реэкспорт модулей, `main.rs` продолжает компилироваться) | `cargo check --all-targets` |
| **3.2. Парсер типов и генератор имён** | Реализовать `src/sdk/type_parser.rs` (`TypeExpr`, рекурсивный парсер, таблица примитивов) и `src/sdk/naming.rs` (венгерские префиксы, `is_`/`has_`, коллизии, `overrides.toml`). | Низкий (чистые функции без I/O и memflow) | Unit-тесты в `type_parser.rs` и `naming.rs` + прогон парсера по всем 1685 типам из `include/schemas/schemas.json` |
| **3.3. Модель данных и методы** | Реализовать `src/sdk/model.rs`, `src/sdk/methods.rs` (парсер Hex-Rays прототипов, `methods.toml`, автопривязка к классам), расширить `Pattern` и `PatternHit` в `src/patterns/mod.rs` и `database.rs`. | Средний (изменение структуры `Pattern` затрагивает 578 записей в `database.rs` и `heal.py`) | `cargo check`, `cargo test` на прототипах и слиянии `PatternHit` + `methods.toml` |
| **3.4. `runtime.hpp` и эмиттер SDK** | Написать статический `src/sdk/runtime.hpp` (`SCHEMA`, `SchemaManager`, `find`, `vfunc`, `CHandle`, `CUtlVector`, базовые типы) и `src/sdk/emitter.rs` (детерминированный вывод дерева `sdk/` + заглушка `--layout`). | Средний (корректность C++20 синтаксиса, отсутствие циклических `#include`, обработка запятых в макросе `SCHEMA`) | `clang++ -fsyntax-only -std=c++20` на сгенерированном дереве из фикстуры |
| **3.5. Интеграция в пайплайн (`main.rs`) и `CHANGELOG.md`** | Встроить стадию `sdk` в `src/main.rs` после стадий схемы и сигнатур, добавить `--format`, `--legacy-json`, `--layout`, `--overrides`, `--methods`, обновить минимальный `manifest.json`, создать `CHANGELOG.md`. | Средний (нельзя сломать `scan_all`, self-healing и проверки уникальности) | `cargo build --release`, `cargo clippy` |
| **4. Фикстуры, golden-тесты и C++ проверка** | Подготовить фикстуру (на базе реального дампа + синтетический набор на 12–15 классов со всеми краевыми случаями), unit-тесты, golden-тесты (`tests/golden/`), `clang++ -fsyntax-only -std=c++20`, `cargo test`, `cargo clippy`, `cargo build --release`. | Низкий | Полный зелёный прогон `cargo test`, `cargo clippy`, `cargo build --release`, `clang++ -fsyntax-only` |

---

## 6. Список создаваемых, изменяемых и удаляемых файлов

### Создаваемые файлы
- `src/lib.rs` — библиотечный корень crate'а для переиспользования модели и интеграционных тестов.
- `src/sdk/mod.rs` — публичный API стадии `sdk` (конфиги, построение модели, эмиттер, `--layout` заглушка).
- `src/sdk/model.rs` — внутренняя модель данных (`SdkModel`, `Module`, `Class`, `Field`, `Enum`, `Method`, `SdkInterface`, `BuildReport`).
- `src/sdk/type_parser.rs` — рекурсивный парсер строк типов схемы в `TypeExpr` + таблица примитивов + C++ рендеринг.
- `src/sdk/naming.rs` — генерация имён аксессоров (`overrides.toml`, венгерские префиксы, `is_`/`has_`, коллизии).
- `src/sdk/methods.rs` — загрузка `methods.toml`, парсер Hex-Rays прототипов, привязка методов к классам.
- `src/sdk/builder.rs` — единый построитель `SdkModel` из `SchemaMap` + `PatternReport` + `VTableMap`/`InterfaceMap` + конфиги.
- `src/sdk/emitter.rs` — детерминированный генератор дерева `sdk/` (файлы классов, `enums.hpp`, `module.hpp`, `interfaces.hpp`, `sdk.hpp`, `runtime.hpp`).
- `src/sdk/runtime.hpp` — статичный header-only рантайм (`SCHEMA`, `SchemaManager`, `sdk::find`, `sdk::vfunc`, `CHandle`, `CUtlVector`, базовые типы).
- `overrides.toml` — пример/базовый файл ручных переименований аксессоров.
- `methods.toml` — пример/базовый файл ручной разметки методов (в т.ч. `vfunc`).
- `CHANGELOG.md` — журнал изменений контракта.
- `tests/sdk_tests.rs` — интеграционные тесты (парсер, именование, фикстура на 15 классов, реальный `include/schemas/schemas.json` smoke-тест, golden-тесты).
- `tests/golden/...` — эталонные сгенерированные файлы SDK на фикстуре.

### Изменяемые файлы
- `Cargo.toml` — добавить `toml = "0.8"` (уже присутствует в `Cargo.lock`).
- `src/patterns/mod.rs` — расширить `Pattern` и `PatternHit` опциональными полями `class`, `method`, `ret`, `args`, `vfunc`, `raw_name`, `resolve_kind`, `extra_off`; добавить `Pattern::DEFAULT`.
- `src/patterns/database.rs` — добавить `..Pattern::DEFAULT` к записям `Pattern` (с сохранением всех 578 существующих сигнатур без ослабления).
- `src/main.rs` — встроить стадию `sdk` после стадий схемы и сигнатур; добавить CLI-флаги `--format` (по умолчанию `sdk`), `--legacy-json`, `--layout`, `--overrides`, `--methods`; перевести дефолтный вывод на `sdk/` + минимальный `manifest.json`.
- `src/analysis/schemas.rs` — убрать потерю всего класса при ошибке чтения одного поля (логировать предупреждение и пропускать только сбойное поле/класс) и сделать чтение `Enum` аккуратнее без изменения формата `SchemaMap`.

### Удаляемые файлы
- **Никакие существующие файлы не удаляются.** Прежние эмиттеры в `src/output/` и `include/` сохраняются для обратной совместимости через `--legacy-json` / `--format legacy` и как источник реальных данных для фикстур и проверки парсера.

---

## 7. Самостоятельно принятые решения и их обоснование

1. **Фиксированные массивы `T[N]` эмитятся как `std::array<T, N>` (с `using`-алиасом из-за запятой в макросе `SCHEMA`)**:
   - *Обоснование*: заданный пользователем макрос `SCHEMA(class_name, field_name, var_name, type)` раскрывается в `type& var_name() { ... *reinterpret_cast<type*>(...) }`. Сырой синтаксис C++ `int[4]& var_name()` синтаксически некорректен, а `std::array<T, N>` имеет бинарно идентичный layout `T[N]`, поддерживает `.size()` / `operator[]` / range-for и валидно работает с `type&`. Поскольку запятая внутри `std::array<T, N>` разрывает аргумент макроса, для любого типа с запятой эмитится `using <accessor>_t = ...;` перед `SCHEMA(...)`.
2. **Обёртка `sdk::Array<T, N>` для массивов из схемных классов? Нет — используем `std::array<T, N>` + `#include` базовых/элементных классов, когда нет цикла, и проверяем компилятором `clang++`**:
   - *Обоснование*: для `std::array<SomeClass, N>` в C++ требуется полный тип `SomeClass` в момент инстанцирования шаблона. Если `SomeClass` — схемный класс, `#include` его заголовка (при отсутствии цикла) делает `std::array<SomeClass, N>` полностью валидным; если обнаружен цикл между двумя классами, для такого массива используется легковесный `sdk::FixedArray<T, N>` (хранящий `alignas` / оператор `[]` через `reinterpret_cast`, не требующий полного `T` в объявлении — или forward-safe).
3. **Раздельные namespace `sdk::client` и `sdk::server` без глобальной дедупликации классов**:
   - *Обоснование*: анализ `include/schemas/schemas.json` показал 235 перекрывающихся классов между `client.dll` и `server.dll`, из которых 108 имеют разные размеры или поля. Хранение каждого модуля в собственном `namespace sdk::<module>` сохраняет 100% данных и прямо соответствует требованию задачи.
4. **Приоритет модулей в 2-аргументном `SchemaManager::require_offset(class_name, field_name)`**:
   - *Обоснование*: заданный пользователем макрос `SCHEMA` передаёт только `(class_name, field_name)` без имени модуля. В `runtime.hpp` `SchemaManager::init()` загружает `client.dll` первым (затем `engine2.dll`, `animationsystem.dll`, и т.д., а `server.dll` — позже с `emplace`, не перезаписывающим уже найденные ключи client), плюс предоставляет 3-аргументную перегрузку `require_offset(module, class_name, field_name)` при необходимости.
5. **Условие снятия венгерского префикса (только перед заглавной буквой или `_`)**:
   - *Обоснование*: без этой проверки поля вида `m_steamID` или `m_entitySpottedState` теряли бы первую букву слова (`team_id`, `ntity_spotted_state`). Требование заглавной буквы после префикса сохраняет корректность для всех префиксов (`m_flFlashDuration`, `m_bIsScoped`, `m_iHealth`, `m_vecOrigin`, `m_iszPlayerName`, `m_pGameSceneNode`, `m_hActiveWeapon`).
6. **Отсутствие `unwrap()` в новом коде и устойчивость `src/sdk`**:
   - *Обоснование*: все ошибки парсинга типов, отсутствующие базы, битые поля, ненайденные паттерны логируются (`log::warn!`) и попадают в `BuildReport`, не останавливая генерацию.
7. **Дефолтный выходной каталог при `--format sdk`**:
   - *Обоснование*: при `--format sdk` (по умолчанию) если пользователь не передал `-o`, используем `sdk` (чтобы соответствовать дереву `sdk/` из ТЗ и не затирать закоммиченный `include/` без спроса); при `--format legacy` дефолт остаётся `include`. При явном `-o <dir>` используется указанный путь.
8. **Введение `src/lib.rs` и использование уже закэшированного `toml = "0.8"`**:
   - *Обоснование*: `src/lib.rs` позволяет писать чистые интеграционные и golden-тесты в `tests/`, а `toml = "0.8.23"` уже присутствует в `Cargo.lock` и не требует сетевых запросов.
9. **Недетерминизм времени (`generated_at`) убран из C++ заголовков**:
   - *Обоснование*: требование задачи — «вывод не меняется между запусками на тех же данных, чтобы git diff между билдами был читаемым». Метка времени остаётся только в `manifest.json`, а все `.hpp` файлы полностью детерминированы.
