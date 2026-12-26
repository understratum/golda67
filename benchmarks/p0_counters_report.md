# P0: счётчики в safety-бенче и воспроизводимый baseline

Дата: 2026-12-25 (sandbox clock). Среда: Linux x86_64, Intel Xeon @ 2.60GHz
(в sandbox видны 2 ядра), `rustc 1.101.0 (4fe83d837 2026-12-22)`,
`cargo 1.101.0`, release profile репозитория. Host не закреплён за ядром,
нагрузка не контролировалась; это exploratory baseline, не release gate.

## Что добавлено

Интеграция P0 (шаг 1): в `src/lib.rs` в `BuildArtifact` добавлено поле
`verification_stats` (заполняется из статистики verified revision на обеих
конструкциях `BuildArtifact` — `compile_source_with_symbols` и
`compile_tests_source` — без повторной верификации). Замечание о источнике:
ветка `arena/2b627d7a-golda67` на origin отсутствует (проверено `ls-remote`
по всем heads и grep `verification_stats` по всем remote-веткам), поэтому
правка внесена дословно по описанию задачи; `VerifiedRevision`/`VerifiedProgram`
уже отдавали `stats()`, повторной верификации нет. `src/tiers.rs` и
`src/sir_verify.rs` не тронуты, обязательные проверки не отключались.

### `examples/safety_pipeline_bench.rs`

Worker-строки расширены семью колонками после `code_bytes`:
`stats_functions, stats_expressions, stats_statements, stats_cfg_terms,
stats_signature_lookups, stats_max_pending, cache_hits`
(`worker_wall_ns` остался последней колонкой). Число строк CSV не изменилось:
11 rounds × 3 cases × 2 tiers × (cold 1 + warm 10) = 726 строк данных + заголовок.

Происхождение счётчиков — честно:

- **Cache hits доступны через публичный compile API как есть.**
  `compile_source_with_options` возвращает `BuildArtifact.program`, а у
  `CompiledProgram` есть `report: SuperoptReport` с публичным полем
  `incremental_cache_hits` (заполняется в `tiers.rs` и сохраняется в
  `prog.report` перед возвратом из `optimize_program_with_tier`).
  Бенч читает `art.program.report.incremental_cache_hits`.
- **VerificationStats берутся из поля артефакта.** Worker читает
  `art.verification_stats` — stats той самой verified revision, которая
  гейтила эмиссию в `compile_source_with_symbols`. Никакого пересчёта
  в бенче больше нет; это ровно те финальные stats, что проверил pipeline.

### `benchmarks/safety_pipeline_report.py`

- A/B-режим (есть revision `baseline`) — таблица paired Δ% и bootstrap CI
  без изменений; проверено на синтетической паре baseline==candidate
  (Δ = +0.0 везде, как ожидается).
- Добавлен absolute-режим для одноревизионного прогона (раньше скрипт в этом
  случае падал с `ValueError`): абсолютные p50/p95 по worker-round медианам
  + число worker-сэмплов + max RSS. Никакой paired Δ без baseline не заявляется.
- В обоих режимах добавлена таблица счётчиков. Если CSV старый (нет колонок
  `stats_*`/`cache_hits`) — печатается явная строка `Counters: n/a …`
  вместо изобретённых значений.
- Счётчики агрегируются по (revision, case, tier); если значения по строкам
  различались бы, печатался бы честный диапазон min–max. В этом прогоне каждое
  значение единственно (см. ниже).

## Команда запуска (дословно)

```sh
export PATH="$HOME/.local/bin:$PATH"
RUSTFLAGS="-C link-self-contained=no -C link-arg=-fuse-ld=bfd" cargo build --release --example safety_pipeline_bench
target/release/examples/safety_pipeline_bench > tmp_bench/p0_pipeline_v2.csv
python3 benchmarks/safety_pipeline_report.py tmp_bench/p0_pipeline_v2.csv
```

Сэмплы: 11 rounds. На каждую пару (case × tier × state) — **11 worker-сэмплов**;
cold = 1 timed compile в worker, warm = 1 untimed warmup + 10 timed compiles
(110 строк, но 11 worker-медиан; коррелированные warm-итерации независимыми
не считаются). При 11 сэмплах nearest-rank p95 равен максимуму медиан.
`cold` = холодный процесс и пустой process-local incremental cache, не flush
OS page cache. Raw CSV — в ignored `tmp_bench/p0_pipeline_v2.csv`, в Git не добавлен.

