# Safety verifier — первые измерения P0/P1

Дата: 2026-11-28. **Microbenchmark, не завершённый performance gate плана.**
Не измеряет native runtime и не доказывает ускорение whole-pipeline compilation.

## Воспроизведение

```sh
cargo run --release --quiet --example safety_bench
./target/release/examples/safety_bench
```

Среда этого измерения: Linux x86_64, Intel Xeon Processor @ 2.60GHz,
`rustc 1.92.0-nightly (caccb4d03 2025-09-24)`, release profile репозитория
(`opt-level=3`, thin LTO, codegen-units=1). Sandbox без закрепления за ядром;
нагрузка хоста не контролировалась. Все значения ниже — наносекунды на один
полный `verify_program`, не на один IR node.

В каждом процессе: 21 sample, 50 000 проверок/sample для tiny и 500/sample для
остальных fixtures. p50 — sample index 10, p95 — index 19 после сортировки.
Подготовка/парсинг SIR не входит в timed region. Обязательные проверки не отключены.

## B0: до изменений текущей итерации

Снято до исправления кеша, замены recursive verifier и введения borrowed seals:

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| tiny | 60 | 100 |
| linear1000 | 43 455 | 55 691 |
| functions128 (первоначально ошибочно назван calls128) | 21 967 | 23 493 |

В исходном fixture функции были pure и вызваны с константами. Frontend мог
свернуть calls: это **function-directory fixture, не retained-call benchmark**.
Имя исправлено, добавлен отдельный retained-call fixture с `black_box` и assertion
на число signature lookups. Старые числа не приписываются новому fixture.

## B1: iterative verifier + checked scalar fast path + preindexed calls

Три последовательных финальных запуска одного executable:

| Fixture | p50 run 1 | p50 run 2 | p50 run 3 | p95 run 1 / 2 / 3 |
|---|---:|---:|---:|---|
| tiny | 92 | 92 | 93 | 94 / 93 / 127 |
| linear1000 | 30 025 | 30 088 | 31 385 | 30 270 / 31 557 / 37 893 |
| functions128 | 11 057 | 11 042 | 14 153 | 11 487 / 12 437 / 20 835 |
| retained calls128 | 22 238 | 23 038 | 26 253 | 22 478 / 26 526 / 35 899 |

Проверяемый workload B1:

| Fixture | Functions | Expressions | Statements | Signature lookups | Max pending tasks |
|---|---:|---:|---:|---:|---:|
| tiny | 1 | 1 | 1 | 0 | 2 |
| linear1000 | 2 | 3003 | 1003 | 0 | 1003 |
| functions128 | 129 | 513 | 257 | 0 | 130 |
| retained calls128 | 129 | 769 | 257 | 256 | 132 |

Signature lookup считается отдельно при проверке arity и при проверке argument/
return classes: два indexed lookups на retained call, а не два линейных поиска.

### Что можно заключить

- В этих замерах linear1000 и functions128 проверяются быстрее B0.
- Tiny стал **медленнее**: примерно +32–33 ns в median, а не «бесплатное ускорение».
- У retained calls128 нет B0 для той же версии fixture; относительный выигрыш
  для него не заявляется.
- Первоначальная полностью generic iterative реализация была медленнее старой
  на linear1000 (p50 82 324 ns). Проверенный two-leaf Binary fast path устранил
  большую часть overhead без пропуска slot/type/depth/work checks.
- Sealed emitter gate больше не запускает structural traversal повторно на том
  же заимствованном объекте. Это свойство API, не измерение всей компиляции.
- Большее число проверок и добавленные work/depth limits означают, что B1 не
  является буквально тем же объёмом работы, что B0; отказ от части проверок
  источником выигрыша не был.

### Что пока не измерено / не закрыто

Нет interleaved B0/B1 серий, доверительных интервалов, cold/warm whole-compiler
benchmark, распределения allocator/RSS costs, adversarial corpus timings и
native-runtime замеров. Корректный cache key теперь хранит исходный input и layouts;
это имеет цену clone/hash/memory, которая должна войти в whole-pipeline benchmark.

