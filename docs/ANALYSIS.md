# Анализ кодовой базы `cs2-sdk` (`cs2-universal-offsets`)

Документ подготовлен по итогам read-only анализа кодовой базы (фаза 1). Все утверждения привязаны к конкретным файлам и функциям репозитория.

---

## 1. Структура crate'а, точка входа и порядок стадий пайплайна

### 1.1. Бинарники и модули (`Cargo.toml`, `src/`)

Crate `cs2-sdk` (Rust 2024 edition, версия `2.1.11`, `Cargo.toml`) не имеет `src/lib.rs` и собирает два бинарных таргета:
- `src/main.rs` — основной дампер `cs2-sdk.exe`.
- `src/bin/live.rs` — вспомогательный интерактивный HTTP-ридер памяти `live` (`127.0.0.1:13380`).
- `build.rs` — на Windows встраивает иконку (`assets/icon.ico`), метаданные PE и UAC-манифест `requireAdministrator` (для MSVC).

Модульная структура `src/main.rs`:
- `src/analysis/` — чтение структур Source 2 из памяти процесса (`mod.rs`, `buttons.rs`, `convars.rs`, `entities.rs`, `gameevents.rs`, `interfaces.rs`, `manual_iface.rs`, `offsets.rs`, `protobufs.rs`, `rtti.rs`, `schemas.rs`, `schema_lookup.rs`, `vtables.rs`, `weapons.rs`).
- `src/source2/` — `#[repr(C)]` POD-структуры движка:
  - `schema_system/`: `SchemaSystem`, `SchemaSystemTypeScope`, `SchemaClassInfoData` (`SchemaClassBinding`), `SchemaClassFieldData`, `SchemaBaseClassInfoData`, `SchemaBaseClass`, `SchemaType`, `SchemaEnumInfoData` (`SchemaEnumBinding`), `SchemaEnumeratorInfoData`, `SchemaMetadataEntryData`.
  - `tier0/`: `ts_list.rs`.
  - `tier1/`: `interface.rs`, `utl_memory_pool.rs`, `utl_ts_hash.rs`, `utl_vector.rs`.
  - `client/`: `input.rs`.
- `src/memory/` — утилиты работы с адресами (`address.rs`, в частности `address::resolve_rip`).
- `src/patterns/` — база сигнатур и PE/section-aware сканер: `mod.rs`, `database.rs`, `writers.rs`, `offsets_writer.rs`.
- `src/output/` — эмиттеры C++ заголовков и JSON-каталогов: `mod.rs`, `amalgamation.rs`, `buttons.rs`, `convars.rs`, `engine_structs.rs`, `entities.rs`, `entity_system.rs`, `gameevents.rs`, `ident.rs`, `interface_classes.rs`, `macros_base.hpp`, `netvars.rs`, `protobufs.rs`, `sdk_classes.rs`, `verified.rs`, `vtables.rs`, `weapons.rs`.
- `src/checks.rs` — пост-дамп самопроверки и генерация `status.json`.
- `src/ui.rs` — терминальный вывод и звуковые сигналы.

### 1.2. Порядок стадий пайплайна (`src/main.rs::main`)

Аргументы CLI разбираются через `clap` в `Args` (`src/main.rs`): `-o/--output` (по умолчанию `include`), `-p/--process-name` (`cs2.exe`), `--skip-offsets`, `--skip-patterns`, `--previous` (`include`), `--connector`, `-a/--connector-args`, `-i/--indent-size` (не используется), `-v/--verbose`, `--no-sound`.

Порядок исполнения в `src/main.rs::main`:
1. **Инициализация**: `ui::init`, создание директорий (`<out>`, `schemas/`, `patterns/`, `offsets/`, `protobufs/`, `interfaces/`), `init_logging` (`cs2-sdk.log`, уровень `Warn+` в файл вопреки описанию в `README.md`, где указан `trace`).
2. **Подключение к процессу**: `build_os` (`memflow-native` на Windows либо выбранный connector) → `os.process_by_name(&args.process_name)`.
3. **Стадия 1 — Offsets/Interfaces/Buttons/Schemas/VTables** (если `!args.skip_offsets`):
   - Вызов `analysis::analyze_all(&mut process)` (`src/analysis/mod.rs::analyze_all`), который последовательно через обёртку `analyze` (поглощающую ошибки с возвратом `Default`) запускает:
     1. `analysis::buttons::buttons`
     2. `analysis::interfaces::interfaces`
     3. `analysis::offsets::offsets`
     4. `analysis::schemas::schemas`
     5. `analysis::vtables::vtables(process, &interfaces)` (напрямую, т.к. зависит от `interfaces`).
   - Вычисление `build_number` чтением `u32` по `dwBuildNumber` (`src/main.rs:150-157`).
   - Немедленный вызов `output::dump_sdk_extras(&out_dir, &result, build_number)` — пишет `macros.hpp`, `schemas/*.hpp`, `schemas/schemas.json`, `netvars.{json,hpp}`, `impl/entity_system.hpp`, `cs2.hpp`.
   - При ошибке `analyze_all` флаг `offsets_ok = false`.
