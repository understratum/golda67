# R0 — baseline и проверенные границы B0

Дата: 2026-11-28. Рабочая ветка: `arena/71fcdfe9-golda67`.

**Исторический receipt R0:** после начала R1 исходники изменились; для текущего
checkout используется [новый regression receipt](GOLDA_R1_DECLARATIONS.md).
Current expectations теперь в `selfhost/r1/capabilities.json` (Linux allocator
reuse исправлен); воспроизведение ниже относится к историческому R0 checkout.
Старый R0 freshness check на изменённом checkout закономерно сообщает stale,
а не удостоверяет новую реализацию старым запуском.

R0 фиксирует исходную точку полного rewrite, а **не завершение rewrite или P4**.
Compiler/verifier/runtime в этом этапе не менялись; mandatory gates не отключались.
R0 baseline завершён: 287/287 records воспроизведены, freshness checker прошёл.
R1–R11 остаются впереди. Временный B0 — существующая Rust implementation.

## Воспроизведение

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --output tmp_bench/r0_final \
  --summary docs/GOLDA_R0_BASELINE.json
python3 selfhost/tools/r0_verify.py tmp_bench/r0_final/receipt.json
```

С обычным toolchain: `--cargo cargo`. Здесь использован локальный Rust 1.100.1,
`RUSTFLAGS='-C linker=cc -C linker-features=-lld'`, `RUST_MIN_STACK=16777216`.
Runner добавляет каталог заданного cargo в PATH; переменные можно задать явно.
Сборки incremental, **не clean-build benchmark**. Runtime probes исполняются
в отдельных временных cwd; outputs не попадают в исходники.

`--no-build-tests` — discovery, checker не принимает его за полный baseline.
Python tools — временная B0-инфраструктура, не финальная реализация. Все четыре
новых `.py` внесены в retirement ledger с Golda destinations R10–R11.

## Результаты итогового запуска

| Gate | Результат |
|---|---|
| Fresh cargo debug/release build | Оба profile и benchmark examples собраны |
| Debug tests | 563 passed, 0 failed, 0 ignored (559 tests + 4 doctests) |
| Release tests | 563 passed, 0 failed, 0 ignored |
| Полный runner | 287 records, 0 unexpected outcomes; sources стабильны |
| Hash receipt | 169 source hashes, debug/release binary hashes |
| LL(1) | 127 nonterminals, 346 productions, 1412 cells, 0 conflicts |
| `prove` | 131 681 finite bitvector theorem cases в каждом B0 profile |
| `fuzz 32` | 32/32 O0/O3/native comparisons в каждом B0 profile |
| Compatibility examples | Все 17 numbered examples собираются O3 |
| Golda built-in tests | 40 исполнений test cases: (2 + 4 + 4) × четыре tiers |
| Runner negative tests | 10 passed; discovery/timeout/error/ignored/stale/missing не принимаются |
| Старый Python harness | 3 passed |
| Benchmark | 726 samples, 12 summary rows, mandatory checks включены |
| Receipt checker / inventory `--check` | Оба прошли |

`0 unexpected outcomes` включает ожидаемые language/runtime ограничения ниже,
а не означает, что все 287 subprocesses должны вернуть ноль.

## Что зафиксировано

- [Compact receipt](GOLDA_R0_BASELINE.json): точные результаты subprocesses,
  source/binary/stream hashes, окружение, durations, benchmark summary.
- `tmp_bench/r0_final/receipt.json`: raw stdout/stderr, argv, checks каждого child.
  Ignored raw receipt имеет SHA-256 в compact receipt; бинарники не коммитятся.
- [Пофайловый ledger](GOLDA_REWRITE_INVENTORY.md) и
  [manifest](GOLDA_REWRITE_MANIFEST.json): **117** migration rows — прежние 113
  плюс 4 временных R0 tools. `src`: 67 файлов / 68 233 строки;
  `tests`: 25 файлов / 8 917 строк. Статус переноса этих реализаций — PLANNED.
- `selfhost/r0/interfaces.json`: 15 top-level library entry points с точными
  signatures; 45 public modules; 19 public IR/type declarations; 71 встречающийся
  diagnostic code с source locations; 559 `#[test]` functions + 4 Rust compile-fail
  doctests; hashes 59 embedded `golda_source` bodies и provenance FMA helper.
  Source scanner не является Rust parser; исполняемый test count берётся из cargo.
  Namespace count не обязан совпадать с числом embedded bodies: есть intrinsic
  namespaces. Упоминание diagnostic code не является доказательством достижимости.
- `selfhost/r0/capabilities.json`: 20 cases × O0–O3, с expected accept/reject,
  конкретным code/exit и отдельной классификацией ограничения.
- [Migration protocol](GOLDA_MIGRATION_PROTOCOL.md): receipt и tagged IR interchange
  contract, raw malformed-IR families, сохранение semantic fields, fail-closed
  decoding и запрет считать errors/fuel/unsupported независимым согласием.
  Универсальный IR codec ещё **не реализован**; это deliverable R3.

## Исполняемая feature matrix