Поэтому цели ≤3%/≤5% общего overhead из плана **не объявляются достигнутыми**.
Микрозамеры показывают направление и обнаруживают регрессии, но не закрывают P0/P1.

## B2: whole-pipeline A/B и новые обязательные проверки

B1 для этой серии — точный commit `20550696040e622637d9e2618f2ae9a4375c7119`.
B2 — изменения текущей ветки: intrinsic arity/capability gates, bounded CTFE inputs,
ограничение optimizer workers и защита tree oracle. Это **не** сравнение с версией
без safety и **не** оценка цены ещё не реализованных P3–P10.

Драйвер: `examples/safety_pipeline_bench.rs`. Один и тот же исходник драйвера
собран против B1 и B2 в release. Baseline получен через `git archive` в ignored
`tmp_bench/baseline`, без смены рабочей ветки. Измеряется полный
`compile_source_with_options` до получения bytes, с обязательными проверками,
`CpuFeatures::baseline()`, Linux x86-64; без записи/исполнения результата.
Три небольших source fixtures генерируются самим драйвером и одинаковы для A/B.
O0 и O2 не подменяются отключением validation.

- 3 последовательные серии по 11 rounds; внутри round порядок A/B и B/A чередуется.
- `cold`: новый process, один compile, пустой process-local cache. OS page cache
  не очищается, поэтому это **не** disk-cold benchmark.
- `warm`: новый process, один untimed warmup, затем 10 timed compiles с тем же cache.
- В таблице p50/p95 от 33 worker-round medians; warm iterations внутри worker
  коррелированы и **не** считаются 330 независимыми rounds.
- Δ — median попарных процентных изменений; поэтому она не обязана совпадать
  с отношением двух marginal medians. 95% percentile bootstrap по целым парам,
  10 000 resamples, фиксированный seed; это exploratory CI, не гарантия на shared host.
- RSS — максимум `/proc/self/status:VmHWM` среди соответствующих workers, включая
  runtime/loaded code/allocator. Это не peak живых Rust allocations и не
  зарезервированное virtual address space thread stacks.
- Та же unpinned Linux/Xeon/rustc 1.92 nightly среда, что выше. Три серии сняты
  последовательно, без параллельной сборки. Frequency/thermal/host noise не исключены.

| Case | Tier | State | B1 p50/p95 µs | B2 p50/p95 µs | Paired Δ% [95% bootstrap CI] | Max RSS B1/B2 KiB |
|---|---|---|---:|---:|---|---|
| calls32 | O0 | cold | 514.68/777.89 | 501.52/743.35 | +2.3 [-10.3, +8.4] | 4044/4048 |
| calls32 | O0 | warm | 223.95/297.55 | 227.59/295.71 | +1.5 [+0.4, +2.5] | 4692/4908 |
| calls32 | O2 | cold | 851.70/1194.96 | 860.63/1292.88 | +0.4 [-2.3, +8.2] | 5144/4080 |
| calls32 | O2 | warm | 416.24/435.65 | 425.11/470.03 | +1.7 [+0.5, +2.4] | 5364/5480 |
| linear128 | O0 | cold | 478.92/684.69 | 474.43/670.14 | -0.6 [-4.3, +3.4] | 4492/4660 |
| linear128 | O0 | warm | 248.91/408.62 | 251.61/432.06 | +1.3 [+0.2, +3.2] | 4940/4976 |
| linear128 | O2 | cold | 68890.71/86478.08 | 69889.85/81099.76 | +0.7 [-0.8, +3.1] | 4504/4656 |
| linear128 | O2 | warm | 3927.87/4341.40 | 3939.96/4248.68 | +0.8 [+0.0, +0.9] | 5740/5768 |
| tiny | O0 | cold | 132.87/191.69 | 123.97/184.36 | -2.8 [-16.9, +8.1] | 4216/4220 |
| tiny | O0 | warm | 21.76/29.67 | 21.66/29.11 | -1.6 [-2.3, +0.0] | 4228/4212 |
| tiny | O2 | cold | 175.24/247.48 | 169.50/220.63 | -6.6 [-11.8, +7.4] | 4256/4228 |
| tiny | O2 | warm | 26.42/34.78 | 26.76/37.65 | +0.9 [-1.6, +2.7] | 4248/4208 |