4. **Стадия 2 — Patterns + зависимые рантайм-каталоги** (если `!args.skip_patterns`):
   - `patterns::load_previous(&args.previous.join("patterns/patterns.json"))` для self-healing.
   - `patterns::scan_all(&mut process, patterns::database::CS2_PATTERNS, previous.as_ref())`.
   - Запись `patterns/patterns.json` (`main.rs::format_found_patterns`) и `patterns/patterns.hpp` (`patterns::writers::render_hpp`).
   - Запись `verified_features.json` (`output::verified::render_json`).
   - Запись `engine/engine_structs.json` и `engine/<struct>.h` (`output::write_engine_structs`).
   - Запись `offsets/offsets.hpp`, `offsets/offsets.json`, `offsets/offsets_all.json` (`patterns::offsets_writer::render_*`).
   - Запись `buttons.hpp`, `buttons.json` (`output::write_buttons`).
   - Зависимые обходы памяти по найденным `p*` глобалам:
     - `pCvarRegistry` → `analysis::convars::walk` → `convars/convars.{json,hpp}`.
     - `pEntitySystem` → `analysis::weapons::walk` → `weapons/weapons.json`.
     - `pGameEventManager` → `analysis::gameevents::walk` → `gameevents/gameevents.json`.
     - `pEntitySystem` → `analysis::entities::walk` → `entities/entities.json`.
   - При ошибке `scan_all` флаг `sigs_ok = false`.
5. **Стадия 3 — Interfaces & VTables (после сигнатур)** (`src/main.rs:375-442`):
   - `analysis::recover_names(&mut result.vtables, &sig.hits)` — сопоставление RVA методов vtable с найденными сигнатурами.
   - Запись `interfaces/vtables.json` (`output::vtables::render_json`).
   - Построение списка `IfaceClass` из `result.vtables` + автодискавери vtable-only синглтонов `analysis::manual_iface::discover(&mut process, sig)`.
   - Запись `interfaces/interfaces.hpp` (`output::interface_classes::render_hpp`).
6. **Стадия 4 — Protobufs** (`src/main.rs:444-460`):
   - Вынесена в конец намеренно: `analysis::protobufs(&mut process)` читает полные образы больших DLL через `read_raw`, что, согласно комментарию в `src/main.rs:446` и `src/analysis/mod.rs:81`, деградирует последующие чтения `memflow`.
   - Запись `protobufs/protobufs.hpp` и `protobufs/protobufs.json`.
7. **Стадия 5 — Self-checks и `status.json`** (`src/main.rs:462-478`, `src/checks.rs::run`):
   - Выполняет проверки: `signatures_resolve`, `patterns_unique`, `patterns_healed`, `global_twins`, `globals_in_data`, `function_prologues`, `globals_not_code`, `protobufs_vs_engine`, `verified_fields`, `verified_manual`, `verified_hooks`, `weapons_snapshot`, читает `steam.inf`.
   - Пишет `status.json`; возвращает `checks_ok: bool`.
8. **Стадия 6 — `manifest.json` и код выхода** (`src/main.rs:480-538`):
   - «Stage status» в `manifest.json` реализован не отдельной структурой стадий, а тремя булевыми флагами в `main.rs`: `"offsets_ok": offsets_ok`, `"signatures_ok": sigs_ok`, `"checks_ok": checks_ok`, плюс `"signature_counts": { "found", "total" }`, `"build_number"`, `"modules"` (`list_loaded_module_names`), `"generated_at"`, `"process"`.
   - Если `!(offsets_ok && sigs_ok && checks_ok)`, процесс завершается через `std::process::exit(1)`.

---

## 2. Чтение схемы Source 2

### 2.1. Поиск `CSchemaSystem` и обход `TypeScope`

- `src/analysis/schemas.rs::read_schema_system`: читает образ `schemasystem.dll`, ищет через `pelite` паттерн `4c8d35${'} 0f2845`, читает структуру `SchemaSystem` (`src/source2/schema_system/schema_system.rs`):
  - `+0x0190`: `type_scopes: UtlVector<Pointer64<SchemaSystemTypeScope>>`
  - `+0x0280`: `registration_count: i32` (должен быть `!= 0`).
- `src/analysis/schemas.rs::read_type_scopes`: итерируется по `0..schema_system.type_scopes.count`. Для каждого элемента читает `SchemaSystemTypeScope` (`src/source2/schema_system/schema_system_type_scope.rs`):
  - `+0x0008`: `name: [c_char; 256]` (C-строка, имя модуля, например `"client.dll"`).
  - `+0x0108`: `global_scope: Pointer64<SchemaSystemTypeScope>` — **поле объявлено в структуре, но нигде в коде не читается**.
  - `+0x0560`: `class_bindings: UtlTsHash<SchemaClassBinding>`
  - `+0x1DD0`: `enum_bindings: UtlTsHash<SchemaEnumBinding>`
