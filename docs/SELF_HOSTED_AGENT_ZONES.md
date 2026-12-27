# Self-hosted этап: зоны файлов и зона ответственности агентов 1–7

Статус: распределение записано владельцем проекта 2026-12-27. Агент 7 —
постоянный участник именно self-hosted этапа, а не временный помощник:
он ведёт независимые оракулы, Golda-тестовую инфраструктуру и проверку
bootstrap с этапа R2.

Базовые документы:

- [Полный план переписывания на Golda](GOLDA_FULL_REWRITE_PLAN.md) —
  этапы R0–R11, конечное дерево, bootstrap G1/G2/G3 и receipts;
- [R0: контракт migration receipts и IR interchange](GOLDA_MIGRATION_PROTOCOL.md) —
  формат migration case, канонический SIR JSON, differential outcomes;
- [Координация агентов](AGENT_COORDINATION.md) — текущие треки Px,
  правила веток/PR и журнал решений.

Инвентарь в этом документе сверен с `origin/main` на 2026-12-27:
89 Rust-файлов в `src/` (87 production + 2 внутримодульных тест-файла) и
119 Rust-файлов в `tests/`. При изменении дерева владелец зоны обязан
обновить строку manifest в том же PR; «потерянный» файл — блокер среза.

## 1. Общие правила для всех семи агентов

### 1.1. Куда складываются новые Golda-файлы

Пока Rust-дерево B0 ещё существует, новые долгоживущие модули создаются
по зеркальному пути под `selfhost/`:

| Финальное дерево после R11 | Рабочий путь во время миграции |
|---|---|
| `compiler/...` | `selfhost/compiler/...` |
| `stdlib/...` | `selfhost/stdlib/...` |
| `runtime/...` | `selfhost/runtime/...` |
| `oracles/...` | `selfhost/oracles/...` |
| `schemas/...` | `selfhost/schemas/...` |
| `selfhost/tests/...`, `selfhost/tools/...`, `bootstrap/...` | остаются как есть |

Существующие R1-прототипы (`selfhost/driver/*.gld`,
`selfhost/r1/**/*.gld`, `runtime/host/*.gld`, `runtime/host/*.s`) не
перемещаются молча: их владелец консолидирует их в целевой модуль своим
PR, а агент 5 фиксирует переезд в manifest. Старый путь удаляется только
после differential receipt на новый.

### 1.2. Один файл — один владелец

- Главный файл `compiler/main.gld`, pipeline и manifest правит только
  агент 5 (интегратор). Владельцы модулей отдают ему свои точки входа и
  сигнатуры; сами в `main.gld`/`pipeline.gld` не лезут.
- Файлы из чужой зоны не редактируются без отдельного пакета от агента 5.
  Нужен новый общий тип/функция — сначала отдельный interface-срез
  владельцу зоны, после мержа остальные синхронизируются.
- Сгенерированные файлы (visitors, codecs, таблицы) правятся только через
  их генератор и входную схему; ручная правка сгенерированного файла в PR
  запрещена.
- `src/*.rs` B0 до R11 не удаляется и не «переименовывается в .gld»:
  пишется новый Golda-модуль, поведение сравнивается с B0 на corpus,
  и только после receipt статус строки manifest повышается.

### 1.3. Стадии закрытия каждого модуля

Каждый файл/модуль проходит:

`PLANNED → CONTRACT → IMPLEMENTED → DIFFERENTIAL → INTEGRATED → SELFHOSTED → RETIRED_LEGACY`

Receipt обязан содержать: source/target hashes, этап bootstrap
(B0/G1/G2), host/target/ISA/tier, список реализованных entry points,
test/corpus IDs и дословные passed/failed/inconclusive/unsupported,
ограничения и воспроизводимые команды Golda driver. Дополнительно —
intrinsic/comptime-аудит модуля и замер скорости по §1.6: какие
`@`-функции, `comptime`-вычисления и генераторы использованы, почему
именно они, и дельта compile time / RSS / размера кода против B0 на том
же корпусе. Строка «comptime/intrinsics не применялись» допустима только
с обоснованием неприменимости; голословное «стало быстрее» не принимается.

### 1.4. Тесты на Golda: три слоя, владельцы разные

1. **Native test blocks внутри `.gld`-модулей** (`test "..." { ... }`) —
   пишет владелец модуля. Это unit-тесты именно этого файла.
2. **Интеграционные Golda-программы и фикстуры** в
   `selfhost/tests/<zone>/` — пишет владелец зоны: позитивные и
   негативные (compile-fail с ожидаемым кодом диагностики) программы,
   raw-malformed-IR случаи как данные по
   [GOLDA_MIGRATION_PROTOCOL.md](GOLDA_MIGRATION_PROTOCOL.md).
3. **Независимый драйвер и оракулы** — агент 7: `selfhost/tests/driver.gld`,
   сравнение outcome (stdout/stderr/exit/диагностика/фазы), fuzz/property
   инструменты и независимые `oracles/*`. Агент 7 не является автором
   случаев чужих зон и не правит production-модули: расхождение он
   фиксирует как воспроизводимый кейс владельцу зоны.

Rust-тесты при миграции не переписываются механически построчно: каждый
случай получает ID, владельца, ожидаемый исход по фазам
(parse/type/verify/optimize/emit/run/oracle) и сохраняется в corpus.
Unsupported/Inconclusive/Fuel/ResourceLimit никогда не засчитываются
как Agree.

### 1.5. Bootstrap-цепочка

- **B0** — текущий компилятор на Rust; собирает первые Golda-модули и
  служит differential reference.
- **G1 = B0(G)** — первый полный Golda-компилятор (этап R7, O0).
- **G2 = G1(G)**, **G3 = G2(G)** — Golda пересобирает сама себя;
  для одной реализации при равных параметрах требуем одинаковые bytes.
- После R11 обычная сборка: `bootstrap/` seed → Golda sources. Rust,
  Python, C и shell в обязательной сборке запрещены; их наличие в
  окружении не должно требоваться и не должно использоваться.

### 1.6. Обязательное требование ко всем агентам 1–7: intrinsics и comptime на максимум, ради измеримой скорости

Каждый агент — от владельца production-модуля до интегратора и автора
независимых оракулов — обязан изучить intrinsics и comptime-возможности
Golda и использовать их в своей зоне там, где это доказуемо быстрее или
надёжнее ручного runtime-кода. «Писать просто на Golda» недостаточно:
plain-цикл или ручная таблица там, где язык даёт проверенную генерацию
или compile-time специализацию, считается пропущенным оптимизационным
долгом и разбирается на ревью.

#### 1.6.1. Учебный минимум до первого production-PR в своей зоне

Агент не допускается к IMPLEMENTED своего модуля только по чтению кода
B0. До или вместе с первым срезом он обязан пройти и прикладным образом
показать минимум:

- `docs/LEARN_GOLDA.md` §13 (comptime, intrinsics, пользовательские `@fn`,
  макросы и code generation) и §18 (памятка для ИИ-агентов);