### Найденная и исправленная регрессия

Первый вариант bounded workers вызывал `available_parallelism()` даже для одной
функции. В первой серии tiny/O2/warm получился paired median **+72.3%**
(CI +63.0…+78.2%). Системный запрос перенесён в ветку `functions >= 4`.
Также убран heap worklist из preflight обычных scalar/string CTFE arguments.
В таблице выше — три **новые** серии после обоих исправлений, не выбранный лучший
round из первоначальной серии. Не объявляем первоначальный результат «шумом».

B2 verifier-only, один финальный запуск прежнего microbenchmark:

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| tiny | 98 | 124 |
| linear1000 | 30 177 | 35 528 |
| functions128 | 11 227 | 20 762 |
| retained calls128 | 23 192 | 30 434 |

Измеренный warm paired overhead малого corpus примерно −1.6…+1.7%, но cold CI
широкие; это **не закрывает** release/performance gate. Не измерены реальные большие
проекты, adversarial imports/types, allocator counts, Windows pipeline, ARM/RV
execution, подготовка/replay будущего VM и стоимость будущих immutable revisions.
Предел cache по bytes также остаётся незакрытым. Исторические B0/B1 данные выше
сохраняются; задним числом не заменяем их B2.

### Воспроизведение

```sh
mkdir -p tmp_bench/baseline
git archive 20550696040e622637d9e2618f2ae9a4375c7119 | tar -x -C tmp_bench/baseline
cp examples/safety_pipeline_bench.rs tmp_bench/baseline/examples/
cargo build --release --example safety_pipeline_bench --manifest-path tmp_bench/baseline/Cargo.toml
cargo build --release --example safety_pipeline_bench --example safety_bench
target/release/examples/safety_pipeline_bench "$PWD/tmp_bench/baseline/target/release/examples/safety_pipeline_bench" > tmp_bench/pipeline_a.csv
# Повторить независимо для pipeline_b.csv и pipeline_c.csv.
python3 benchmarks/safety_pipeline_report.py tmp_bench/pipeline_{a,b,c}.csv
target/release/examples/safety_bench
```

Raw CSV сохраняется локально в ignored `tmp_bench`, не добавляется в Git как
сгенерированный dataset. Драйвер, summarizer и итоговые таблицы версионируются.
`worker_wall_ns` в raw CSV включает запуск процесса, warmup и вывод; для warm он
повторяется в строках одного worker и не является временем каждого compile.

## Scalar bytecode oracle: контроль скорости, без claims об ускорении

Драйвер `examples/oracle_bench.rs`, release, Linux 6.1.158+, Intel Xeon 2.60 GHz,
rustc 1.92.0-nightly (caccb4d03 2025-09-24). Toolchain восстановлен локально в
ignored `.local` из prebuilt npm components; не добавлен как source dependency.
Та же модель CPU не означает тот же физический host или CPU pinning.

Фикстуры: tiny return argument, scalar while 100 iterations, 32 loop iterations
с direct scalar call. SIR подготовлен frontend с O0 **до** измеряемого участка.
Нет production optimizer, CTFE или codegen внутри tree/VM execution. Перед
измерением assert tree result == VM result. Оба получают semantic fuel 100000.

Каждый режим: 21 samples, tiny 5000 iterations/sample, остальные 500. Показаны
три последовательных финальных запуска; порядок режимов фиксирован, не AB/BA,
поэтому это microbenchmark с ограничениями, не release confidence interval.