- Элементы хеш-таблиц извлекаются через `UtlTsHash::elements` (`src/source2/tier1/utl_ts_hash.rs:44`), который объединяет два списка (`allocated_elements` по `buckets[i].first_uncommitted` и `unallocated_elements` по `entry_mem.free_blocks.head.next`) и дедуплицирует указатели через `HashSet` по адресу.
- Пустые type scope (`classes.is_empty() && enums.is_empty()`) отбрасываются (`src/analysis/schemas.rs:362`).

### 2.2. Обработка `!GlobalTypes`

- Поиск по всей кодовой базе подтверждает: `!GlobalTypes` **никак специально не обрабатывается** и `SchemaSystemTypeScope::global_scope` не разыменовывается.
- В текущем дампе `include/schemas/schemas.json` присутствуют 18 модулей (`animationsystem.dll`, `client.dll`, ..., `worldrenderer.dll`), а `!GlobalTypes` отсутствует (либо отсутствует в `type_scopes`, либо не содержит class/enum bindings в `class_bindings`/`enum_bindings`, либо его global_scope нужно читать отдельно).
- Примечательно: в `src/analysis/schemas.rs::schemas` возвращается `BTreeMap<String, (Vec<Class>, Vec<Enum>)>`, ключом является `type_scope.module_name` (строка из `type_scope.name`, например `"client.dll"`), тогда как внутри `read_class_binding` поле `Class::module_name` читается отдельно из `binding.module_name` с добавлением суффикса `".dll"` (`src/analysis/schemas.rs:99-102`).

### 2.3. Разбор класса, базы, поля, типа и enum'а

- **Класс** (`src/analysis/schemas.rs::read_class_binding`, структура `SchemaClassInfoData` в `src/source2/schema_system/schema_class_info_data.rs`):
  - `name`: C-строка по `binding.name` (`+0x08`, до 128 байт).
  - `module_name`: `binding.module_name` (`+0x18`, до 128 байт) + `".dll"`.
  - **Размер класса**: `binding.size` (`i32` по `+0x20`, приводится как `binding.size.max(0) as u32`). Поля `total_class_size` (`+0x2C`) и `derived_class_size` (`+0x2E`) в структуре объявлены, но не используются.
  - **Выравнивание**: `binding.alignment` (`u8` по `+0x2A`).
  - **Базовый класс**: читается через `binding.base_classes` (`+0x40`, `Pointer64<SchemaBaseClassInfoData>`). `SchemaBaseClassInfoData` (`src/source2/schema_system/schema_base_class_info_data.rs`) содержит `class: Pointer64<SchemaBaseClass>` по `+0x18`, а `SchemaBaseClass` — `name: Pointer64<ReprCString>` по `+0x10`. Читается **только первый** базовый класс (индекс 0); `has_base_class` (`+0x2B`), модуль базового класса и offset базового класса не читаются.
  - **Метаданные класса**: `read_class_binding_metadata` читает `static_metadata` (`+0x48`, длина `static_metadata_count` `+0x26`), разбирая `MNetworkChangeCallback`, `MNetworkVarNames`, остальные сворачивает в `ClassMetadata::Unknown { name }`.
- **Поле** (`src/analysis/schemas.rs::read_class_binding_fields`, структура `SchemaClassFieldData` в `src/source2/schema_system/schema_class_field_data.rs`):
  - Массив `binding.fields` (`+0x30`), длина `binding.field_count` (`+0x24`).
  - `name` (`+0x00`, до 128 байт), `offset` (`i32` по `+0x10`), `metadata` (`read_metadata_names`, только имена аннотаций без значений).
  - **Строка типа**: разыменовывается `field.r#type: Pointer64<SchemaType>` (`+0x08`). В `SchemaType` (`src/source2/schema_system/schema_type.rs`) объявлено **только одно поле**: `name: Pointer64<ReprCString>` по `+0x08`. Строка читается до 128 байт и из неё **удаляются все пробелы** (`.replace(" ", "")`, `src/analysis/schemas.rs:187`). Категория типа (`type_category`), `atomic_category`, размер типа и вложенные `SchemaType*` не читаются.
- **Enum** (`src/analysis/schemas.rs::read_enum_binding`, `read_enum_binding_members`, структуры `SchemaEnumInfoData` и `SchemaEnumeratorInfoData`):
  - `name` (`+0x08`), `alignment` (`u8` по `+0x19` — фактически байтовый размер underlying-типа в CS2, значения в дампе: `1, 2, 4, 8`).
  - `Enum::size` заполняется значением `binding.enumerator_count` (`u16` по `+0x1C`), а `binding.size` (`u8` по `+0x18`), `binding.flags` (`+0x1A`), `min_enumerator_value`, `max_enumerator_value` и `static_metadata` игнорируются.
  - Члены enum'а: `name` (`+0x00`), `value` читается как `unsafe { r#enum.value.ulong } as i64` (`+0x08`), `metadata` (только имена аннотаций).