Сравнение с предыдущим (pre-integration) прогоном: счётчики по всем 726 строкам
совпали **один в один** (0 расхождений по stats_* и cache_hits, проверено
программно по парам case/tier/state/round/iteration) — как и ожидалось, это те же
финальные stats, только без пересчёта. Времена в таблице ниже — новый прогон
(shared host, расходятся между прогонами как обычно); таблица счётчиков
неизменна относительно предыдущего прогона.

## Вывод отчётника (дословно)

```
Single-revision run (no baseline): absolute values over worker-round medians.
| Case | Tier | State | p50/p95 µs | Worker samples | Max RSS KiB |
|---|---|---|---:|---:|---:|
| calls32 | O0 | cold | 939.86/1001.49 | 11 | 6212 |
| calls32 | O0 | warm | 603.55/636.47 | 11 | 6572 |
| calls32 | O2 | cold | 1288.96/1419.47 | 11 | 6504 |
| calls32 | O2 | warm | 874.15/1052.72 | 11 | 7040 |
| linear128 | O0 | cold | 2037.51/2558.84 | 11 | 7004 |
| linear128 | O0 | warm | 1639.19/1864.54 | 11 | 7564 |
| linear128 | O2 | cold | 5883.90/6316.11 | 11 | 7072 |
| linear128 | O2 | warm | 4501.45/4725.43 | 11 | 8396 |
| tiny | O0 | cold | 156.84/280.17 | 11 | 4268 |
| tiny | O0 | warm | 23.22/24.48 | 11 | 4280 |
| tiny | O2 | cold | 204.06/271.77 | 11 | 4312 |
| tiny | O2 | warm | 32.20/41.99 | 11 | 4312 |
Counters: VerificationStats from BuildArtifact.verification_stats (the verified revision's stats as returned by the compile API) and SuperoptReport.incremental_cache_hits.
| Revision | Case | Tier | Functions | Expressions | Statements | CFG terms | Signature lookups | Max pending | Cache hits cold | Cache hits warm |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| candidate | calls32 | O0 | 33 | 163 | 66 | 0 | 64 | 36 | 0 | 0 |
| candidate | calls32 | O2 | 1 | 96 | 33 | 0 | 0 | 35 | 0 | 1 |
| candidate | linear128 | O0 | 2 | 389 | 131 | 0 | 2 | 131 | 0 | 0 |
| candidate | linear128 | O2 | 2 | 260 | 2 | 0 | 2 | 256 | 0 | 2 |
| candidate | tiny | O0 | 1 | 1 | 1 | 0 | 0 | 2 | 0 | 0 |
| candidate | tiny | O2 | 1 | 1 | 1 | 0 | 0 | 2 | 0 | 1 |
```

## Как читать счётчики

- Stats описывают **финальную** программу после оптимизации соответствующего
  тира, поэтому O0 и O2 расходятся содержательно, а не шумно: у `calls32` на O2
  33 функции схлопываются whole-program фазой в 1 (expressions 96, statements 33,
  signature lookups 0 — вызовы убраны оптимизатором, а на O0 сохранены:
  33 функции, 64 lookup'а = 2 на retained call), у `linear128` на O2 цепочка
  из 128 lets сворачивается до 2 statements при 260 expressions.
- `cfg_terms = 0` на всех fixtures: tiny/linear128/calls32 — прямолинейные
  программы без CFG-термов; это не «счётчик сломан», а честный ноль workload'а.
  Для ненулевых cfg_terms нужен fixture с ветвлением/циклами.
- Cache hits: на O0 всегда 0 — tiers выходит до cached-фазы, кеш не
  консультируется. На O2 cold всегда 0 (свежий процесс, пустой
  process-local `INCREMENTAL_FUNC_CACHE`), warm равен числу функций,
  дошедших до cached-фазы после whole-program фазы: tiny 1, calls32 1,
  linear128 2. То есть warm-выигрыш на O2 реален и измеряется именно этим
  счётчиком, а не косвенно по времени.
- Времена между cold и warm на O0 тоже различаются (без cache hits):
  это эффект остальных process-local кешей/аллокаторов, не incremental cache.

## Границы

Одноревизионный absolute baseline на shared/unpinned sandbox без baseline
executable: paired Δ% не заявляется. Числа несопоставимы напрямую с B1/B2/P4
таблицами `docs/SAFETY_BENCHMARK.md` (другой host/toolchain; там rustc
1.92 nightly и B1/B2 пары). Для paired A/B достаточно собрать второй драйвер
старой ревизии тем же обновлённым `examples/safety_pipeline_bench.rs` и
передать его путём аргументом — отчётник сам выберет A/B-режим.