| Fixture | Режим | p50 run1/run2/run3, ns | p95 run1/run2/run3, ns |
|---|---|---|---|
| tiny | tree | 46 / 46 / 46 | 51 / 74 / 49 |
| tiny | prepare only | 273 / 277 / 274 | 293 / 283 / 352 |
| tiny | reused VM | 81 / 80 / 80 | 82 / 83 / 85 |
| tiny | prepare + fresh VM run | 399 / 400 / 397 | 570 / 403 / 408 |
| loop100 | tree | 5947 / 5844 / 5867 | 6038 / 5931 / 5923 |
| loop100 | prepare only | 617 / 617 / 630 | 654 / 664 / 673 |
| loop100 | reused VM | 11075 / 11038 / 11065 | 11124 / 11258 / 11177 |
| loop100 | prepare + fresh VM run | 11713 / 11688 / 11768 | 11826 / 11772 / 13462 |
| calls32 | tree | 4169 / 4195 / 4241 | 4553 / 4245 / 4363 |
| calls32 | prepare only | 941 / 912 / 895 | 961 / 1733 / 935 |
| calls32 | reused VM | 5266 / 5266 / 5246 | 5362 / 5357 / 5295 |
| calls32 | prepare + fresh VM run | 6256 / 6224 / 6259 | 6347 / 6267 / 6366 |

Первоначальный вариант имел отдельный bytecode dispatch на каждый Tick: loop100
VM p50 12584/12190/11978 ns; calls32 5916/6020/5781 ns. Charges объединены с
следующей operation, но не переносятся через landing labels/backedges. Tests
подтверждают тот же remaining fuel, а не только совпавший return. Это улучшило VM,
но **не сделало её быстрее tree**. Reused VM здесь примерно 1.3–1.9× медленнее на
loop/call fixtures; tiny тоже медленнее. Подготовка и fresh scratch только увеличивают
one-shot цену. Бенчмарк не подтверждает окупаемость автоматического VM threshold.

Поэтому VM используется в diagnostic `golda check`/capsule replay и CI tests, а
прежний O3 tree gate не заменён. Выигрыш этого изменения сейчас — explicit bounded
execution и независимый lowering для control corpus, **не скорость** и не более
полная memory/FP semantics. P6 performance gate остаётся открытым.

```sh
cargo run --release --example oracle_bench
cargo test --test oracle_vm_tests
cargo test --test revision_tests
```

Добавленный в этом продолжении owned snapshot handoff и optional transactional
optimizer adapter не входили в предыдущие B1/B2 whole-pipeline A/B таблицы.
Их clone/Arc/validation overhead нужно измерять отдельно; прежние числа нельзя
выдавать за измерения нового compile pipeline. Transactional adapter явно
whole-program, без обещания incremental latency либо memory win.

## P4: expanded verifier — цена новых проверок

2026-11-28. Включены type/layout preflight, logical nominal types, intrinsic
operand/result schemas, local definite initialization и conservative origins.
Это существенно больший workload, чем B1, а не ускоренная версия того же scan.

Один release process, прежний `safety_bench` driver: 21 samples, 50000 проверок
на sample для tiny, 500 для остальных. Подготовка SIR вне timed region.

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| tiny | 477 | 984 |
| linear1000 | 322242 | 329175 |
| functions128 | 92229 | 97499 |
| retained calls128 | 295245 | 326756 |

Цена относительно исторических microbenchmarks **заметно выросла**. Это не
interleaved A/B серия и не оценка изменения всей компиляции, но результатов
достаточно, чтобы не заявлять «бесплатную» проверку. Последующее исправление
signature-based x86 call ABI не меняло этот verifier workload.

Также запущен `safety_pipeline_bench` **без baseline executable**: 11 rounds,
новые процессы, O0/O2, cold=1 compile, warm=1 untimed + 10 timed. Ниже p50/p95
по 11 worker-round medians; при 11 samples nearest-rank p95 равен максимуму.
RSS — max process VmHWM, не per-compile allocation. Shared host, без affinity.
Замер сделан перед последним signature-based x86 call fix; это smoke предыдущего
состояния этой же итерации, а не окончательная release/performance сертификация.