---

## 3. База сигнатур и сканер

### 3.1. Формат записи (`src/patterns/mod.rs`, `src/patterns/database.rs`)

База — статический слайс `pub static CS2_PATTERNS: &[Pattern]` (в текущем репозитории 578 записей в `src/patterns/database.rs`). Структура `Pattern` (`src/patterns/mod.rs:41-55`):
- `name: &'static str` — внутреннее имя (часто `Class_Method`, `pGlobal`, `FuncName`).
- `module: &'static str` — целевая DLL (`"client.dll"`, `"engine2.dll"`, и т.д.).
- `needle: &'static str` — IDA-паттерн (`"48 89 5C 24 ? ..."`). Хотя в doc-комментарии упоминается `StringRef`, в `enum ResolveKind` его уже нет (удалён).
- `resolve: ResolveKind` (`src/patterns/mod.rs:34-38`):
  - `ResolveKind::None` (`"raw"`) — адрес совпадения + `extra_off`.
  - `ResolveKind::Rel32 { rel_off }` (`"rel32"`) — переход по 32-битному смещению (`CALL`/`JMP`): `target = match_va + rel_off + 4 + disp32 + extra_off`.
  - `ResolveKind::RipRel { rel_off }` (`"riprel"`) — RIP-relative адресация (`LEA`/`MOV`): та же формула `target = match_va + rel_off + 4 + disp32 + extra_off`.
- `extra_off: i64` — дополнительное знаковое смещение (применяется и к `rva`, и к `va`, `src/patterns/mod.rs:614-615`).
- `prototype: &'static str` — C/Hex-Rays прототип (`"void __fastcall sub_1808B530(__int64 a1)"` или `""`). В `opt_proto` (`src/patterns/mod.rs:707`) подстрока `sub_<hex>` заменяется на `display_name(sig.name)`.

Результат сканирования одной записи — `PatternHit` (`src/patterns/mod.rs:58-104`): содержит `name` (после `display_name`), `module`, `resolve`, `pattern`, `prototype`, `bytes` (24 байта пролога из `.text` через `capture_prologue`), `pattern_synth` (автосинтезированный кратчайший уникальный IDA-паттерн длиной 16..48 байт с маской rel32/RIP-rel через `synthesize_pattern` и `relocatable_mask`), `healed_from`, `found`, `match_rva`/`match_va`, `rva`/`va`, `matches: u32`, `error`, `aliases: Vec<String>`.

### 3.2. Резолв, уникальность, self-healing и сворачивание алиасов (`src/patterns/mod.rs::scan_all`)

1. **Кэширование образов**: `ModuleCache::load` читает весь PE-образ каждой нужной DLL и находит границы `.text` и `.rdata`.
2. **Сканирование** (`scan_pattern`, `src/patterns/mod.rs:519-576`):
   - `parse_ida` парсит IDA-строку в `(bytes, mask)`.
   - Сначала ищутся **все** совпадения в `.text` через `find_all_pattern`; `matches = text_hits.len()`, берётся первый хит.
   - Если в `.text` нет совпадений — fallback на первое совпадение в `.rdata` (`find_pattern`, `matches = 1`), затем на весь образ `mc.image` (`find_pattern`, `matches = 1`).
   - `resolve` вычисляет итоговые `rva` и `va`.
3. **Self-healing** (`heal`, `src/patterns/mod.rs:165-215`): если `!hit.found || hit.matches > 1` (и это не `RipRel`), ищется точное уникальное совпадение 24 байт пролога из предыдущего `patterns/patterns.json` (`load_previous`) в новом `.text` непосредственно после байта паддинга (`0xCC`/`0xC3`/`0x00`), синтезируется новый уникальный паттерн и выставляется `healed_from`.
4. **Проверка уникальности**:
   - В `scan_all` инкрементируется счётчик `ambiguous` при `hit.matches > 1` и пишется `log::warn!`.
   - В `src/checks.rs::run` (`checks` `patterns_unique`, строки 158-168) наличие любого хита с `hit.found && hit.matches > 1` переводит проверку в статус `"fail"`, что приводит к `checks_ok = false` и выходу с кодом `1`.
5. **Отображаемые имена и коллизии** (`src/patterns/mod.rs:272-285`, `display_name` 666-705):
   - `display_name` отбрасывает префикс класса (`C*`/`I*`) перед `_`, если остаток — многословный CamelCase/содержит `_`. При коллизии коротких имён возвращается полное `sig.name`.