- `docs/comptime-v1.md` — все пять направлений: `@fn` и `comptime fn`,
  структурная генерация и reflection, DSL-компиляторы, функции над
  типами, introspection/self-hosting kit;
- `docs/SPEC.md` §4.1 и каталог сигнатур `golda std @intrinsics`
  (арность/эффекты/доступность проверяются по живой справке, не по памяти);
- исполняемые примеры `examples/03_comptime_metaprog.gld`,
  `examples/05_superopt_showcase.gld`,
  `examples/08_supercompilation_and_native.gld`,
  `examples/11_v05_mega_std_and_comptime.gld`,
  `examples/16_v10_super_comptime_and_selfhost_kit.gld`,
  `examples/17_shared_references_and_dependent_core.gld`;
- свою зону схем: агент 1 — `schemas/intrinsics.gld` как владелец,
  остальные — как потребители с обязательной сверкой target/эффектов.

Доказательство изучения — не пересказ, а рабочий артефакт в PR зоны:
минимум один исполняемый Golda-пример/тест на реально использованный
механизм (`@fn`, `comptime fn`/`comptime`-параметр, `@derive`, reflection,
`@perfect_hash`/`@bake_table`, `@comptime_assert`, hardware/intrinsic-вызов
или Futamura-специализация), с указанием, какую работу компилятора он
убирает из runtime.

#### 1.6.2. Как применять механизмы ради скорости (и где нельзя)

Приоритетные приёмы — только с differential-тестами и бюджетами §5/§1.4:

- **Compile-time таблицы вместо runtime-вычислений:** perfect-hash
  ключевых слов/идентификаторов, lexer-таблицы, таблицы layouts/ABI/
  ISA-фич, словари intrinsic'ов и stdlib — через comptime-генераторы
  (`@perfect_hash`, `@bake_table`, `@static_str_map`, `@derive`,
  reflection `@size_of`/`@field_offset`/`@field_count`/`@has_field`),
  а не ручными `match`-цепочками и не пересчётом на каждый проход.
- **Schema-driven генерация повторяющегося кода:** visitors, constructors
  и codecs IR (агент 1), keyword/grammar-таблицы (агент 3), каталоги
  intrinsic'ов (агент 1) генерируются из одной схемы; сгенерированный
  код обязан иметь source mapping, лимиты размера/работы и доступный
  для аудита expansion dump.
- **Специализация вместо интерпретации на горячих путях:** `comptime`-
  параметры, `@specialize`/`@futamura_*` и авто-Futamura там, где вход
  статичен (таблицы переходов, DSL-интерпретаторы, magic-division/regex
  ядра); эффект доказывается corpus'ом и замерами, а не названием.
- **Checked intrinsics вместо ручных быстрых костылей:**
  `@overflow_add/sub/mul`, `@div_floor`/`@mod_floor`, wrap-математика,
  128-битные и magic-division помощники, `@interval_lo/hi` — где схема
  агента 1 их разрешает; ручная арифметика без overflow-пути не faster,
  а дефект.
- **Target intrinsics только через target policy:** `@target_os`,
  `@target_arch`, `@is_comptime`, `@cpu_has`/`@is_native`/`@cpu_model`
  и ISA-семейства доступны лишь там, где `compiler/target/isa_matrix.gld`
  агента 6 их разрешает для конкретного host×target×tier; comptime на
  чужой target-модели запрещён молча подменять host-значениями.
- **Zero-copy и гигиена макросов:** `str`/`&[T]` в ADT и гигиенические
  макросы/@fn — по умолчанию; текстовый `@fn`, повторно вычисляющий
  аргумент, для side-effecting аргументов запрещён (аргумент фиксируется
  один раз или используется типизированная функция).

Запрещённые «ускорения»:

- отключать или обходить mandatory verify, budgets, revision gates ради
  compile time; exhaustion бюджета — диагностика, не Agree и не пропуск;
- генерировать код из одной таблицы без независимых ожиданий: оракул
  агента 7 не строится из того же transfer rule/encoding, что production;
- считать `@is_pure_fn`, reflection или аннотации заменой body-derived
  verifier'а; считать `@embed_str` runtime file I/O;
- объявлять выигрыш без замера: скорость — только одинаковые
  host/target/tier/корпус, медиана и разброс по harness'у агента 7,
  compile time + RSS + размер кода (а где уместно — время сгенерированной
  программы). Регрессия фиксируется как долг владельцу зоны, а не
  прячется повторным прогоном «до зелёного».

#### 1.6.3. Фокус обязательного минимума по агентам

| Агент | Что обязан уверенно применять в своей зоне |
|---|---|
| 1 | Схемы intrinsic'ов как данные; reflection и `@comptime_assert` для инвариантов IR; schema-driven visitors/codecs; `@field_offset`/`@size_of`-таблицы layouts; никаких runtime-интерпретаций статичных таблиц переходов |
| 2 | `@perfect_hash`/`@static_str_map` для interning и словарей; comptime-генераторы таблиц контейнеров/экспонент; детерминированные `@comptime_sha256_u64`/`@comptime_wyhash`/`@comptime_crc32` только для corpus/хешей с независимой сверкой; bitset/128-бит Intrinsics |
| 3 | `@fn`/`comptime fn`/`comptime for` развёртки; `@derive`; lexer perfect-hash; `@regex_match` и DSL-генераторы; `@comptime_assert` лимитов; макросы с expansion dump |
| 4 | Hardware и арифметические intrinsics по target policy; `@overflow_*`, `@div_floor`/`@mod_floor`, magic-division; `@specialize`/Futamura/Futamura-автосборка для горячих ядер; `@max_stack_bytes` для стековых бюджетов runtime |
| 5 | Comptime-таблицы команд/опций и target-специализация driver'а (`@target_os`/`@target_arch`/`@is_comptime`); baked pipeline-константы; запрет запускать тяжёлую генерацию в обход бюджетов агента 3 |
| 6 | ISA/target intrinsics строго по `isa_matrix.gld`; `@cpu_has`/`@is_native` по CPU policy; `@field_offset`/endianness-помощники; encouragement таблиц encoding/relocation через comptime bake с проверкой переполнений |
| 7 | Comptime-генераторы fuzz/property/metamorphic данных; детерминированные хеши corpus'а; независимые ожидания, не сгенерированные из production-таблиц зоны; замеры скорости всех зон одним harness'ом |

## 2. Этапы R0–R11: кто ведёт и кто помогает