| Проверка | Наблюдение на O0–O3 | Что это **не** означает |
|---|---|---|
| `all_integer_widths` | Все `i1..i64`, `u1..u64`: casts, typed arrays, native assertions | Не exhaustive проверка арифметики/overflow каждого типа; у i64 sample −1, у u64 sample 2^63−1 |
| `bit_widths` | Runtime samples `u5`, `i2`, `u22`, `i37` | Semantic width не гарантирует такой же физический scalar ABI |
| `comptime_traits` | Пользовательские type/value `@fn`, derive, trait-bound generic dispatch, perfect hash | Не все reflection/DSL операции проверены этим одним файлом |
| `dependent` / `invalid_dependent` | Допустимые declarations принимаются; ложное equality evidence — E0910 | Не полнота dependent kernel на всех программах |
| `owned_buffer` | Small allocate/write/borrow/read/free исполняется | Не growing/reusing allocator |
| `native_tests` | Исполняются 2 native test blocks на каждом tier | Не просто успешная сборка main |
| Examples 14/15 | По 4 native tests, включая generics, Result/Option/`?`, defer/errdefer, traits/views | Не доказательство всех ownership случаев |
| Examples 16/17 | Native main assertions на всех tiers: comptime и shared references/dependent declarations | В этих двух файлах нет `test` blocks; ноль tests не засчитывается как покрытие |
| `shared_freeze` / `owner_double_free` | E0901 / E0201 | Не устранение оставшихся P4 residuals |
| `runtime_file_write` | Файл `hello` ровно 5 bytes; exists/size и содержимое проверены | Не полноценное безопасное file API; source return — Void |
| `module_import` | Existing sibling import проходит file API и native run | Не separate compilation, не arbitrary forward declarations |
| `module_candidate` | Отсутствующий sibling даёт E0016 | **Не** отсутствие imports: первоначальная отрицательная догадка исправлена source audit и positive fixture |

Все перечисленные successful observations ограничены данным corpus. Более широкий
regression corpus остаётся в 563 Rust tests каждого profile, а не подменяется
20 маленькими probes.

## CLI/API parity contract

Все 14 основных commands исполняются в debug и release. Дополнительно проверены
help, aliases, implicit run, native CPU profile, symbols, `--cpu/--target` в двух
формах, PGO в двух формах, function/test filters и ошибки input/options/target.
`build` и `test` покрыты capability matrix; `run` возвращает native exit 7 для
fixture. Проверяется поведение с текущими defaults, а не только help text.

| Область | B0 contract / существенное различие |
|---|---|
| CLI defaults | O3, portable CPU; fuzz count 64; host-dependent default target |
| `compile_source` | O2, portable CPU; возвращает `BuildArtifact`, не исполняет binary |
| `compile_source_with_cpu` | Всегда O3; CPU передаётся вызывающим |
| `compile_file_to_path_with_cpu` | Native/AVX2/AVX512 выбирает O3, иначе O2 |
| Explicit-options APIs | Tier/CPU/target/PGO задаются вызывающим; diagnostic или rendered String согласно signature |
| File APIs | `bundle_local_imports` до frontend; sibling paths, visited-set, импортируемые declarations идут раньше importer |
| Source-string APIs / CLI `check` | Не тот же filesystem bundler; это различие нельзя потерять или silently считать одинаковым |
| Outputs | Native bytes, SIR program, CPU, tier и compile duration; symbols optional |
| CLI `check` | Bounded scalar translation/capsule checks; 0/inconclusive **не formal proof** |
| `prove` / `fuzz` | Конечный exhaustive bitvector corpus / deterministic 32-program smoke, а не доказательство arbitrary compiler correctness |
| Diagnostics | Codes + source byte spans нужны в migration protocol; ANSI/timing/path — rendering metadata |

Состав public API на глубине модулей дополнительно охватывается пофайловым
ledger; 15 — только `pub fn` в `src/lib.rs`, а не число всех public methods проекта.

## Аудит host/runtime capabilities и блокеры

Отрицательный probe выдуманного spelling сам по себе ничего не доказывает.
Ниже он сопоставлен с `src/stdlib.rs` (`StdFn`, resolver),
`src/intrinsic_contracts.rs` (arity/result/runtime gate), полными bodies
`src/std_catalog.rs` и emit paths `src/codegen_x86_64.rs`.