6. **Сворачивание алиасов** (`fold_aliases`, `src/patterns/mod.rs:305-352`):
   - Хиты с одинаковым `(module_lowercase, rva)` схлопываются в одну запись: выбирается лучшее имя по `rank` (не вариант `_v2`/`_raw`/..., приоритет class-qualified, длиннее, алфавит), остальные идут в `aliases`, при необходимости переносится `prototype`. Считается `report.unique_functions`.

---

## 4. Текущая генерация заголовков, места записи файлов и сериализации в JSON

### 4.1. Как генерируются ключевые заголовки

- **`schemas/<module>_dll.hpp`** (`src/output/sdk_classes.rs::render_module_headers`, `render_one_module`):
  - В первом проходе выполняется **глобальная дедупликация** классов и enum'ов между модулями через `seen_classes`/`seen_enums` и захардкоженную карту владельцев `get_type_namespace_map()` (строки 386-466).
  - Namespace каждого модуля — плоский `namespace <module>` (без обёртки `sdk::`).
  - Классы сортируются топологически (`topological_sort_classes`, на `HashMap` — порядок внутри одного уровня недетерминирован!).
  - Поля переводятся строковым заменителем `map_schema_type` + `qualify_cross_module_type_refs`: массивы `T[N]` обрезаются до `T`, `bitfield:*` пропускаются комментарием, типы с запятой выносятся в `using _TypeN = ...;`.
  - Каждое поле эмитится как `SCHEMA_FIELD(TYPE, m_rawName, 0xOFFSET)` со статическим зашитым офсетом из дампа.
  - В конец некоторых модулей вручную дописаны не-схемные типы: `CEconItem` (`server`), `c_mesh_draw_primitive`/`c_mesh_primitive_output_buffer`/`CSceneAnimatableObject` (`scenesystem`), `kv3_id_t` (`materialsystem2`), `InputButton` (`client`).
  - Пустые модули без `class ` и `enum class ` пропускаются в `src/output/mod.rs:193-194`.
- **`macros.hpp`** (`src/output/mod.rs:50-187`, `src/output/sdk_classes.rs::render_macros_header`, `src/output/macros_base.hpp`):
  - Берёт 1390-строчный статический шаблон `macros_base.hpp` (содержит `SCHEMA_FIELD`, `CHandle<T>`, `CUtlVector`, базовые типы и сотни ручных заглушек).
  - Затем **парсит уже сгенерированный текст C++ заголовков** регулярным/строковым поиском (`output/mod.rs:78-160`, `emit_auto_forward_decls` 316-449), чтобы дописать в конец `macros.hpp` cross-module forward declarations и авто-обнаруженные неопределённые типы.
- **`interfaces/interfaces.hpp`** (`src/output/interface_classes.rs::render_hpp`):
  - Генерирует `ifc::<module>::<Class>` с pure-virtual слотами `virtual void method_N() = 0;` (или с восстановленным по RVA именем, либо 3 захардкоженными в `curated()` сигнатурами: `CInputSystem::SetRelativeMouseMode`, `CPanoramaUIEngine::GetUIEngine`, `CEnginePVSManager::SetPvsEnabled`).
- **`cs2.hpp`** (`src/output/amalgamation.rs::render_hpp`):
  - Umbrella-заголовок с `#include` на `macros.hpp`, все не-editor `schemas/<module>_dll.hpp` (принудительно ставя `client_dll` перед `server_dll`), `offsets/offsets.hpp`, `interfaces/interfaces.hpp`, `buttons.hpp`, `protobufs/protobufs.hpp`, `patterns/patterns.hpp`, `impl/entity_system.hpp`.

### 4.2. Полная карта мест записи файлов (`fs::write` / `File::create`)