| Этап | Ведущий | Участие | Главный выход |
|---|---|---|---|
| R0 baseline/manifest | Агент 5 | Все сверяют свои строки | Baseline, inventory, receipt-контракт (завершён) |
| R1 host/runtime среда | Агент 4 | А2 — project loader; А3 — declarations/budgets на входе; А7 — тестовый драйвер с самого начала | Golda-программа сама читает/пишет/запускает проекты без Rust/Python/C helpers |
| R2 containers/typed handles | Агент 2 | А1 — семантика handles/revisions; А7 — property-тесты коллекций | Vec/Map/Set/Bitset/arena/wide-int с invalidation при grow |
| R3 IR/schema foundation | Агент 1 | А2 — storage/arenas; А7 — независимый decoder и roundtrip corpus | IR, visitors/codecs, checked revisions, raw-IR loader |
| R4 lexer/parser | Агент 3 | А7 — invalid corpus и сравнение diagnostics с B0 | Весь syntax corpus на Golda, spans/diagnostics совпадают |
| R5 semantics/stdlib/comptime | Агент 1 + Агент 3 | А1: semantics/stdlib/dependent/intrinsics; А3: comptime evaluator и frontend lowering | `golda test` по всем language/comptime pillars |
| R6 mandatory checks | Агент 1 | А7 — reference models и adversarial corpus | Все `sir_*` правила на Golda, positive/negative/merge/recursive тесты |
| R7 полный O0 и G1 | Агент 5 (driver/main) | А4 — runtime/baseline x86; А6 — backend/format; А3 — budgets входа; А7 — сборка G1/G2 и сверка | `B0(G)=G1`, `G1(G)=G2` |
| R8 optimizers | Агент 4 | А7 — независимые differential/fuzz прогоны; А6 — regalloc/vectorizer стыки с backend | Все optimizer families O0–O3 без потери возможностей |
| R9 backends/targets | Агент 6 | А4 — runtime primitives; А7 — execution comparison | x86_64/AArch64/RISC-V64, ELF/PE, host×target матрица |
| R10 oracles/test/tool parity | Агент 7 | Все владельцы зон мигрируют свои тесты; А5 — финальный gate | Нет Rust/Python/C/sh logic в обязательных tests/build/release |
| R11 reproducible bootstrap, удаление Rust | Агент 5 | А7 — fresh-environment/no-Rust gate; А6 — платформенные прогоны | G2/G3 одинаковы, Rust удалён из продукта |

P8 (контракт срезов/коллекций) по решению владельца отложен до закрытия
остальных волн Px. В self-hosted карте он возвращается в R2/R6:
реализацию срезов/коллекций ведёт агент 2 (контейнеры и invalidation),
семантику borrow/free/grow — агент 1 (verify/lifetime), тесты
grow/free/alias/defer — совместно, драйвер — агент 7.

Архитектурный паритет (решение владельца, 2026-12-27): полная реализация
языка сегодня есть только на x86_64; AArch64 и RISC-V имеют меньшее
покрытие (подмножества инструкций/форм, emit- и LEA-ограничения,
`E0902` на неподдерживаемых формах). В волнах Px это покрытие сверх уже
идущих фиксов не расширяем. В self-hosted этапе вопрос закрывается на
R9: цель этапа — не перенос ограничений один-в-один, а дотягивание
AArch64/RISC-V до паритета с x86_64 по corpus. До закрытия каждая дыра
обязана быть строкой `compiler/target/isa_matrix.gld` с тестом,
фиксирующим явный Unsupported; молчаливое подмножество запрещено,
а «поддерживается» без native/QEMU receipt — тоже.

## 3. Агент 1 — IR, семантика, обязательные проверки, схемы

**Профиль:** верификатор и семантические контракты (текущий трек P1/P4).

**Этапы:** R3 (ведущий), R5 (семантика/stdlib/dependent), R6 (ведущий).

### Golda-файлы, которые создаёт и которыми владеет

IR (R3):

- `compiler/ir/types.gld` — из типовой части `src/ast.rs`;
- `compiler/ir/nodes.gld` — выражения/узлы из `src/ast.rs`;
- `compiler/ir/statements.gld` — операторы из `src/ast.rs`;
- `compiler/ir/cfg.gld` — CFG/блоки из `src/ast.rs`;
- `compiler/ir/program.gld` — `CompiledProgram`, функции, каталог программы из `src/ast.rs`;
- `compiler/ir/nominal.gld` — номинальные определения из `src/ast.rs`;
- `compiler/ir/revisions.gld` — checked revision handles из `src/verified.rs`;
- `compiler/ir/visitors.gld` — генерируется comptime DSL из схем; владелец генератора и входной схемы — агент 1;
- `compiler/ir/codecs.gld` — канонический SIR codec по `golda.sir.v1`;
- `compiler/ir/decoder.gld` — production-decoder недоверенного IR до checked handles.

Семантика и схемы (R5):

- `compiler/semantic/dependent.gld` — из `src/dependent.rs`;
- `compiler/semantic/adt_generics.gld` — из `src/adt_generics.rs`;
- `compiler/semantic/traits.gld` — из `src/traits.rs`;
- `compiler/semantic/intrinsic_contracts.gld` — из `src/intrinsic_contracts.rs`;
- `schemas/intrinsics.gld` — схема-каталог intrinsic'ов (arity/width/effects/target);
- `schemas/std_catalog.gld` — из `src/std_catalog.rs`;
- `stdlib/<namespace>.gld` — по одному Golda-модулю на namespace из строкового каталога `src/stdlib.rs` (67 namespace; карта фрагмент→файл ведётся в manifest, агент 1 владеет каталогом и фасадными модулями `stdlib/core.gld`, `stdlib/text.gld`, `stdlib/numeric.gld`).

Обязательные проверки (R6), из семейства `src/sir_*.rs` и `src/hw_safety.rs`:

- `compiler/verify/mandatory.gld` — фасад из `src/sir_verify.rs`;
- `compiler/verify/logical_types.gld` — `src/sir_types.rs`;
- `compiler/verify/init.gld` — `src/sir_init.rs`;
- `compiler/verify/ranges.gld` — `src/sir_ranges.rs`;
- `compiler/verify/regions.gld` — `src/sir_regions.rs`;
- `compiler/verify/scope_confinement.gld` — `src/sir_scope_confinement.rs`;
- `compiler/verify/lifetimes.gld` — `src/sir_lifetime.rs`;
- `compiler/verify/loans.gld` — `src/sir_loan_memory.rs`;
- `compiler/verify/descriptors.gld` — `src/sir_descriptors.rs`;
- `compiler/verify/layout.gld` — `src/sir_layout.rs`;
- `compiler/verify/physical_abi.gld` — `src/sir_physical_abi.rs`;
- `compiler/verify/byte_masks.gld` — `src/sir_byte_masks.rs`;
- `compiler/verify/memory_contracts.gld` — `src/sir_memory_contracts.rs`;
- `compiler/verify/effects.gld` — `src/sir_effects.rs`;
- `compiler/verify/simd.gld` — `src/sir_simd.rs`;
- `compiler/verify/param_contracts.gld` — `src/sir_param_contracts.rs`;
- `compiler/verify/hw_safety.gld` — `src/hw_safety.rs`;
- `compiler/verify/async_safety.gld` — `src/async_safety.rs`;
- `compiler/verify/revision_gate.gld` — safety-часть `src/verified.rs` (mandatory gate после каждой фазы).

### Интерфейсы

Отдаёт: типы IR и revision handles (R3), схемы intrinsic'ов и stdlib
каталог, verdict обязательного верификатора. Потребляет: AST/lowering
агента 3, storage primitives агента 2. Схему intrinsic'ов агент 3 только
использует при эмиссии вызовов; правит её только агент 1.

