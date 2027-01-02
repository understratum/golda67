# R2 — acceptance ledger: containers, typed handles, safe compiler data

Состояние: `main` **c2e4627** (#263 смержен последним в R1-волне).
**Статус R2: НАЧАТ, не done.** В `main` нет ни одного R2-инкремента: нет `selfhost/core/`, нет Golda-контейнеров, нет тестов R2-контейнеров. Файл `tests/r2_mulhi_endian_cpu_tests.rs` назван по префиксу, но относится к R1 C5 (#272) и **не** является R2-доказательством.

Решения coordinator: журнал ветки `arena/2b627d7a-golda67`, `docs/AGENT_COORDINATION.md`, коммит `90878ef` (запись 2027-01-01 «РЕШЕНИЯ ВЛАДЕЛЬЦА»; read-only). D-R2 — в разделе 4.

## Правила evidence

- ✅ — доказано **merged**-артефактом: код, тест или gate в дереве `main`. Решение, план или незавершённая ветка ✅ не дают.
- ◐ — частично: есть merged-часть для узкой области, остаток назван в строке. Например, фиксированные внутренние структуры компилятора без Golda-API.
- ❌ — открыто: нет доказательства или код прямо содержит фиксированный предел, который план требует убрать.
- Для R2 ✅ не ставится по R1-артефактам, если они не закрывают пункт R2. Тесты P8 по буферам — это доказательство только для буферов и слайсов, не для контейнеров.

## 1. Действия плана §R2

| # | Действие (план §R2) | Доказательство в `main` | Итог |
|---|---|---|---|
| A1a | Golda `Vec` | Нет. Golda-API для растущей коллекции отсутствует; есть только слайсы и `OwnedBuf` (P8, #258–#262) | ❌ |
| A1b | string/byte builder | Нет. Есть только строковые литералы и `str`/`bytes` (SOURCE_IO, R1) | ❌ |
| A1c | string interner | Нет Golda-API. Внутренние таблицы строк в B0 (`sir` strings) не являются Golda-контейнером | ❌ |
| A1d | maps/sets | Нет Golda-API. `PERFECT_HASH_MAX_KEYS` (`src/input_budgets.rs:33`) — бюджет компилятора, не карта для Golda-кода | ❌ |
| A1e | worklists | Нет Golda-API. Внутренние worklist в `src/sir_lifetime.rs` и `src/sir_init.rs` — Rust, не доступны Golda | ❌ |
| A1f | bitsets | Нет Golda-API. Внутренние `Vec<u64>`-битсеты в `src/sir_lifetime.rs:259–261`, `src/sir_init.rs:459–598` — масштабируемые, но Rust-only | ❌ |
| A1g | typed arenas | Нет. Существуют только фиксированные `std.heap.word_arena` и `std.heap.ticket_arena` (`src/std_catalog.rs:3523`, `:3793`) — ёмкость задаётся при `init`, тип не параметризован | ❌ |
| A1h | revisions / generations | ◐. В B0 есть revision слотов компилятора (`SlotTable`, P3 C1/C2, #192) и generation у дескрипторов памяти (`src/sir_memory_contracts.rs`, `Descriptor.generation`). Golda-уровня revision для коллекций нет | ◐ |
| A1i | checked arithmetic | ◐. Checked-операции и ширины есть (A2 срезы 1–1c, #270/#271; `tests/r1_bit_width_tests.rs`). Полный checked/wide слой и разделение ширин — R2 A2 (zone), не смержен | ◐ |
| A2 | Зафиксировать reallocation/borrow invalidation; callbacks/iterators не держат указатель через grow; handles связаны с owner/revision | ◐. Для `OwnedBuf` и слайсов: P8 D1–D7 (`docs/SPEC.md` §3.1b), source-level тесты grow/free/escape/alias/defer, смержены (#258–#262). Для Golda-коллекций, callbacks и итераторов — нет. Handle с owner/revision на уровне Golda — нет | ◐ |
| A3 | Убрать фиксированные masks на 127 объектов: scalable bitsets/IDs, sparse/dense | ❌. Маски на 127/128 объектов остаются в `src/sir_lifetime.rs:1382`, `:1388`, `:1409`, в `src/sir_byte_masks.rs`, `src/sir_memory_contracts.rs`, `src/sir_loan_memory.rs`, `src/sir_regions.rs`. Полный список — раздел 3 | ❌ |
| A4 | Wide arithmetic для 128-bit interval/proof operations и FP integer algorithms | ◐. Merged: runtime `mul_hi64`/`umul_hi64` (#272, #274) — 64×64→hi64, проверен против i128/u128 spec. 128-bit interval/proof операции не реализованы | ◐ |
| A5 | Разделить semantic integer width, physical storage width, serialized width | ❌. Разделения в merged-дереве нет. R1 #265/#270 замерили ширины примитивов, но не ввели отдельные типы/слои ширины | ❌ |

## 2. Критерии выхода (план §R2, «Выход»)

| # | Критерий | Доказательство в `main` | Итог |
|---|---|---|---|
| X-1 | property/random/negative тесты на коллекции и revisions | Нет тестов на коллекции (их нет). Negative/property-тесты P8 существуют только для буферов и слайсов (`tests/slice_call_alias_tests.rs`, `tests/lifetime_tests.rs`) | ❌ |
| X-2 | большие IR/object sets за текущими малыми порогами | Нет. Пороги на месте: 127/128 объектов (`src/sir_lifetime.rs:1382`, `:1388`, `:1409`), 262_144 полей (`src/sir_lifetime.rs:1421`, `src/sir_regions.rs:143`, `:218`), 64 в `sir_param_contracts.rs:126` (предел 63 параметров), `DENSE_MAX_VALUES` 256 (`src/superopt.rs:3269`) | ❌ |
| X-3 | overflow и invalidation не дают silent wrap/alias | ✅. Доказательство: guard `f.params.len()>63` → E0901 «origin parameter budget exceeded (63)» в `sir_regions::verify` (`src/sir_regions.rs:260`, внутри цикла `for f in &p.funcs` из `:258`) доминирует все битовые сдвиги параметров: `1u128<<(2*i+1)`/`(2*i+2)` на `:271` и `:192–193`. Эти сдвиги достижимы только после `:260` (раньше — ранний `return Ok` на `:255` без анализа, сдвигов нет). Измерение (CI run 53203125505, head b55cb09): N=1,2,31,62,63 → `ok`; N=64,65,70,127,128 → `compile_err` `E0901`. Пин: `tests/r2_regions_param_width_tests.rs` (PR #288). Для буферов P8 merged (#258–#262). |
| X-4 | выход за явно выделенные ресурсы диагностируется, не proof | ◐. Бюджеты компилятора → E0905 (#273, `src/input_budgets.rs` `resource_diagnostic`). Для новых R2-контейнеров диагностики нет (их нет) | ◐ |

## 3. Инвентаризация фиксированных лимитов B0

Цель — список всех фиксированных лимитов, которые R2 должен убрать или перевести в диагностируемый бюджет. Номера строк — в `main` c2e4627. Колонка «R2-механизм» — какой пункт R2 (A1–A5, X-2) заменяет лимит. Если механизма нет в плане, так и написано.

### 3.1. Маски на объекты (u128) — главный предел A3

| Файл:строка | Назначение лимита | R2-механизм |
|---|---|---|
| `src/sir_lifetime.rs:1382` | owner-fact budget 128: каждый линейный owner-поле получает бит `1u128<<count` | A3: scalable bitset по owner-фактам; X-4 диагностика |
| `src/sir_lifetime.rs:1388` | memory-place budget: `cells>=128` → «127 local/temp objects» (бит `1u128<<cells`) | A3: scalable object IDs (sparse/dense); typed object handles (A2/D2) |
| `src/sir_lifetime.rs:1409` | `while cells<128` — резерв «spare» объектов для вызовов с аллокацией | A3: ленивое выделение объектов без фиксированного пула |
| `src/sir_lifetime.rs:14`, `:28`, `:92`, `:95`, `:104` | struct `Value` (`shared`, `loans`, `places`, `reads`, `moves`, `length_*` — все `u128`), `State`, `owner_mask` | A3: общий bitset-тип с динамической шириной |
| `src/sir_lifetime.rs:368`, `:1227`, `:1289`, `:1389` | сдвиги `1u128<<cell|i` для записи в place-маску | A3 (тот же тип) |
| `src/sir_byte_masks.rs:31`, `:64`, `:68`, `:71` | маски объектов `u128`, `1u128<<object` по `ranges`; предел унаследован от `cells<128` | A3 |
| `src/sir_byte_masks.rs:21` | `initialized-byte fact budget` 1_000_000 байт — порог объёма байт | X-2/X-4: бюджет с диагностикой (не маска) |
| `src/sir_memory_contracts.rs:14`, `:187`, `:195`, `:322`, `:330`, `:898` | `Argument.loans`/`shared` `u128`; `reachable & (1u128<<i)` по `memory.cells`; sentinel `u128::MAX`; `retire_*(objects:u128)`; `owner_argument(object:u128)` | A3 |
| `src/sir_loan_memory.rs:26`, `:66` | `after_free(may_live:u128, targets:u128)`, `retire(objects:u128)` | A3 |
| `src/sir_regions.rs:7`, `:9`, `:189–193`, `:271` | `FRAME:u128=1`; `Fact{value,memory:u128}`; параметры кодируются битами `2*i+1`, `2*i+2`. **Предел 63 параметров = guard в `verify` (`:260`) + измерение (X-3 ✅)**; «битсет на параметр» — будущая работа A3/X-2, не блокер X-3 | A3 + X-3: битсет на параметр и явный guard/диагностика |
| `src/sir_regions.rs:218`, `:143` | `origin storage-fact budget` 262_144 qwords (E0901) и SIMD origin-transfer 262_144 | X-2: бюджет с E0905 (ресурс), не E0901 |
| `src/sir_lifetime.rs:1421` | `aggregate field fact budget` 262_144 | X-2 |
| `src/sir_param_contracts.rs:126` | `f.params.len()>63` → контракт не строится (`Ok(None)`) | A3: снять предел 63 через битсет |

Проверки, которые не являются маской и не входят в предел A3: `src/frontend.rs:145`, `:331–332` (`const_context: u128` — это счётчик с `checked_add`, а не битовая маска); `src/trust.rs:2946–2947`; `src/lexer.rs:822–847` (арифметика `u128` при разборе литералов с `checked_*`).

Внутренние `Vec<u64>`-битсеты (`src/sir_lifetime.rs:259–261`, `src/sir_init.rs:459–598`) уже масштабируемы; они не лимитируют, но и не доступны Golda.

### 3.2. Прочие фиксированные пороги компилятора

| Файл:строка | Назначение | R2-механизм |
|---|---|---|
| `src/input_budgets.rs:21–65` | Бюджеты входа: токены 8 000 000 (`:21`), байты исходника 16 MiB (`:22`), AST 4 000 000 (`:23`), nesting 512 (`:24`), macro output/capture 64 MiB (`:25–26`), CTFE work 20 000 000 (`:27`), repeat clone 64 MiB (`:32`), perfect-hash keys 100 000 (`:33`), `.gld` 16 MiB (`:44`), импорты: агрегат 64 MiB (`:45`), модули 1024 (`:46`), глубина импорта 64 (`:47`), PGO 16 MiB (`:57`), program output 16 MiB (`:65`) | X-2: поднять пороги через scalable контейнеры; X-4: E0905 |
| `src/futamura.rs:30`, `:32` | `MAX_FUTAMURA_CFG_STATES` 512; `MAX_STATE_MAGNITUDE` 1 000 000 | A3/X-2 (sparse states) |
| `src/superopt.rs:3269`, `:3271` | `DENSE_MAX_VALUES` 256; `DENSE_MAX_SEGMENT` 16 — граница dense-представления | A3: sparse/dense по измерению (A7 measurement в R2) |
| `src/tiers.rs:26`, `:27` | `FUNCTION_CACHE_ENTRY_CAP` 2048; `FUNCTION_CACHE_BYTE_CAP` 64 MiB | A1/A6: storage foundation (Vec/arenas) |
| `src/trust.rs:4056`, `:4076` | `LEA_NORM_CAP` 64 термов; при превышении — `None` (молчаливый отказ нормализации) | X-4: диагностика вместо тихого отказа; A1 worklist |
| `src/sir_param_contracts.rs:7` | `MAX_OPS` 512 | X-2 |
| `src/lazy_syntax.rs:8` | `MAX_DEPTH` 128 | X-2 |
| `src/frontend.rs:5804`, `:5968`, `:6018`, `:6911`, `:8164`, `:8365`, `:8735` | `params.len() > 128`, `body_src.len() > 8192` — ограничения дженериков/шаблонов | X-2 |
| `src/std_catalog.rs:3523`, `:3793` | `std.heap.word_arena_init`, `ticket_arena_init` — фиксированная ёмкость, тип не параметризован | A1g: typed arenas (A6) |
| `src/process_budget.rs:18` | `READ_BUFFER_SIZE` 8192 | A1: bulk/builder; R1 потоковые копии уже есть |
| `src/par_threads_x86.rs:33` | `PAR_MAX_WORKERS` 64 | вне R2 (threads — R1 P-13, вне exit) |
| `src/pe64.rs:56` | `IMPORT_COUNT` 34 — фиксированная таблица импортов PE | вне R2 (Windows, R1 C3/C4) |
| `selfhost/r0/capabilities.json:170`, `selfhost/r1/capabilities.json:170` | «current 127-object solver budget» — текст в замороженных R0/R1 манифестах | не редактировать (R0/R1 frozen); R2 получает новый receipt |

Важно: пункты 3.2 `superopt`, `futamura`, `trust`, `tiers` — не маски, но они тоже ограничивают «большие IR/object sets» (X-2). Их надо переводить в диагностируемый бюджет, а не убирать молча.

## 4. Решения D-R2 (coordinator, `90878ef`)

| # | Решение | Текущее состояние в `main` | Итог |
|---|---|---|---|
| D1 | Код core — transitional `selfhost/core/*.gld` + receipts; финальное `compiler/core/` при миграции | `selfhost/core/` отсутствует | ❌ |
| D2 | Handles связаны с owner+revision (не голый ID) | Compiler-internal `SlotTable` owner+revision (#192). Golda-handles нет | ◐ |
| D3 | Рост коллекции инвалидирует представления fail-closed | Для буферов и слайсов — P8 (#258–#262). Для коллекций — нет | ◐ |
| D4 | Исчерпание ресурса — явная диагностируемая ошибка, не proof | E0905 для бюджетов компилятора (#273). Для R2-контейнеров — нет | ◐ |
| D5 | A2 pins promotion/shift (#270/#271) не регрессируют | Пины смержены: `tests/r1_bit_width_tests.rs`. Условие постоянное | ✅ |

## 5. Итоги

- Всего строк: 22 (действия 13, критерии выхода 4, решения D-R2 5).
- ✅: 2 (D5, X-3). ◐: 8. ❌: 12.
- R2 **не done** и даже не в работе по инкрементам: ни одна R2-строка действия не закрыта полностью.
- Первые кандидаты на R2-инкременты по ❌ с наибольшим охватом: A3 (127-маски, 12+ файлов) и A1g (typed arenas вместо фиксированных `word_arena`/`ticket_arena`). Для A3 сначала нужен тест на X-3 (`sir_regions.rs:271`, ≥63 параметров).

## 6. R1-хвосты на учёте (не блокируют R2)

По решению coordinator (`90878ef`) хвосты R1 остаются на учёте и R2 не блокируют. Полный список — в [GOLDA_R1_ACCEPTANCE.md, §6](GOLDA_R1_ACCEPTANCE.md):

- Windows integrated driver и Windows path/identity binding (C1, C4, E-1).
- Stack probe для фреймов >2 MiB; приёмка больших inputs (C2, E-7 — ❌ в R1).
- Windows: `host_chmod` (E0902), clock, stdout/stderr capture (P-8, P-11, E-5).
- Child environment policy и pipe streaming (P-2, P-4).
- `bit_reverse` на runtime-операндах (C5).
- Свежие signed receipts без stale `images:208` (C3).

Связь с R2: E-7 (большие inputs) и stack probing по смыслу относятся к X-2; их закрытие в R2 не заявляется.