| Файл вывода | Где пишется | Генератор | Формат |
|---|---|---|---|
| `cs2-sdk.log` | `src/main.rs:592` (`init_logging`) | `simplelog::WriteLogger` | log |
| `macros.hpp` | `src/output/mod.rs:187` | `sdk_classes::render_macros_header` + `output/mod.rs` | C++ |
| `schemas/<mod>_dll.hpp` | `src/output/mod.rs:195` | `sdk_classes::render_module_headers` | C++ |
| `schemas/schemas.json` | `src/output/mod.rs:203` | `sdk_classes::render_schemas_json` | JSON |
| `netvars.json` / `netvars.hpp` | `src/output/mod.rs:211-212` | `output::netvars::render_{json,hpp}` | JSON / C++ |
| `impl/entity_system.hpp` | `src/output/mod.rs:223` | `output::entity_system::render_hpp` | C++ |
| `cs2.hpp` | `src/output/mod.rs:229` | `output::amalgamation::render_hpp` | C++ |
| `patterns/patterns.json` | `src/main.rs:225` | `main.rs::format_found_patterns` (ручное форматирование) | JSON |
| `patterns/patterns.hpp` | `src/main.rs:226` | `patterns::writers::render_hpp` | C++ |
| `verified_features.json` | `src/main.rs:231` | `output::verified::render_json` | JSON |
| `engine/engine_structs.json` | `src/output/mod.rs:253` | `output::engine_structs::render_json` | JSON |
| `engine/<struct>.h` | `src/output/mod.rs:258` | `output::engine_structs::render_header` | C++ |
| `offsets/offsets.hpp` | `src/main.rs:252` | `patterns::offsets_writer::render_offsets_hpp` | C++ |
| `offsets/offsets.json` | `src/main.rs:253` | `patterns::offsets_writer::render_offsets_json` | JSON |
| `offsets/offsets_all.json` | `src/main.rs:254` | `patterns::offsets_writer::render_offsets_all_json` | JSON |
| `buttons.hpp` / `buttons.json` | `src/output/mod.rs:453-454` | `output::buttons::render_{hpp,json}` | C++ / JSON |
| `convars/convars.{json,hpp}` | `src/main.rs:283,287` | `output::convars::render_{json,hpp}` | JSON / C++ |
| `weapons/weapons.json` | `src/main.rs:312` | `output::weapons::render_json` | JSON |
| `gameevents/gameevents.json` | `src/main.rs:333` | `output::gameevents::render_json` | JSON |
| `entities/entities.json` | `src/main.rs:354` | `output::entities::render_json` | JSON |
| `interfaces/vtables.json` | `src/main.rs:384` | `output::vtables::render_json` | JSON |
| `interfaces/interfaces.hpp` | `src/main.rs:433` | `output::interface_classes::render_hpp` | C++ |
| `protobufs/protobufs.{hpp,json}` | `src/main.rs:453-454` | `output::protobufs::render_{hpp,json}` | C++ / JSON |
| `status.json` | `src/checks.rs:471` | `checks::run` (`serde_json`) | JSON |
| `manifest.json` | `src/main.rs:502` | `main.rs::main` (`serde_json`) | JSON |

Все места сериализации в JSON: `main.rs` (`manifest.json`, `format_found_patterns`), `checks.rs` (`status.json`), `patterns/offsets_writer.rs` (`render_offsets_json`, `render_offsets_all_json`), `output/{sdk_classes,buttons,convars,engine_structs,entities,gameevents,netvars,protobufs,verified,vtables,weapons}.rs`. Кроме того, `src/bin/live.rs` сериализует HTTP-ответы в JSON, а `src/analysis/offsets.rs` (`#[cfg(test)]`) и `src/patterns/mod.rs::load_previous` читают JSON.

---

## 5. Публичный контракт и потребители внутри репозитория

- **Явно задокументированный публичный контракт** (`README.md:97-99`, `docs/Output-Layout.md:80-82`):
  - `patterns/patterns.json`
  - `offsets/offsets.json`
  - `schemas/*.hpp`
  (Плюс `docs/Website.md` и `docs/Output-Layout.md` описывают весь набор JSON-артефактов в `include/`: `manifest.json`, `status.json`, `schemas/schemas.json`, `offsets/offsets_all.json`, `interfaces/vtables.json`, `protobufs/protobufs.json`, `engine/engine_structs.json`, `convars/convars.json`, `weapons/weapons.json`, `gameevents/gameevents.json`, `entities/entities.json`, `verified_features.json`, `buttons.json`.)
- **Внешний сайт (`cs2-sdk.com`)**: исходного кода сайта в этом репозитории нет (`docs/Website.md:3`), но он потребляет JSON-файлы, закоммиченные в `include/`, и отдаёт raw-файлы из `include/`.
- **Discord-бот (`discord-bot/`)**: согласно `discord-bot/src/api.js:1-3,35-44,93-124`, бот **не читает файлы из `include/` напрямую** — он ходит по HTTP в веб-API (`http://127.0.0.1:7777/api`: `/summary`, `/bundle`, `/offsets`, `/schemas`, `/convars`, `/weapons`, `/gameevents`, `/engine`, `/query`), которое, в свою очередь, питается JSON-файлами из `include/`.
- **Внутренние потребители в репозитории**:
  - `tools/verify/heal.py:40` — читает `<dump>/patterns/patterns.json` (поле `healed_from`) для обновления `src/patterns/database.rs`.
  - `src/patterns/mod.rs::load_previous` (`src/main.rs:202`) — читает `<previous>/patterns/patterns.json` для self-healing.
  - `src/checks.rs:406` — читает `<out>/weapons/weapons.json` для проверки `weapons_snapshot`.
  - `docs/*.md` — документируют структуру `include/`, контракты API и примеры с `#include <cs2.hpp>` и `schemas/<module>_dll.hpp`.

---

## 6. Handwritten vs Generated