### Тесты на Golda

- Native `test` blocks внутри каждого файла `compiler/ir/*`,
  `compiler/verify/*`, `compiler/semantic/*` и `schemas/*`.
- Фикстуры `selfhost/tests/ir/` (roundtrip, malformed raw SIR по семействам
  протокола), `selfhost/tests/verify/` (positive/negative/merge/recursive/
  phase-boundary corruption), `selfhost/tests/semantic/` (dependent kernel:
  substitution, binders, normalization, conversion, induction, fuel),
  `selfhost/tests/schemas/` (каждый StdFn-вариант: positive+negative).
- Мигрируемые Rust-источники случаев: `tests/p4_verify_tests.rs`,
  `tests/descriptor_byte_tests.rs`, `tests/indirect_byte_mask_tests.rs`,
  `tests/indirect_loan_tests.rs`, `tests/interprocedural_byte_contract_tests.rs`,
  `tests/interprocedural_owner_field_tests.rs`,
  `tests/packed_init_tests.rs`, `tests/physical_abi_contract_tests.rs`,
  `tests/range_contract_tests.rs`, `tests/region_ticket_provenance_tests.rs`,
  `tests/revision_tests.rs`, `tests/simd_contract_tests.rs`,
  `tests/storage_contract_tests.rs`, `tests/typed_sret_contract_tests.rs`,
  `tests/verifier_mutation_p1_tests.rs`, `tests/sret_ref_schema_tests.rs`,
  `tests/str_slice_array_schema_tests.rs`, `tests/slice_call_alias_tests.rs`,
  `tests/lifetime_tests.rs`, `tests/shared_reference_tests.rs`,
  `tests/linear_struct_field_tests.rs`, `tests/memory_effect_tests.rs`,
  `tests/aggregate_effect_order_tests.rs`, `tests/dependent_type_tests.rs`,
  `tests/generic_cache_tests.rs`, `tests/int_cast_bitint_tests.rs`,
  `tests/fp_contract_tests.rs` (семантическая часть), `tests/safety_tests.rs`
  (случаи; прогон — драйвер агента 7), `tests/futex_v1_verify.rs`,
  `tests/futex_v2_verify.rs`, `tests/futex_v3_progress_policy.rs`.

## 4. Агент 2 — ядро данных, контейнеры, project loader, детерминизм

**Профиль:** детерминизм сборки, typed IDs (P3), CI-инфраструктура.

**Этапы:** R1 (project loader), R2 (ведущий), R3 (storage-поддержка).

### Golda-файлы, которые создаёт и которыми владеет

Core (R2) — новые модули, в Rust B0 существующие только как части других файлов:

- `compiler/core/ids.gld` — из `src/typed_ids.rs`;
- `compiler/core/string_pool.gld` — из `src/typed_ids.rs` (StringPool);
- `compiler/core/slot_table.gld` — из `src/typed_ids.rs` (SlotTable);
- `compiler/core/checked_arena.gld` — из `src/checked_arena.rs`;
- `compiler/core/vectors.gld`, `compiler/core/string_builder.gld`,
  `compiler/core/bytes_builder.gld` — реализации коллекций для stdlib;
- `compiler/core/maps.gld`, `compiler/core/sets.gld` — детерминированные
  (без hash-order артефактов) карты/множества;
- `compiler/core/bitsets.gld` — масштабируемые bitsets вместо фиксированных масок;
- `compiler/core/wide_int.gld` — 128-bit checked арифметика для interval/proof;
- `compiler/core/worklists.gld`, `compiler/core/graph.gld` — обходы и графы компилятора;
- `compiler/core/revision_storage.gld` — хранение revision'ов (семантические
  handles отдаёт агент 1 в `ir/revisions.gld`).

Project loader / driver-слои (R1) — консолидация существующих прототипов
`selfhost/driver/project_*.gld`:

- `compiler/driver/project_loader.gld` — детерминированный порядок модулей,
  разрешение импортов, identity символов;
- `compiler/driver/source_map.gld` — source mapping проекта;
- `compiler/driver/project_heap.gld` — adaptive heap-backed хранение проекта;
- `compiler/driver/project_bundle.gld` — bundle исходников с диагностикой;
- `compiler/driver/dependency_order.gld` — топологический порядок зависимостей;
- `compiler/driver/publication.gld` — exclusive create/no-clobber публикация артефактов;
- `compiler/driver/artifact_map.gld` — persisted map артефактов (байты формата пишет агент 6).

### Интерфейсы

Отдаёт: typed IDs/handles, контейнеры и arenas, загруженный проект агенту 5
(pipeline) и агенту 3 (исходники + source map). Потребляет: host I/O
агента 4 и диагностику агента 3. HashMap-итерация в модулях агента 2
запрещена как источник порядка: только сортированные/детерминированные
представления.

### Тесты на Golda

- Native `test` blocks в `compiler/core/*` и `compiler/driver/project_*`:
  grow/invalidation (указатель через grow держать нельзя), overflow checked
  арифметики, budget exhaustion как диагностика, детерминизм порядка.
- Фикстуры `selfhost/tests/core/` (property: модели контейнеров против
  наивных реализаций) и `selfhost/tests/driver/project/` (многомодульные
  проекты, импортные циклы, повторные импорты, пути с пробелами/UTF-8).
- Мигрируемые Rust-источники: `tests/typed_ids_tests.rs`,
  `tests/heap_std_tests.rs`, `tests/allocator_policy_tests.rs` (политика;
  реализация — агент 4), `tests/project_loader_runtime_tests.rs`,
  `tests/project_driver_runtime_tests.rs`, `tests/project_heap_runtime_tests.rs`,
  `tests/project_diagnostic_runtime_tests.rs`,
  `tests/project_source_map_tests.rs`, `tests/publication_runtime_tests.rs`;
  внутримодульный `src/frontend_typed_ids_tests.rs` мигрирует агент 3
  (frontend-случаи) на интерфейсы `compiler/core/ids.gld` агента 2.

## 5. Агент 3 — синтаксис, frontend lowering, comptime, бюджеты входа

**Профиль:** бюджеты Phase 3/4a, lexer/frontend/comptime зоны.

**Этапы:** R1 (declarations на входе), R4 (ведущий), R5 (comptime + lowering).

### Golda-файлы, которые создаёт и которыми владеет

Syntax (R4) — расщепление монолитных `frontend*`:

- `compiler/syntax/span.gld` — из `src/span.rs`;
- `compiler/syntax/diag.gld` — из `src/diag.rs`;
- `compiler/syntax/lexer.gld` — из `src/lexer.rs` (таблицы и perfect-hash
  ключевых слов генерируются comptime из грамматики);
- `compiler/syntax/ll1.gld` — из `src/ll1.rs`;
- `compiler/syntax/lazy_syntax.gld` — из `src/lazy_syntax.rs`;
- `compiler/syntax/parser.gld` — parser-части `src/frontend.rs` и `src/frontend_v10.rs`;
- `compiler/syntax/scopes.gld` — области видимости из `src/frontend.rs`;
- `compiler/syntax/declarations.gld` — объявления и cross-file mutual calls из
  `src/frontend.rs`, `src/frontend_v10.rs` (развитие R1 `selfhost/r1/declarations/*.gld`);