| Case | Tier | State | p50 / p95 µs | Max RSS KiB |
|---|---|---|---:|---:|
| calls32 | O0 | cold | 659.80 / 722.88 | 4684 |
| calls32 | O0 | warm | 406.18 / 444.56 | 5180 |
| calls32 | O2 | cold | 1315.95 / 1461.74 | 4816 |
| calls32 | O2 | warm | 924.23 / 1294.72 | 4716 |
| linear128 | O0 | cold | 791.71 / 1339.31 | 4584 |
| linear128 | O0 | warm | 562.20 / 856.61 | 5360 |
| linear128 | O2 | cold | 70552.45 / 92726.98 | 5392 |
| linear128 | O2 | warm | 4663.10 / 4886.37 | 5916 |
| tiny | O0 | cold | 135.65 / 245.23 | 4228 |
| tiny | O0 | warm | 24.71 / 35.27 | 4216 |
| tiny | O2 | cold | 164.35 / 257.45 | 4236 |
| tiny | O2 | warm | 32.62 / 44.19 | 4192 |

Raw CSV сохранялся в ignored `tmp_bench/p4_{verifier,pipeline}.csv`.
A/B report script корректно отказался вычислять paired deltas без baseline;
таблица выше отдельно агрегирована как **абсолютные** значения. Исторические
B2 paired deltas не переносятся на P4 или owned revision handoff.

Следующая performance работа: объединить дублирующиеся typed traversals,
переиспользовать scratch, проверить validated scalar fast paths, затем снять
новую interleaved whole-pipeline A/B серию. Проверки ради сравнения не отключать.

## Local lifetime subset: текущий smoke

Добавлен std-only `examples/lifetime_bench.rs`:

```sh
cargo run --release --quiet --example lifetime_bench
```

2026-11-28, тот же release profile/Linux sandbox, без CPU affinity. Один процесс,
21 samples × 5000 проверок на fixture. Измеряется **весь** `verify_program`, а не
только lifetime pass; parsing/compile_to_sir вне timed region, safety не отключена.
Все fixtures проверяются на O0 SIR: scalar return; alloc/write/length/free;
alloc/write/borrow/sum/free. p50=index 10, p95=index 19 после сортировки.

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| scalar | 560 | 976 |
| owner | 8730 | 8853 |
| borrow | 11421 | 11762 |

Raw output: ignored `tmp_bench/lifetime_verifier.csv`.
Это **не** paired A/B, не whole-pipeline overhead и не доказательство performance
цели roadmap. Не следует сравнивать различные fixture workloads как overhead
одного pass. Для scalar-only functions lifetime incoming-state matrix не строится;
эта реализация всё равно расширяет общий CFG/validation код и требует нового
paired whole-pipeline измерения для оценки полного влияния.


## Indirect-memory loans: текущий smoke

Тот же `cargo run --release --quiet --example lifetime_bench`, 2026-11-28,
Linux sandbox, 21 × 5000 полных проверок на fixture; parsing/подготовка вне таймера.
Все обязательные passes включены. Первые три fixture прежние. Новый `indirect`
— retained direct SIR: allocate два buffers, store pointer первого во второй,
reload, live dereference, free обоих; return константы. Такой SIR не оптимизируется
до измерения. Возврат загруженного числа намеренно не используется: отдельный
flow-insensitive regions pass консервативно отклоняет этот double-indirection
return как frame-origin escape. Это ограничение модели, не выключенная проверка.

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| scalar | 618 | 805 |
| owner | 8405 | 10475 |
| borrow | 10210 | 13176 |
| indirect | 19589 | 24757 |

Raw CSV: ignored `tmp_bench/indirect_verifier.csv`. Это один запуск, **не paired A/B**;
исторические local-lifetime числа выше не служат baseline для заявления speedup.
Нет измеренного whole-pipeline overhead, RSS gate или доказательства ≤3%/≤5%.

Первоначальное хранение lifetime state на каждом expression node превысило
64 MiB budget на существующем showcase 15 после включения memory-only helpers.
Incoming states перенесены на границы basic blocks: каждый event по-прежнему
проходит transfer/check, но промежуточные straight-line snapshots не хранятся.
Budget не увеличен и memory-only checks не отключены; showcase и полный
compiler suite снова проходят. Это устранение конкретного budget regression,
не замер асимптотической или whole-compiler скорости.