| Компонент | Статус | Где находится |
|---|---|---|
| `src/output/macros_base.hpp` | **Handwritten** (статический шаблон, дополняется авто-forward-decl при дампе) | Встраивается через `include_str!("macros_base.hpp")` в `src/output/sdk_classes.rs:474` |
| `src/output/engine_structs.rs` (`ENGINE_STRUCTS`) | **Handwritten** таблицы смещений и полей (12 структур); адреса функций/инстансов подставляются динамически из `PatternHit`, из чего генерируются `include/engine/*.h` и `engine_structs.json` | `src/output/engine_structs.rs:44-292` |
| `src/output/entity_system.rs` | **Handwritten** C++ логика (`CGameEntitySystem`, `CS2_GetEntityByHandle`), оформленная как Rust-генератор, который подставляет только `CS2_BUILD` | `src/output/entity_system.rs:7-121` |
| `src/output/verified.rs` | **Handwritten** рецепты фич (`verified_features.json`), чьи офсеты резолвятся из схемы текущего дампа | `src/output/verified.rs` |
| `src/output/sdk_classes.rs:708-767` | **Handwritten** вставки `CEconItem` (`server`), `c_mesh_draw_primitive` / `c_mesh_primitive_output_buffer` / `CSceneAnimatableObject` (`scenesystem`), `kv3_id_t` (`materialsystem2`) | Захардкожены внутри `render_one_module` |
| `src/output/sdk_classes.rs:386-466` | **Handwritten** таблица `get_type_namespace_map()` (~65 типов) | Захардкожена в эмиттере |
| `src/output/interface_classes.rs:49-56` | **Handwritten** `curated()` (3 виртуальных метода с типами аргументов) | Захардкожено в эмиттере |
| `src/patterns/database.rs` | **Handwritten** (и частично обновляемая `tools/verify/heal.py`) база 578 сигнатур и прототипов | `src/patterns/database.rs` |
| Всё дерево `include/` | **Generated** (полностью переписывается дампером, `docs/Output-Layout.md:3`) | `include/` |

---

## 7. Места потери данных на пути «память игры → схема в памяти → файл»

1. **`SchemaType` урезан до строки имени** (`src/source2/schema_system/schema_type.rs:7-10`, `src/analysis/schemas.rs:182-187`):
   - Не читаются `type_category`, `atomic_category`, размер типа в байтах, указатель на внутренний `SchemaType` (для указателей/массивов/шаблонов).
   - Имя типа обрезается на 128 байтах (`read_utf8_lossy(..., 128)`) и из него удаляются все пробелы (`.replace(" ", "")`), что может искажать составные типы (например `unsigned int` → `unsignedint`, `const char*` → `constchar*`).
2. **Множественное наследование и модуль базового класса** (`src/analysis/schemas.rs:112-122`, `src/source2/schema_system/schema_base_class_info_data.rs`):
   - Читается только первый элемент массива `binding.base_classes` (`base_class_count` не читается).
   - Не читаются `offset` базового класса и `module_name` родительского `SchemaClassInfoData`, из-за чего кросс-модульное наследование приходится угадывать по имени класса.
3. **Потеря данных об enum'ах** (`src/analysis/schemas.rs:256-305`, `src/source2/schema_system/schema_enum_info_data.rs`):
   - `Enum::size` получает `binding.enumerator_count`, а `binding.size` (байтовый размер), `binding.flags`, `binding.module_name`, `min_enumerator_value`, `max_enumerator_value`, `static_metadata` отбрасываются.
   - В `read_enum_binding_members` значение всегда читается как 64-битный `value.ulong as i64` без учёта `binding.size`/`alignment`.
   - В `src/output/sdk_classes.rs:581-587` enum'ы с `alignment` не из `{1, 2, 4, 8}` молча пропускаются.
   - **Порча имён вложенных enum'ов** (`src/output/sdk_classes.rs:116, 590`): `type_ident("CNmParticleEvent::Type_t")` обрезает строку по первому `:`, превращая 47 scoped-enum'ов (по данным `include/schemas/schemas.json`) в имя внешнего класса с суффиксом `_e` / `_e2`!
4. **Потеря 235 перекрывающихся классов между `client.dll` и `server.dll`** (`src/output/sdk_classes.rs:81-112`):
   - Глобальная дедупликация `seen_classes` выбрасывает класс во втором модуле, хотя по фактическому дампу `include/schemas/schemas.json` 108 из 235 общих классов `client.dll`/`server.dll` имеют **разный размер или разное число полей** (например, `CBasePlayerController`: size `2048` / 17 полей в `client.dll` vs `2008` / 25 полей в `server.dll`).
5. **Потеря размеров массивов и битовых полей** (`src/output/sdk_classes.rs:677-686, 895-899`):
   - `Type[N]` сводится к `Type` — длина `N` полностью теряется в C++ заголовке.
   - `bitfield:N` (9 разновидностей в `schemas.json`) полностью пропускаются (`// SKIPPED`).