- `compiler/syntax/expressions.gld`, `compiler/syntax/statements.gld` — из `src/frontend.rs`;
- `compiler/syntax/lowering.gld` — lowering в IR агента 1 из `src/frontend.rs`;
- `compiler/syntax/dependent_frontend.gld` — из `src/frontend_dependent.rs`
  (глue к dependent kernel агента 1);
- `compiler/syntax/intrinsic_frontend.gld` — эмиссия вызовов intrinsic'ов из
  `src/frontend_v10_intrinsics.rs` (схемы — только читает у агента 1).

Comptime (R5):

- `compiler/comptime/evaluator.gld` — из `src/comptime_mega.rs`;
- `compiler/comptime/user_fn.gld` — пользовательские `@fn`;
- `compiler/comptime/derive.gld` — derive-механика;
- `compiler/comptime/dsl.gld` — DSL-компиляция (в т.ч. генератор visitors агента 1);
- `compiler/comptime/binary_codecs.gld` — из `src/comptime_binary.rs`;
- `compiler/comptime/reflection.gld` — reflection;
- `compiler/comptime/macro_expansion.gld` — гигиена макросов, origins;
- `compiler/comptime/perfect_hash.gld` — расширение текущего лимита 64 ключей.

Бюджеты:

- `compiler/core/input_budgets.gld` — из `src/input_budgets.rs`
  (токены/AST/type-traversal/CTFE-единицы на всю программу, не на модуль);
- `compiler/driver/process_budget.gld` — из `src/process_budget.rs`.

### Интерфейсы

Отдаёт: токены, AST и lowered IR агенту 1, диагностику с кодами и spans,
бюджетные счётчики всему pipeline. Потребляет: схемы intrinsic'ов агента 1,
проект и source reading агентов 2/4. Коды диагностики и spans — часть
контракта R4: смена кода требует differential receipt.

### Тесты на Golda

- Native `test` blocks в `compiler/syntax/*` и `compiler/comptime/*`:
  number/string edge cases, invalid UTF-8 policy, macro hygiene, бюджеты
  ровно-на-лимите accepted / +1 rejected.
- Фикстуры `selfhost/tests/syntax/` (весь valid/invalid corpus B0, сравнение
  tokens/parse decisions/diagnostics), `selfhost/tests/comptime/`
  (hygiene/effect/arity, generation limits, expansion dump),
  `selfhost/tests/budgets/` (multi-module amplification малыми лимитами).
- Мигрируемые Rust-источники: `tests/lexer_tests.rs`,
  `tests/input_budget_tests.rs`, `tests/phase3_budget_tests.rs`,
  `tests/declaration_runtime_tests.rs`, `tests/lazy_scalar_tests.rs`
  (lowering-случаи), внутримодульный `src/frontend_typed_ids_tests.rs`.

## 6. Агент 4 — host/runtime, оптимизаторы, production admission

**Профиль:** host runtime (R1), trust/оптимизаторы P7, Windows runtime.

**Этапы:** R1 (ведущий), R7 (runtime + baseline x86-64 стык), R8 (ведущий).

### Golda-файлы, которые создаёт и которыми владеет

Runtime (R1/R7) — консолидация `runtime/host/*.gld`, `runtime/host/*.s`
и R1-probe'ов `selfhost/r1/**/*.gld`:

- `runtime/host/linux.gld` — фасад Linux host-слоя;
- `runtime/host/windows.gld` — фасад Windows host-слоя;
- `runtime/host/argv.gld`, `runtime/host/environment.gld` — из
  `src/windows_context_x86.rs` и Linux context-примитивов;
- `runtime/host/file_io.gld`, `runtime/host/bulk_io.gld` — из
  `src/windows_file_x86.rs`, `src/host_runtime_x86.rs`;
- `runtime/host/directory.gld` — из `src/windows_directory_x86.rs`;
- `runtime/host/metadata.gld`, `runtime/host/random_io.gld` — из
  `src/windows_metadata_x86.rs`, `src/host_runtime_x86.rs`;
- `runtime/host/process.gld` — из `src/windows_process_x86.rs`;
- `runtime/host/clock.gld`, `runtime/host/publication.gld`,
  `runtime/host/source_io.gld`, `runtime/host/binary_wire.gld`,
  `runtime/host/utf8.gld` — по соответствующим R1-модулям и `src/host_runtime_x86.rs`;
- `runtime/allocator.gld`, `runtime/owned_buffer.gld`, `runtime/recoverable.gld` —
  grow/reuse/free и rollback частичных ресурсов на больших буферах;
- `runtime/scheduler.gld` — из `src/async_scheduler_x86.rs`, `src/windows_scheduler_x86.rs`;
- `runtime/channels.gld` — из `src/async_channels_x86.rs`;
- `runtime/threads.gld` — из `src/par_threads_x86.rs`;
- `runtime/soft_fma.gld` — integer-only Golda алгоритм из `src/soft_fma_x86.rs`
  (без C/Python/generated-Rust цепочки; emitter — агент 6).
- Генераторы Windows runtime: `selfhost/tools/generate_windows_*.gld` —
  Golda-версии текущих Python-генераторов `selfhost/tools/generate_windows_*.py`;
  до их готовности .s/.rs регенерация идёт существующими генераторами,
  и агент 4 отвечает за `--check` соответствие.

Оптимизаторы (R8) — из `src/ssa_opt.rs`, `src/sroa_escape.rs`, `src/egraph.rs`,
`src/scev.rs`, `src/loop_nest.rs`, `src/vectorizer.rs`, `src/regalloc.rs`,
`src/whole_prog.rs`, `src/supercompile.rs`, `src/futamura.rs`,
`src/superopt.rs`, `src/stoke.rs`, `src/cost_model.rs`, `src/tiers.rs`
(оптимизационные тиры и их оркестрация), `src/pgo_branch.rs`, `src/multiversion.rs`,
`src/across_await.rs`:

- `compiler/opt/canonicalize.gld` — канонизация/DCE (выделяется из `ssa_opt.rs`);
- `compiler/opt/ssa.gld`, `compiler/opt/sroa_escape.gld`, `compiler/opt/egraph.gld`;
- `compiler/opt/scev.gld`, `compiler/opt/loop_nest.gld`;
- `compiler/opt/vectorizer.gld`, `compiler/opt/regalloc.gld`;
- `compiler/opt/whole_prog.gld` — inlining/TCO/whole-program;
- `compiler/opt/supercompile.gld`, `compiler/opt/futamura.gld`;
- `compiler/opt/superopt.gld`, `compiler/opt/stoke.gld`;
- `compiler/opt/cost_model.gld`, `compiler/opt/tiers.gld`;
- `compiler/opt/pgo_branch.gld`, `compiler/opt/multiversion.gld`, `compiler/opt/across_await.gld`;
- `compiler/verify/admission.gld` — production-часть `src/trust.rs`: политики
  Legacy/Certified, admission rewrites и witness-счётчики. Независимую
  reference-семантику trust ведёт агент 7 в `oracles/trust_reference.gld`;
  агент 4 не использует оракул агента 7 как свой чекер «под капотом».