## SIMD contracts / word-origin effects: текущий smoke

`examples/lifetime_bench.rs` дополнен retained direct-SIR fixture `simd64`:
три qword arrays, два ArrayRepeat sources, AddI64 на 64 lanes, return константы.
Измеряется полный обязательный verifier вместе с word-level origin transfers,
не native loop throughput и не только новый `sir_simd` gate. Условия прежние:
2026-11-28, Linux sandbox, release, 21 × 5000, без CPU affinity.

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| scalar | 536 | 558 |
| owner | 8250 | 8640 |
| borrow | 10409 | 11230 |
| indirect | 18973 | 19659 |
| simd64 | 39990 | 41557 |

Raw CSV: ignored `tmp_bench/simd_verifier.csv`. Один запуск, не paired A/B.
Никакого whole-pipeline speedup или достижения ≤3%/≤5% не заявляется. Per-word
origin effects имеют линейную цену по trip-count cap и ограничены 262144
source-word transfers/program. Budget превышения отдельно проверяется тестом.
Native scalar/AVX2 regressions этой итерации проверяют результаты, не скорость.


## Read-only summaries: текущий smoke

`cargo run --release --quiet --example lifetime_bench`, тот же release profile,
2026-11-28, Linux sandbox, 21 samples × 5000 полных mandatory проверок. Новое
retained direct-SIR fixture `readonly_call`: два owned buffers, numeric payload,
call read-only helper со slice и raw-pointer loan другого buffer, free pointee,
read numeric payload. Callee body и call не удаляются optimizer перед таймером.
Раньше вымышленный call writeback консервативно загрязнял payload лишним loan;
теперь отсутствие записи подтверждается body-derived summary. Это расширение
принимаемого безопасного subset, не удаление invalid-payload/result-loan checks.

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| scalar | 533 | 624 |
| owner | 8232 | 8612 |
| borrow | 10976 | 11859 |
| indirect | 18617 | 19270 |
| simd64 | 39386 | 40262 |
| readonly_call | 21995 | 24550 |

Raw CSV: ignored `tmp_bench/effects_verifier.csv`. Один процесс, не paired A/B,
не whole-pipeline overhead и не доказательство ≤3%/≤5%. No-user-call programs
не строят дополнительный summary graph: structural traversal уже доказал,
что ни один call expression его не использует. В остальных программах scan
линейный, затем reverse-call propagation O(functions + call sites), оба bounded.
Это не отдельный замер стоимости `sir_effects` и не обещание «бесплатности».


## Parameter-sensitive leaf contracts: текущий smoke

`examples/lifetime_bench.rs` дополнен retained direct-SIR `parameter_store`:
helper записывает numeric argument в slice parameter, игнорируя посторонний pointer
loan, затем caller освобождает pointee и читает numeric payload. Без certificate
conservative all-argument writeback загрязнял бы этот payload лишним loan.
Измеряется **весь** verifier с body-derived extraction/application, не отдельный
pass и не native runtime. Те же release/Linux условия, 21 × 5000; parsing вне таймера.

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| scalar | 547 | 846 |
| owner | 8047 | 8212 |
| borrow | 10295 | 12204 |
| indirect | 18783 | 22792 |
| simd64 | 39689 | 46482 |
| readonly_call | 21332 | 21850 |
| parameter_store | 23712 | 25274 |

Raw CSV: ignored `tmp_bench/parameter_verifier.csv`. Один запуск, **не paired A/B**.
Не доказывает speedup или ≤3%/≤5% whole-pipeline overhead. Contract application
ограничен 63 parameters и 64 stores; остальные формы используют прежний fallback.
Новые finite alias-trace/native regressions проверяют результаты, не скорость.


## Snapshot plans / acyclic composition: текущий smoke

