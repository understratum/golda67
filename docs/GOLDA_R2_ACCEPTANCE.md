# R2 — acceptance ledger: containers, typed handles, safe compiler data

Состояние: `main` **988c69b** (после #296; аудит статусов по смерженным #277–#296; #284 maps открыт, не в main).
**Статус R2: НАЧАТ, не done.** В `main` есть R2-инкременты: `selfhost/core/` (storage, vector, arena, byte_builder, interner, project_bits, arith) с `receipt.json`, тесты `tests/r2_*` и `tests/interner_core_tests.rs`. Ни одна строка действия не закрыта полностью (✅ у действий нет). Файл `tests/r2_mulhi_endian_cpu_tests.rs` назван по префиксу, но относится к R1 C5 (#272) и **не** является R2-доказательством.

Решения coordinator: журнал ветки `arena/2b627d7a-golda67`, `docs/AGENT_COORDINATION.md`, коммит `90878ef` (запись 2027-01-01 «РЕШЕНИЯ ВЛАДЕЛЬЦА»; read-only). D-R2 — в разделе 4.

## Правила evidence

- ✅ — доказано **merged**-артефактом: код, тест или gate в дереве `main`. Решение, план или незавершённая ветка ✅ не дают.
- ◐ — частично: есть merged-часть для узкой области, остаток назван в строке. Например, фиксированные внутренние структуры компилятора без Golda-API.
- ❌ — открыто: нет доказательства или код прямо содержит фиксированный предел, который план требует убрать.
- Для R2 ✅ не ставится по R1-артефактам, если они не закрывают пункт R2. Тесты P8 по буферам — это доказательство только для буферов и слайсов, не для контейнеров.

## 1. Действия плана §R2

| # | Действие (план §R2) | Доказательство в `main` | Итог |
|---|---|---|---|
| A1a | Golda `Vec` | ◐. `selfhost/core/vector.gld` (#283; `R2VecHandle{owner,revision,index}`, `r2_vec_push/get/set/free`; #292 `r2_vec_reserve` transactional). Нативные O0/O2 трассы с ростом и stale-проверкой: `tests/r2_p8_real_driver_tests.rs`. Engine-ноги (reference_eval, oracle_vm) — `Unsupported` (measured, `docs/GOLDA_R2_P8_CONTOUR.md`). Итераторов и callbacks нет | ◐ |
| A1b | string/byte builder | ◐. `selfhost/core/byte_builder.gld` (#283, `r2_builder_*`; рост между capacity бьёт revision, C11). Интернер построен на нём (#287). Текстового builder API для форматирования в Golda-коде нет. Engine-ноги `Unsupported` | ◐ |
| A1c | string interner | ◐. Golda-интернер (#280, `selfhost/core/interner.gld`) с checked `StringHandle{owner,revision,index}`, переведён на byte builder (#287). **Known limitation про raw `StringView.data` закрыт**: `StringView` — copyable descriptor, `view_byte` ревалидирует handle и таблицу записей (`interner.gld:6`, `:354`; `selfhost/core/README.md:135,178`; `receipt.json:16`). Тесты: `tests/interner_core_tests.rs` (suite на всех tier), `tests/r2_p8_real_driver_tests.rs` (stale/forged). Остаток (`receipt.json` `known_limitations`): поиск линейный по length-prefixed записям; maps/sets не сходятся (#284 не смержен) | ◐ |
| A1d | maps/sets | Нет. PR #284 открыт, не смержен; в `selfhost/core/` map/set нет. `PERFECT_HASH_MAX_KEYS` (`src/input_budgets.rs:33`) — бюджет компилятора, не карта для Golda-кода | ❌ |
| A1e | worklists | Нет Golda-API. Упоминание worklist в `selfhost/core/project_bits.gld:277` — только комментарий. Внутренние worklist в `src/sir_lifetime.rs` и `src/sir_init.rs` — Rust | ❌ |
| A1f | bitsets | ◐. Golda-битсет `selfhost/core/project_bits.gld` (#291 «Bits container 10/10 at -O0…-O3 + R-B1»; `project_bits_set/clear/next_set/count`). Компилятор его не использует: битовые маски B0 (`sir_lifetime`, `sir_byte_masks`, `sir_memory_contracts`) не заменены (A3); loader colour migration измерена и отложена (#291) | ◐ |
| A1g | typed arenas | ◐. `selfhost/core/arena.gld` (#283; `R2ArenaHandle{owner,revision,index,words}`, alloc/clear/free, revision bump). Ёмкость задаётся при init, элемент — число слов, не тип. Фиксированные `std.heap.word_arena_init` / `ticket_arena_init` остаются (`src/std_catalog.rs:3523`, `:3793`) | ◐ |
| A1h | revisions / generations | ◐. Golda-уровень revision теперь есть у vec/builder/arena (#283) и интернера (#280, #287). В B0 — revision `SlotTable` (P3 C1/C2, #192) и `Descriptor.generation` (`src/sir_memory_contracts.rs`). Revision у bitsets и maps нет | ◐ |
| A1i | checked arithmetic | ◐. Merged: checked i64 `div/mod/add/sub/mul` (#278, `selfhost/core/arith.gld:7–45`); checked u64 и wide 64×64→128 `wide_mul_u64`, `wide_add_u128` (#289, `arith.gld:71–104`; `tests/r2_arith_u64_tests.rs`, с пином engine-пробелов); spec-exact `@overflow_*/@wrap_*` (#285); u64 checked деление `chk_div_u64`/`chk_mod_u64` restoring-алгоритмом (#293, `arith.gld:124–189`); знаковые wide `wide_mul_i64`, `wide_add_i128` (`arith.gld:190–202`, #296). Полного wide-деления 128 бит и разделения ширин (A5) нет | ◐ |
| A2 | Зафиксировать reallocation/borrow invalidation; callbacks/iterators не держат указатель через grow; handles связаны с owner/revision | ◐. Рост/free/reinit инвалидируют представления fail-closed у vec/builder/arena/interner (`docs/GOLDA_R2_P8_CONTOUR.md`, C1, C2, C4, C11 agree); stale/forged — `tests/r2_p8_real_driver_tests.rs`. Не закрыто: C5 DIVERGE (forged correct-revision handle принимается — публичные поля), C6 DIVERGE (forged overlapping arena handle), C10 DIVERGE (revision overflow retires vec lifecycle); callbacks/iterators нет. P8 D1–D7 (#258–#262) — для буферов | ◐ |
| A3 | Убрать фиксированные masks на 127 объектов: scalable bitsets/IDs, sparse/dense | ❌. Маски на 127/128 остаются (проверено в `76339e3`): `src/sir_lifetime.rs:1382`, `:1388`, `:1409`; `src/sir_byte_masks.rs`; `src/sir_memory_contracts.rs`; `src/sir_loan_memory.rs`; `src/sir_regions.rs:271`. Typed IDs интернера (#280) — часть зоны A3, но масок не убирают. Полный список — раздел 3 | ❌ |
| A4 | Wide arithmetic для 128-bit interval/proof operations и FP integer algorithms | ◐. Merged: runtime `mul_hi64`/`umul_hi64` (#272, #274) — 64×64→hi64, проверен против i128/u128 spec. Golda `wide_mul_u64` и `wide_add_u128` (#289, `arith.gld:98–104`), знаковые `wide_mul_i64`, `wide_add_i128` (#296, `arith.gld:190–202`). Wide-деления 128 бит и 128-bit interval/proof операции не реализованы | ◐ |
| A5 | Разделить semantic integer width, physical storage width, serialized width | ❌. Разделения в `main` нет: в `src/` нет типов `SemanticWidth`/`StorageWidth`/`SerializedWidth`; #281 — design без реализации. R1 #265/#270 замерили ширины примитивов | ❌ |

## 2. Критерии выхода (план §R2, «Выход»)

| # | Критерий | Доказательство в `main` | Итог |
|---|---|---|---|
| X-1 | property/random/negative тесты на коллекции и revisions | ◐. Negative matrix и seeded random walks (stale/forged/double/retired, GR = рост) — `tests/r2_p8_model_tests.rs`, но на Rust-модели P8. Нативные трассы на реальном core (vec growth stale, interner stale/forged, C1–C11) — `tests/r2_p8_real_driver_tests.rs`, фиксированные последовательности, не property/random. Property/random на реальном Golda core API нет; engine-ноги Unsupported | ◐ |
| X-2 | большие IR/object sets за текущими малыми порогами | ❌. Пороги на месте (проверено в `76339e3`): 127/128 объектов (`src/sir_lifetime.rs:1382`, `:1388`, `:1409`), 262_144 полей (`src/sir_lifetime.rs:1421`, `src/sir_regions.rs:218`), предел 63 параметров (`src/sir_regions.rs:260`; `src/sir_param_contracts.rs:126`), `DENSE_MAX_VALUES` 256 (`src/superopt.rs:3269`). #282 добавил измерение (`selfhost/r2/scale/ladder.json`) и gates, но пороги не подняты | ❌ |
| X-3 | overflow и invalidation не дают silent wrap/alias | Доказательство: guard `f.params.len()>63` → E0901 «origin parameter budget exceeded (63)» в `sir_regions::verify` (`src/sir_regions.rs:260`, внутри цикла `for f in &p.funcs` из `:258`) доминирует все битовые сдвиги параметров: `1u128<<(2*i+1)`/`(2*i+2)` на `:271` и `:192–193`. Эти сдвиги достижимы только после `:260` (раньше — ранний `return Ok` на `:255` без анализа, сдвигов нет). Измерение (CI run 53203125505, head b55cb09): N=1,2,31,62,63 → `ok`; N=64,65,70,127,128 → `compile_err` `E0901`. Пин: `tests/r2_regions_param_width_tests.rs` (PR #288). Для буферов P8 merged (#258–#262). | ✅ |
| X-4 | выход за явно выделенные ресурсы диагностируется, не proof | ◐. Бюджеты компилятора → E0905 (#273, `src/input_budgets.rs` `resource_diagnostic`). R2-контейнеры возвращают явные коды статуса (`-61`, `-22`, `-75`; интернер `-18`, `-116`; C8/C9 в `docs/GOLDA_R2_P8_CONTOUR.md`), но это не compiler-диагностика; C9 partial; переполнение ревизии vec — DIVERGE (C10) | ◐ |

## 3. Инвентаризация фиксированных лимитов B0

Цель — список всех фиксированных лимитов, которые R2 должен убрать или перевести в диагностируемый бюджет. Номера строк сверены с `main` 76339e3 для ключевых пунктов (маски 1382/1388/1409, пороги 1421, `sir_regions` 218/260/271, `sir_param_contracts` 126, `std_catalog` 3523/3793, `superopt` 3269, `input_budgets` 33, `sir_byte_masks` 21, `futamura` 30, `trust` 4056, `lazy_syntax` 8, `pe64` 56, `process_budget` 18, `par_threads_x86` 33); остальные номера — по c2e4627 и не перепроверялись. Колонка «R2-механизм» — какой пункт R2 (A1–A5, X-2) заменяет лимит. Если механизма нет в плане, так и написано.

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
| `src/sir_param_contracts.rs:126` | `f.params.len()>63` или параметр `Array`/`I64x4`/`F64x4` → контракт не строится (`Ok(None)`) | A3: снять предел 63 через битсет |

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
| D1 | Код core — transitional `selfhost/core/*.gld` + receipts; финальное `compiler/core/` при миграции | `selfhost/core/` есть в `main`: `storage, vector, arena, byte_builder, interner, arith, project_bits, native_tests.gld`; `selfhost/core/receipt.json`, `README.md` (#278, #283, #287, #289, #291) | ✅ |
| D2 | Handles связаны с owner+revision (не голый ID) | ◐. Handles несут owner+revision у vec, arena, builder, interner (`R2VecHandle`, `R2ArenaHandle`, `StringHandle`). Но C5 DIVERGE: handle — plain struct с публичными полями, forged correct-revision handle принимается (`docs/GOLDA_R2_P8_CONTOUR.md`, C5) | ◐ |
| D3 | Рост коллекции инвалидирует представления fail-closed | ◐. Рост бьёт revision и даёт stale (C11 agree у vec/builder/interner, `r2_p8_real_driver_tests.rs`). Остаток: C10 DIVERGE (vec overflow retires lifecycle), in-capacity push без bump (DIVERGE vs model, индексы стабильны). Для bitsets и maps — нет | ◐ |
| D4 | Исчерпание ресурса — явная диагностируемая ошибка, не proof | ◐. E0905 для бюджетов компилятора (#273). Для R2-контейнеров — явные коды статуса (`-75` overflow и т.п.), C8/C9 agree, но не compiler-диагностика и не proof-гарантия; C10 DIVERGE | ◐ |
| D5 | A2 pins promotion/shift (#270/#271) не регрессируют | Пины смержены: `tests/r1_bit_width_tests.rs`. Условие постоянное | ✅ |

## 5. Итоги

- Всего строк: 22 (действия 13, критерии выхода 4, решения D-R2 5).
- ✅: 3 (D5, X-3, D1). ◐: 14. ❌: 5 (A1d, A1e, A3, A5, X-2).
- R2 **не done**, но в работе: инкременты в `main` есть (`selfhost/core/`, `tests/r2_*`, #278–#296), и часть действий и решений уже ◐/✅. Ни одна строка действия не ✅ (действия A1–A5 — ◐ или ❌).
- Первые кандидаты на R2-инкременты по ❌: A3 (127-маски, 12+ файлов), X-2 (пороги), A1d (после merge #284), A1e (worklist-контейнер), A5 (разделение ширин). Пин-тесты, которых не хватает для смены статуса, — предложения в PR body этого среза.

## 6. R1-хвосты на учёте (не блокируют R2)

По решению coordinator (`90878ef`) хвосты R1 остаются на учёте и R2 не блокируют. Полный список — в [GOLDA_R1_ACCEPTANCE.md, §6](GOLDA_R1_ACCEPTANCE.md):

- Windows integrated driver и Windows path/identity binding (C1, C4, E-1).
- Stack probe для фреймов >2 MiB; приёмка больших inputs (C2, E-7 — ❌ в R1).
- Windows: `host_chmod` (E0902), clock, stdout/stderr capture (P-8, P-11, E-5).
- Child environment policy и pipe streaming (P-2, P-4).
- `bit_reverse` на runtime-операндах (C5).
- Свежие signed receipts без stale `images:208` (C3).

Связь с R2: E-7 (большие inputs) и stack probing по смыслу относятся к X-2; их закрытие в R2 не заявляется.