6. **Потеря метаданных**:
   - Для полей и enumerator'ов (`src/analysis/schemas.rs:141-164`) читается только `entry.name`, а `entry.network_value` (значения `MPropertyFriendlyName`, `MPropertyDescription`, `MNetworkAlias`, и т.д.) отбрасываются.
   - Для классов (`src/analysis/schemas.rs:215-217`) метаданные с `network_value.is_null()` (маркерные теги вроде `MGetKV3ClassDefaults`) **молча пропускаются**!
   - `Class::alignment` сохраняется в памяти, но не пишется ни в `schemas.json` (`sdk_classes.rs:818-829`), ни в `.hpp`.
7. **Потеря `!GlobalTypes`**: `SchemaSystemTypeScope::global_scope` (`+0x108`) никогда не обходится (`src/analysis/schemas.rs:334-381`).
8. **Классы без полей и пустые модули**:
   - Классы без полей (692 из 3300 в текущем дампе) сейчас *не* отбрасываются в `sdk_classes.rs`, но пустые модули (без классов и enum'ов) отбрасываются на этапе чтения (`schemas.rs:362`) и записи (`output/mod.rs:193`).
   - Ошибки чтения отдельного класса или enum'а в `read_type_scopes` (`schemas.rs:352, 359`) молча глотаются через `.ok()` без логирования; ошибка чтения одного поля в `read_class_binding_fields` (`schemas.rs:174-199`) через `try_fold` роняет **весь класс целиком** (и он потом молча пропадает в `.ok()`).
9. **Недетерминизм порядка**:
   - `UtlTsHash::elements` (`src/source2/tier1/utl_ts_hash.rs:44`) зависит от обхода памяти пула.
   - `topological_sort_classes` (`src/output/sdk_classes.rs:313-382`) и `module_include_index_map` (`sdk_classes.rs:196-215`) используют `HashMap` с рандомизированным хешером, из-за чего порядок классов/модулей в одном топологическом слое **меняется от запуска к запуску**.
   - В `schemas/<mod>_dll.hpp` пишется `generated_at: <timestamp>`, что также меняет diff при каждом прогоне.

---

## 8. Вопросы и пункты, требующие проверки на живой игре / уточнения

1. **`!GlobalTypes` в `SchemaSystem`**: присутствует ли scope с именем `"!GlobalTypes"` внутри `schema_system.type_scopes`, либо он доступен исключительно через `type_scope.global_scope` (`+0x108`)? Какие именно типы (классы/enum'ы) в нём лежат на текущем билде CS2? Без живой игры проверить это невозможно.
2. **Точный layout `SchemaType` в текущем билде CS2**: в `src/source2/schema_system/schema_type.rs` оставлен только `name` по `+0x08`. Есть ли актуальные смещения для `type_category`, `atomic_category` и `GetSize()` / vtable `CSchemaType`, чтобы в будущем поддержать `--layout` без догадок?
3. **`SchemaClassInfoData::base_classes` при множественном наследовании**: в `schema_class_info_data.rs` есть `has_base_class: u8` (`+0x2B`), но неизвестно, хранит ли это поле булев флаг или количество баз, и какой точно stride у `SchemaBaseClassInfoData` в памяти CS2 (в коде `pad_0: [u8; 0x18]` + `Pointer64` = `0x20` байт).
4. **Точная таблица виртуальных функций `CSchemaSystem` и `CSchemaSystemTypeScope` для `runtime.hpp`**:
   - В рантайме `SchemaManager` должен вызывать `FindTypeScopeForModule` у интерфейса `SchemaSystem_001` (`schemasystem.dll`) и обходить `CSchemaSystemTypeScope` (`FindDeclaredClass` / `class_bindings`). Индекс vfunc `FindTypeScopeForModule` (в CS2 традиционно индекс `13`, `FindDeclaredClass` — `2` или прямой обход `UtlTsHash`) нужно будет проверить на живой игре, чтобы смещения и vfunc-индексы в `runtime.hpp` совпадали с текущим билдом `schemasystem.dll`.
5. **Отношение `Pattern` к классам схемы**: в `src/patterns/database.rs` 578 записей не имеют структурированных полей `class`/`method`/`ret`/`args`/`vfunc` — связь с классом сейчас закодирована только в строковом префиксе `name` (например `C_CSWeaponBase_GetEconWpnData`, `C_BaseEntity_UpdateSubclass`), причём в прототипах Hex-Rays `this` почти всегда записан как `__int64 a1` или `_QWORD *a1`, а возвращаемые типы — как `__int64` или `char`. Требуется аккуратная эвристика извлечения `ret`/`args` из `prototype` + явные описания в `methods.toml`.
6. **Legacy-потребители (`cs2-sdk.com`, `discord-bot`, `tools/verify/heal.py`)**: нужно сохранить их работоспособность через явный флаг `--legacy-json` (и задокументировать изменение поведения по умолчанию в `CHANGELOG.md`).