`examples/lifetime_bench.rs`, release/Linux sandbox, 2026-11-28; 21 × 5000 full
mandatory verifier calls. Новое retained direct-SIR `composed_snapshot`: wrapper
читает buffer через helper в local snapshot, затем другой helper записывает туда
pointer loan; caller освобождает pointee и использует прежний numeric snapshot.
Измеряется full verification, не отдельный plan replay и не native throughput.

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| scalar | 539 | 615 |
| owner | 8302 | 10728 |
| borrow | 10877 | 11833 |
| indirect | 18672 | 21663 |
| simd64 | 39508 | 40282 |
| readonly_call | 22680 | 23864 |
| parameter_store | 25200 | 28723 |
| composed_snapshot | 40776 | 57375 |

Raw CSV: ignored `tmp_bench/composition_verifier.csv`. Один процесс без CPU affinity,
не paired A/B; historical fixture numbers не используются как speedup baseline.
Размер composition ограничен 512 ops: exponential callee expansion не приводит
к unlimited certificate. При превышении shape limit используется прежний full
conservative fallback; work exhaustion — E0901. Никакой performance gate roadmap
или полной P4 memory safety этим smoke не объявляется выполненной.


## P4 verifier performance: paired B0/B1, без ослабления checks

2026-11-28. **Впервые для текущих lifetime/effect/snapshot passes — парный замер**,
а не сравнение с историческим абсолютным smoke. B0 — executable, собранный из
working tree непосредственно перед этой performance-итерацией; B1 — после неё.
Это не сравнение с начальным commit ветки (тот содержал другой объём проверок).

### Изменения и почему они сохраняют проверки

1. Physically sequential lifetime CFG не строит leader/reachability/block arrays.
   При отсутствии joins/backedges initial state уже является корректным входным
   fixed point: каждый reachable event выполняет **checked transfer один раз**.
   На первом terminal обход заканчивается. Single-block path с jumps также
   проверяется однопроходно; общий branch/loop solver остаётся fixed point + replay.
2. Plan replay использует один очищаемый scratch value stack на function verify,
   вместо новой allocation на каждом call event. Plans flattened, reentrancy нет;
   operand IDs и invalidation semantics не менялись.
3. Contract builder заимствует operands из value stack вместо `split_off` Vec на
   каждый expression; переиспользует task/value/remap scratch и не копирует env
   только ради чтения при merge. Common Var/literal roots проверяются напрямую
   с прежним work charge. Никакая неизвестная форма не стала supported по умолчанию.
4. Plan composition переиспользует exhaustive reverse-call graph, уже построенный
   `sir_effects` для того же SIR/run. Убран дублирующий directory/body scan, а не
   structural/logical/effect validation. В tests сохранён отдельный graph builder.

Owner/place/state/solver и certificate shape limits не увеличены. Удалённая
повторная работа не заменена trusted source annotations, unsafe или cross-revision
cache. Allocation counts и peak RSS в этой серии **не инструментировались**;
сокращение конкретных Vec allocations установлено по коду, а не RSS measurement.

### Методика

- Linux x86-64, Intel Xeon @ 2.60GHz, rustc 1.92.0-nightly, release/thin LTO.
- Одинаковый `examples/lifetime_bench.rs` harness, fixtures и knobs в B0/B1.
  Все passes включены; parsing/fixture construction вне timed region.
- **7 пар / 14 процессов**, AB/BA чередуются. Каждый процесс закреплён за CPU 0
  (sandbox affinity set 0,1); нагрузка соседних host workloads не контролировалась.
- 50 warmup verifications/fixture, **21 sample × 3000 calls**; для retained
  `calls128` — 21 × 300. В `calls128` assertion подтверждает ≥256 signature lookups,
  то есть 128 user calls не свернулись в frontend.
- p50/p95 — order statistics **среднего ns/call в sample**, не individual-call
  latency. Таблица B0/B1 содержит median семи process quantiles. Paired delta —
  median семи `(B1_i/B0_i − 1)`; это не обязано совпадать с отношением median columns.