### Интерфейсы

Отдаёт: host primitives агенту 2 (loader) и агенту 5 (driver), optimizers
pipeline'у агента 5, runtime-аллокатор и OS-слой backend'у агента 6.
Потребляет: IR/visitors агента 1, бюджеты агента 3. Каждый pass обязан
проверять pre/post IR и инвалидировать revision'ы агента 1.

### Тесты на Golda

- Native `test` blocks в `runtime/host/*`, `runtime/*.gld` и `compiler/opt/*`.
- Фикстуры `selfhost/tests/runtime/` (Linux/Windows host: argv/env/env-lookup,
  file/dir/metadata/random IO, process launch/wait/capture, clock,
  publication, allocator grow/recoverable, scheduler/channels/threads),
  `selfhost/tests/opt/` (каждый pass отдельно: форма, счётчики admission,
  negative preconditions, fuzz-байт-в-байт против O0).
- Мигрируемые Rust-источники: `tests/host_runtime_tests.rs`,
  `tests/host_bulk_tests.rs`, `tests/allocator_runtime_tests.rs`,
  `tests/recoverable_allocator_tests.rs`, `tests/clock_runtime_tests.rs`,
  `tests/directory_runtime_tests.rs`, `tests/environment_runtime_tests.rs`,
  `tests/metadata_runtime_tests.rs`, `tests/random_io_runtime_tests.rs`,
  `tests/process_runtime_tests.rs`, `tests/scheduler_runtime_regression_tests.rs`,
  `tests/source_io_runtime_tests.rs`, `tests/std_os_linux_tests.rs`,
  `tests/dns_tests.rs`, `tests/hosts_resolution_tests.rs`,
  `tests/ip_address_parse_tests.rs`,
  `tests/linux_alloc_time_stage10_tests.rs`,
  `tests/linux_cwd_uname_tests.rs`, `tests/linux_epoll_timerfd_tests.rs`,
  `tests/linux_fd_io_tests.rs`, `tests/linux_file_stage4_tests.rs`,
  `tests/linux_getrandom_tests.rs`, `tests/linux_identity_tests.rs`,
  `tests/linux_inotify_stage8_tests.rs`, `tests/linux_inventory_tests.rs`,
  `tests/linux_ipv6_tests.rs`, `tests/linux_links_tests.rs`,
  `tests/linux_multicast_tests.rs`, `tests/linux_network_stage7_tests.rs`,
  `tests/linux_paths_meta_tests.rs`, `tests/linux_process_stage5_tests.rs`,
  `tests/linux_process_time_stage14_tests.rs`,
  `tests/linux_safe_wrapper_tests.rs`,
  `tests/linux_signal_wait_sched_tests.rs`,
  `tests/linux_socket_address_tests.rs`,
  `tests/linux_socket_nonblocking_tests.rs`,
  `tests/linux_specialized_stage8_tests.rs`,
  `tests/linux_sysinfo_sched_tests.rs`, `tests/linux_time_stage6_tests.rs`,
  `tests/linux_udp_addressed_tests.rs`,
  `tests/linux_vector_io_stage13_tests.rs`,
  `tests/linux_xattr_msg_tests.rs`, `tests/linux_xattr_stage8_tests.rs` и
  `tests/futex_v3_source_api.rs` (runtime-примитивы; verify-случаи futex —
  агент 1), `tests/windows_context_tests.rs`,
  `tests/windows_directory_tests.rs`, `tests/windows_file_tests.rs`,
  `tests/windows_memory_tests.rs`, `tests/windows_metadata_tests.rs`,
  `tests/windows_path_tests.rs`, `tests/windows_process_tests.rs`
  (реализация; native-исполнение подтверждает агент 6),
  `tests/p7_integration_tests.rs`, `tests/p7_witness_tests.rs`,
  `tests/p7_witness_expansion_tests.rs`, `tests/egraph_tests.rs`,
  `tests/optimizer_differential_tests.rs` (реализация pass'ов; независимый
  прогон — агент 7), `tests/magic_division_property_tests.rs`,
  `tests/loop_stack_cleanup_tests.rs`,
  `tests/fp_oracle_tests.rs` не мигрирует (это оракул агента 7);
  внутримодульный `src/futamura_typed_pool_tests.rs` — сюда же.

## 7. Агент 5 — интегратор: main, pipeline, manifest, bootstrap

**Профиль:** ведущий интегратор, семантика P4/P8, приёмка всех волн.

**Этапы:** R0 (manifest), R7 (driver/main), R10 (финальный gate), R11 (ведущий).

### Golda-файлы, которые создаёт и которыми владеет

- `compiler/main.gld` — CLI entry из `src/main.rs` и `src/lib.rs`
  (команды build/check/run/test/inspect/disasm/prove/fuzz/std/cpu/version
  по мере parity; без host-language launcher);
- `compiler/driver/pipeline.gld` — порядок фаз: budgets → syntax →
  semantic → IR → mandatory verify → opt → backend → format → publish;