| ID / этап | Проверенный факт | Что требуется |
|---|---|---|
| R1-ARGV | В публичном intrinsic resolver/catalog нет runtime доступа к argc/argv; argv самого B0 читает Rust `main` | Typed runtime args и bounds/error contracts, Linux/Windows entry handling |
| R1-READ | Есть runtime write/exists/size, но нет публичного runtime file-content read primitive; `@embed_str` — CTFE | Чтение source/binary с owned bytes, lengths/errors, UTF-8 отдельно |
| R1-PROCESS | `std.process` содержит descriptors, exit codes, progress; `std.posix` — constants/status helpers; `std.os` — номера syscalls, не общий runtime syscall executor | Spawn/wait/exit/signal/stdout/stderr capture для build/test driver; не выдавать catalog names за реализацию |
| R1-IO | `WriteFile` signature — Void, хотя comment в emitter говорит int; Linux делает openat/write/close, не typed Result, без write-all loop; Windows ветка возвращает 0 без записи. Exists/size на Windows — false/−1 | Checked byte I/O, status/errors/short writes/NUL paths; target capability gate и настоящий Windows backend |
| R1-ALLOCATOR | BSS arena `[0x1000,0x800000)`, checked bump allocation; free только обнуляет length, cursor не возвращается. Две последовательные allocations 600000 words после free заканчиваются exit 103 | Reusable/growing allocation с generation/lifetime contracts, overflow/resource failures и обязательными safety gates |
| R1-GROW / R2 | `grow_buf` не resolved; ArrayList/HashMap exported structs имеют fixed arrays 16; heap namespace содержит sizing math, не realloc | Реальные dynamic byte/typed collections, checked capacities и independent properties |
| R1-DECLARATIONS | Вызов later-declared top-level function в probe даёт E0012; imports реально текстово bundle-ятся раньше importer | Определить declaration/module model для recursive compiler graph; executable mutual-recursion/duplicate/cycle/error contracts |
| R2-SCALABLE-FACTS | 64 typed arrays с temps в одной функции превышают solver memory-place budget 127 → E0901; разбитый all-width corpus проходит | Масштабируемое представление facts/budgets без превращения exhaustion в proof |
| R6-FIELD-OWNERSHIP | OwnedBuf field отвергается mandatory layout gate с E0901 | Nested owned aggregates, field moves и полная проверка init/lifetimes, а не removal gate |
| R9-TARGETS | AArch64/RISC-V принимают constant main, но runtime black_box/view probes дают E0902 | Порт каждого backend/gate без ложного feature parity |

`str_slice`/fat-pointer intrinsics и аппаратные capability operations не являются
универсальным checked OS interface. Наличие каталогов `fs`/`os`/`process` само по
себе не позволяет написать runtime compiler driver целиком на Golda.

**Сохраняемые R6 obligations:** nested field ownership/moves; changing-heap
recursion; byte payload/provenance; полный boundary audit. Эти ограничения не
закрыты R0 и не исчезнут от смены implementation language.

## Target matrix

По три programs (`constant`, runtime scalar `black_box`, runtime string view)
на всех O0–O3; ELF magic/machine проверяются отдельно от compile exit.

| Target | Constant | Runtime scalar / view | Execution в этой среде |
|---|---|---|---|
| Linux x86-64 | Build | Build | Native, exit 7 / 7 / 5 |
| Windows x86-64 | PE build | PE build | Не исполнялся: Windows/Wine нет в этом receipt |
| Linux AArch64 | ELF EM=183 | E0902 reject | Не исполнялся; нет emulated/native receipt |
| Linux RISC-V64 | ELF EM=243 | E0902 reject | Не исполнялся; нет emulated/native receipt |

Это capability **наблюдения**, не заявление, что ARM/RISC-V не поддерживают
вообще никакие динамические программы. Другие backend cases остаются в tests.

## Performance baseline и правила сравнения

`target/release/examples/safety_pipeline_bench`: три cases (tiny, linear128,
calls32), O0/O2, cold/warm, 11 rounds; 132 fresh workers, **726 samples**.
`cold` — fresh process, **не** очистка OS page cache. Warm worker делает один
warm-up и 10 measured compiles. Везде mandatory verifiers включены.

Некоторые измеренные medians (полная таблица и p95 — в JSON):

| Case | Tier/state | Median pipeline | Emitted bytes |
|---|---|---:|---:|
| tiny | O0/warm | 26.658 мкс | 832 |
| tiny | O2/warm | 39.709 мкс | 832 |
| calls32 | O0/warm | 554.724 мкс | 2880 |
| calls32 | O2/warm | 1.245 мс | 1088 |
| linear128 | O2/cold | 72.332 мс | 1376 |
| linear128 | O2/warm | 6.462 мс | 1376 |

Разница cold/warm здесь включает process-local compiler/cache warm-up и
не является причинной оценкой отдельного optimization pass.

Compact JSON содержит 12 rows: median/p95 pipeline ns, max process high-water
RSS (KiB, не allocation delta) и emitted bytes. Raw CSV:
`tmp_bench/r0_final/pipeline.csv`. CLI wall durations в receipt включают subprocess
startup и не сравниваются напрямую с pipeline ns. Нельзя объявлять выигрыш rewrite
по одному этому baseline: G1 ещё нет, сравниваемой пары нет. Регрессии оцениваются
paired AB/BA на одной машине/корпусе с сырыми samples; accuracy gates обязательны
независимо от скорости. Численный speedup/size budget до G1 не выдумывается.

## Граница завершения R0

R0 output — baseline evidence, полный ledger, interface/feature/target matrix,
контракт migration receipts/IR и явный backlog R1/R2/R6/R9. Это **не** готовый
Golda build driver, dynamic allocator, перенос parser или реализованный IR codec.
Следующая implementation работа — R1 host/runtime prerequisites; до неё нельзя
объявить компилятор самособирающимся или удалять Rust B0.