| Fixture | B0 p50 ns | B1 p50 ns | Paired p50 delta | Paired p95 delta |
|---|---:|---:|---:|---:|
| scalar | 542 | 538 | +0.2% | -1.6% |
| owner | 8388 | 6951 | -17.9% | -18.1% |
| borrow | 10708 | 8720 | -18.4% | -16.8% |
| indirect | 18319 | 14715 | -19.8% | -26.3% |
| simd64 | 43439 | 41692 | -4.1% | +0.2% |
| readonly_call | 24142 | 18461 | -21.7% | -28.8% |
| parameter_store | 26356 | 19576 | -24.7% | -30.6% |
| composed_snapshot | 40383 | 31214 | -22.2% | -17.8% |
| calls128 | 469068 | 425946 | -9.3% | -11.4% |

По paired p50 все семь пар показывают улучшение для owner, borrow, indirect,
contract fixtures и calls128. Scalar статистически не объявляется быстрее/медленнее:
paired median +0.2%, диапазон пар −4.3%…+1.5%. У simd64 p95 paired median +0.2% —
улучшение tail для него **не заявляется**. У owner/borrow p95 отдельные пары были
медленнее B0 несмотря на отрицательную median delta; шум не скрывается.

Полный per-pair разброс p50/p95: `summary.csv`, это **не confidence intervals**.
Whole-pipeline compilation, allocator/RSS gate и цели ≤3%/≤5% плана этой серией
не измерены и не закрыты. Разные fixtures нельзя сравнивать как overhead одного pass.

### Воспроизведение и артефакты

```sh
# Сначала собрать/сохранить B0 и B1 из соответствующих source versions,
# используя один и тот же examples/lifetime_bench.rs. Проверки не отключать.
cargo build --release --example lifetime_bench
python3 benchmarks/verifier_ab.py \
  --baseline tmp_bench/perf_start/baseline \
  --candidate tmp_bench/perf_start/candidate \
  --output tmp_bench/verifier_ab_new \
  --pairs 7 --iterations 3000 --samples 21 --cpu 0
python3 -m unittest discover -s benchmarks -p 'test_verifier_ab.py'
```

Runner stdlib-only, отказывается сопоставлять разные fixture sets/repetitions и
не превращает failed subprocess в speedup. Manifest содержит SHA256 executable и
harness, CPU affinity, knobs и platform. Python tests проверяют точный paired delta,
AB/BA order, fingerprints, несовпадающие cases и nonzero child exit.

Ignored артефакты: `tmp_bench/perf_start/` (B0 source snapshots и оба executable),
`tmp_bench/verifier_ab_final/{manifest.json,raw.csv,summary.csv,summary.md}`.
B0 executable SHA256: `2c90fd5d7d0f4cba7ec0f93cffad174ed6ca54e52dc7a8b3084d18c32fed9d7c`.
B1 executable SHA256: `37628358cf123d2014b2ec83ba3d3491ef5178250d311d291d19f5aeae72fbd6`.
Source B0 не имеет отдельного commit; без сохранённого snapshot/executable нельзя
приписывать свежесобранный бинарник этому baseline. Большие binaries/CSV не добавлены в Git.


### Граница актуальности после direct packed-array byte-init

Следующий correctness increment добавляет byte facts для direct `i/u1..32`/`f32`
arrays; 259 Rust tests проходят. Приведённые выше A/B fingerprints и результаты
относятся к **предыдущему** verifier executable. Для byte-init расширения новый
paired A/B не выполнялся; переносить прежние проценты на свежий binary нельзя.
Scalars/qword arrays сохраняют word-granularity bitmap; packed arrays расходуют
один fact на logical storage byte в рамках прежних fail-closed budgets.


Typed storage-contract increment (269 passing Rust tests) также не входит в
указанные executable fingerprints. Encoding comparison iterative/allocation-free,
но это свойство реализации, а не измеренный whole-verifier speedup.


FP/machine continuation (279 Rust tests) также не измерен этим A/B. Изменены
FP spill decisions, contraction permission, scalar fused lowering и MXCSR
subnormal policy; цена FP kernels/compile time требует отдельного нового замера.
Числа предыдущих verifier benchmarks нельзя выдавать за performance этой версии.