- `compiler/driver/options.gld` — опции CLI и tier-политики (реализации
  tier'ов — агент 4, бюджеты — агент 3);
- `compiler/driver/commands.gld` — dispatch команд; каждая команда —
  тонкая обёртка над модулями владельцев зон;
- `compiler/driver/artifacts.gld` — координация артефактов на уровне
  driver (запись байтов — агент 6, publication — агент 2);
- `bootstrap/manifest.json` — seed manifest: hashes, target/ABI, опции,
  source revision, происхождение seed;
- `selfhost/manifest.json` — migration ledger: каждая строка
  B0-файла → Golda-файл, владелец, этап, статус, receipt. Ни один файл
  не удаляется из ledger, только повышается статус;
- `docs/*SELF_HOST*`, `docs/*BOOTSTRAP*` — решения по интерфейсам и
  cutover.

Агент 5 — единственный, кто правит `compiler/main.gld`,
`compiler/driver/pipeline.gld`, `compiler/driver/options.gld`,
`compiler/driver/commands.gld` и оба manifest. Владельцы зон передают
ему: точку входа модуля, сигнатуру, список тестов и receipt; интеграцию
в pipeline делает агент 5 отдельным коммитом после differential гейта зоны.

### Тесты на Golda

- Фикстуры `selfhost/tests/driver/pipeline.gld`-кейсов: сквозная сборка
  hello-world и примеров 14–17 на O0 и release tier через `main.gld`;
  команды, возвращающие Unsupported, обязаны быть явными, не тихими.
- Bootstrap-receipts G1/G2/G3 в `bootstrap/` (числа проверок фиксирует
  агент 7 своим драйвером; запись manifest — агент 5).
- Агент 5 не автор модульных случаев: `tests/compiler_tests.rs` как
  сквозной корпус ведёт агент 7 (драйвер/миграция), владельцы зон —
  свои случаи внутри него, агент 5 принимает только pipeline-гейт.

## 8. Агент 6 — backend’ы, форматы, target-матрица, платформенное исполнение

**Профиль:** P9/CI исполнение, QEMU/native evidence, механика gates.

**Этапы:** R7 (backend/format для G1), R9 (ведущий), R11 (платформенные прогоны).

### Golda-файлы, которые создаёт и какими владеет

- `compiler/backend/x86_64/lir.gld` — из `src/lir_x86_64.rs`;
- `compiler/backend/x86_64/emission.gld`, `compiler/backend/x86_64/abi.gld`,
  `compiler/backend/x86_64/relocations.gld`, `compiler/backend/x86_64/cpu_features.gld` —
  из `src/codegen_x86_64.rs` (baseline; расширения — отдельными файлами);
- `compiler/backend/x86_64/soft_fma_emit.gld` — emitter стыка с
  `runtime/soft_fma.gld` агента 4;
- `compiler/backend/aarch64/lowering.gld`, `compiler/backend/aarch64/emission.gld`,
  `compiler/backend/aarch64/abi.gld`, `compiler/backend/aarch64/lea.gld`,
  `compiler/backend/aarch64/relocations.gld` — из `src/codegen_aarch64.rs`;
- `compiler/backend/riscv64/lowering.gld`, `compiler/backend/riscv64/emission.gld`,
  `compiler/backend/riscv64/abi.gld`, `compiler/backend/riscv64/lea.gld`,
  `compiler/backend/riscv64/relocations.gld` — из `src/codegen_riscv64.rs`;
- `compiler/format/elf64.gld` — из `src/elf64.rs`;
- `compiler/format/pe64.gld` — из `src/pe64.rs`;
- `compiler/format/relocations.gld`, `compiler/format/image_writer.gld` —
  проверка переполнений и W^X на записи образа;
- `compiler/target/cpu.gld` — из `src/cpu.rs`;
- `compiler/target/target_policy.gld`, `compiler/target/isa_matrix.gld` —
  host×target×ISA×tier матрица как данные и проверки;
- `compiler/target/fp_policy.gld` — из `src/fp_policy.rs`;
- `runtime/page_mapping/x86_64.gld`, `runtime/page_mapping/aarch64.gld`,
  `runtime/page_mapping/riscv64.gld` — из `src/page_mapping_runtime_blobs.rs`
  и текущих `runtime/linux_page_mapping_*` (данные/клей; регенерация
  blob'ов — только через генератор зоны агента 4/6 по согласованию).

### Интерфейсы

Отдаёт: LIR→машинный код, ELF/PE образы pipeline'у агента 5, target policy
компилятору. Потребляет: IR/LIR агента 1, оптимизированный IR агента 4,
runtime-примитивы агента 4. Ограничения target'ов (например, scale без LEA)
фиксируются в `isa_matrix.gld`, а не молчаливыми Unsupported.

### Тесты на Golda

- Native `test` blocks в `compiler/backend/*`, `compiler/format/*`,
  `compiler/target/*`: encoding отдельных инструкций, relocations, ABI/SRET
  границы, переполнения образов.
- Фикстуры `selfhost/tests/backend/`, `selfhost/tests/format/`,
  `selfhost/tests/target/`; платформенные evidence-прогоны (native/QEMU)
  агент 6 готовит и публикует, агент 7 независимо сводит outcomes.
- Мигрируемые Rust-источники: `tests/aarch64_lea_subset_tests.rs`,
  `tests/riscv64_lea_subset_tests.rs`, `tests/p9_page_mapping_elf_tests.rs`,
  `tests/page_mapping_runtime_tests.rs`, `tests/fp_boundary_tests.rs`,
  `tests/fp_contract_tests.rs` (target-часть), `tests/artifact_runtime_tests.rs`
  (формат/байты; project driver — агент 2), `tests/support/windows_pe.rs`
  (Golda-версия PE-поддержки тестов). Linux/Windows runtime-сьюты агент 6
  не переписывает: он даёт им независимое исполнение (native/QEMU) и
  receipt'ы в `benchmarks/`/receipt JSON.

## 9. Агент 7 — независимые оракулы, Golda test driver, fuzz, bootstrap-проверки

**Профиль:** постоянный участник self-hosted этапа с R2. Зона строится
так, чтобы агент 7 мог проверять чужие модули, не правя их: свои
production-файлы он пишет только в `oracles/` и `selfhost/tools/`;
в файлы зон 1–6 и 5 он не вносит правок — его артефакт — воспроизводимый
несогласованный кейс владельцу зоны.

**Этапы:** R2 (property-тесты контейнеров), R3 (roundtrip/malformed corpus),
R10 (ведущий: oracles + полный test/tool parity), R11 (fresh-environment gate).

### Golda-файлы, которые создаёт и которыми владеет

Независимые оракулы (R10, работа с R2) — другие алгоритмы и представления,
чем production:

- `oracles/reference_eval.gld` — из `src/reference_eval.rs`;
- `oracles/oracle_vm.gld` — из `src/oracle_vm.rs` (VM не повторяет tree evaluator);
- `oracles/memory_oracle.gld` — из `src/memory_oracle.rs` (concrete
  object/byte/generation state против абстрактных фактов verifier'а агента 1);
- `oracles/oracle_capsule.gld` — из `src/oracle_capsule.rs`;
- `oracles/trust_reference.gld` — независимая reference-семантика `src/trust.rs`
  (production admission агента 4 не импортируется);
- `oracles/fp_reference.gld` — независимые FP ожидания;
- `oracles/reference_decoder.gld` — отдельный decoder для проверки
  encoder'ов агента 1 (не та же generated-реализация дважды).

Тестовый драйвер и corpus (R2–R10):

- `selfhost/tests/driver.gld` — Golda integration driver: запуск corpus,
  изоляция OS/FS/process, temp cleanup, expected-failure handling;
- `selfhost/tests/compare.gld` — сравнение outcomes по фазам
  (stdout/stderr bytes, full return, exit/signal, timeout, diagnostics);
- `selfhost/tests/compile_fail_runner.gld` — прогон compile-fail фикстур
  детерминированным child compiler'ом;
- `selfhost/tests/raw_ir_runner.gld` — raw malformed-IR кейсы через
  checked test builder/decoder path (случаи принадлежат зоне 1, драйвер — 7);
- `selfhost/tests/corpus_manifest.gld` — реестр кейсов: id, владелец,
  зона, ожидания; пустой реестр — fail, а не success;
- `selfhost/tools/fuzz.gld` — детерминированные генераторы и shrinking;
- `selfhost/tools/property.gld`, `selfhost/tools/metamorphic.gld` —
  property и metamorphic проверки с фиксированными seed'ами.

Инструменты и bootstrap-проверки (R10/R11) — Golda-версии текущих
Python/sh путей `selfhost/tools/*.py` и `benchmarks/*.py`, относящихся
к обязательным тестам/сборке:

- `selfhost/tools/bootstrap_check.gld` — проверка G1/G2/G3: rebuild, hashes,
  отсутствие запрещённых инструментов (trap executables);
- `selfhost/tools/bootstrap_rebuild.gld` — регламент пересборки seeds;
- `selfhost/tools/fresh_environment_check.gld` — сборка без cargo/rustc/
  Python/GCC в PATH (только seed + репозиторий);
- `selfhost/tools/benchmark_driver.gld` — Golda harness бенчмарков
  (внутренний; внешние сравнения Rust/C — только optional experiments);
- `selfhost/tools/release_report.gld` — отчёты и receipt JSON;
- `selfhost/tools/test_isolation.gld` — изоляция тестовых процессов.

### Интерфейсы

Отдаёт: verdict оракулов и драйвера (Agree/Disagree/Unsupported/Fuel/
ResourceLimit раздельно), воспроизводимые несогласованные кейсы владельцам
зон, bootstrap-receipt агенту 5. Потребляет: corpus всех зон и SIR codec
агента 1 — но только через spec протокола, не через production-код.

### Тесты на Golda

Агент 7 владеет не случаями, а средствами их исполнения и независимыми
ожиданиями:

- Native `test` blocks в `oracles/*` и `selfhost/tools/*` агента 7.
- Мигрируемые Rust-источники: `tests/oracle_vm_tests.rs`,
  `tests/memory_oracle_tests.rs`, `tests/fp_oracle_tests.rs`,
  `tests/p6_corpus_differential_tests.rs`,
  `tests/p6_observation_expansion_tests.rs`,
  `tests/p6_oracle_coverage_tests.rs`, `tests/p6_prepared_reuse_tests.rs`;
  `tests/compiler_tests.rs` — агент 7 ведёт миграцию корпуса и драйвер
  (кейсы остаются за владельцами зон); `tests/zz_stage14_debug.rs` агент 7
  аудирует: либо мигрирует как regression-кейс владельцу, либо закрывает
  с обоснованием в ledger. `tests/optimizer_differential_tests.rs` и
  `tests/safety_tests.rs` агент 7 прогоняет своим драйвером, но случаи и
  реализация pass'ов/правил — агенты 4 и 1 соответственно.

## 10. Сводная таблица общих файлов

| Общий файл/контракт | Владелец | Кто только читает/использует |
|---|---|---|
| `compiler/main.gld` | Агент 5 | Все (через pipeline) |
| `compiler/driver/pipeline.gld`, `options.gld`, `commands.gld` | Агент 5 | Все зоны |
| `selfhost/manifest.json`, `bootstrap/manifest.json` | Агент 5 | Все; строки своих файлов обновляет владелец зоны PR'ом |
| `compiler/ir/*.gld`, `compiler/ir/codecs.gld` | Агент 1 | Агенты 3, 4, 6, 7 |
| `schemas/intrinsics.gld`, `schemas/std_catalog.gld` | Агент 1 | Агенты 3, 4 |
| `compiler/core/ids.gld`, `string_pool.gld`, `slot_table.gld` | Агент 2 | Агенты 1, 3, 4, 6 |
| `compiler/core/input_budgets.gld` | Агент 3 | Весь pipeline |
| `compiler/target/isa_matrix.gld` | Агент 6 | Агенты 4, 7 |
| `oracles/*`, `selfhost/tests/driver.gld`, `compare.gld` | Агент 7 | Все зоны (только как проверка) |
| Receipts G1/G2/G3, fresh-environment verdict | Агент 7 считает, агент 5 записывает | Владелец этапа R11 |

## 11. Приложение: покрытие B0 production-файлов

Контрольный список для manifest (87 файлов; каждый обязан иметь строку
с владельцем, этапом и Golda-целью из разделов 3–9):

- Агент 1: `src/ast.rs`, `src/adt_generics.rs`, `src/traits.rs`,
  `src/dependent.rs`, `src/intrinsic_contracts.rs`, `src/std_catalog.rs`,
  `src/stdlib.rs`, `src/verified.rs`, `src/hw_safety.rs`,
  `src/async_safety.rs`, все `src/sir_*.rs` (16 файлов:
  `sir_byte_masks.rs`, `sir_descriptors.rs`, `sir_effects.rs`, `sir_init.rs`,
  `sir_layout.rs`, `sir_lifetime.rs`, `sir_loan_memory.rs`,
  `sir_memory_contracts.rs`, `sir_param_contracts.rs`, `sir_physical_abi.rs`,
  `sir_ranges.rs`, `sir_regions.rs`, `sir_scope_confinement.rs`, `sir_simd.rs`,
  `sir_types.rs`, `sir_verify.rs`).
- Агент 2: `src/typed_ids.rs`, `src/checked_arena.rs`.
- Агент 3: `src/span.rs`, `src/diag.rs`, `src/lexer.rs`, `src/ll1.rs`,
  `src/lazy_syntax.rs`, `src/frontend.rs`, `src/frontend_dependent.rs`,
  `src/frontend_v10.rs`, `src/frontend_v10_intrinsics.rs`,
  `src/comptime_mega.rs`, `src/comptime_binary.rs`, `src/input_budgets.rs`,
  `src/process_budget.rs`.
- Агент 4: `src/host_runtime_x86.rs`, `src/soft_fma_x86.rs`,
  `src/async_scheduler_x86.rs`, `src/async_channels_x86.rs`,
  `src/par_threads_x86.rs`, `src/windows_context_x86.rs`,
  `src/windows_directory_x86.rs`, `src/windows_file_x86.rs`,
  `src/windows_memory_x86.rs`, `src/windows_metadata_x86.rs`,
  `src/windows_path_x86.rs`, `src/windows_process_x86.rs`,
  `src/windows_scheduler_x86.rs`, `src/ssa_opt.rs`, `src/sroa_escape.rs`,
  `src/egraph.rs`, `src/scev.rs`, `src/loop_nest.rs`, `src/vectorizer.rs`,
  `src/regalloc.rs`, `src/whole_prog.rs`, `src/supercompile.rs`,
  `src/futamura.rs`, `src/superopt.rs`, `src/stoke.rs`, `src/cost_model.rs`,
  `src/tiers.rs`, `src/pgo_branch.rs`, `src/multiversion.rs`,
  `src/across_await.rs`, production-часть `src/trust.rs`.
- Агент 5: `src/lib.rs`, `src/main.rs`.
- Агент 6: `src/codegen_x86_64.rs`, `src/codegen_aarch64.rs`,
  `src/codegen_riscv64.rs`, `src/lir_x86_64.rs`, `src/elf64.rs`,
  `src/pe64.rs`, `src/cpu.rs`, `src/fp_policy.rs`,
  `src/page_mapping_runtime_blobs.rs`.
- Агент 7: `src/reference_eval.rs`, `src/oracle_vm.rs`,
  `src/memory_oracle.rs`, `src/oracle_capsule.rs`, reference-часть
  `src/trust.rs`.

Внутримодульные тесты B0: `src/frontend_typed_ids_tests.rs` — агент 3;
`src/futamura_typed_pool_tests.rs` — агент 4. Остальные `tests/*.rs`
распределены по разделам 3–9; `tests/compiler_tests.rs` — корпус агента 7
(драйвер/миграция) с кейсами владельцев зон.
