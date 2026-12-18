# Golda CLI и сгенерированные native-бинарники: baseline

Этот baseline измеряет пользовательский путь Golda, а не Rust frontend API:

1. отдельный процесс `golda build <source.gld> -o <artifact>` компилирует
   исходник Golda;
2. запускается ELF, созданный Golda, на фиксированном runtime workload.

`cargo build` только подготавливает исполняемый файл компилятора и никогда не
попадает в измеряемый интервал. Компилятор в репозитории сейчас реализован на
Rust; self-hosted-компилятора, написанного на Golda и компилирующего Golda,
пока нет. Поэтому данный baseline относится к существующему Golda CLI, а не к
несуществующей self-host сборке.

## Воспроизведение

После сборки CLI один раз, вне замеров:

```sh
cargo build --release --bin golda
python3 benchmarks/golda_cli_bench.py --samples 15 \
  --csv /tmp/golda-cli.csv
```

Для парного сравнения двух версий используйте исполняемые файлы, собранные из
одинакового дерева и одинаковыми флагами; порядок A/B чередуется внутри
каждого раунда:

```sh
python3 benchmarks/golda_cli_bench.py --samples 15 \
  --baseline-golda /path/to/before/golda \
  --golda /path/to/after/golda \
  --csv /tmp/golda-cli-ab.csv
```

Compile workloads — `benchmarks/golda_01`–`golda_07`, динамический runtime
fixture и `examples/16_v10_super_comptime_and_selfhost_kit.gld`. Compile wall
включает запуск CLI, чтение исходника, полную компиляцию и создание файла;
отдельно записывается время, напечатанное самим CLI. Runtime workload передаёт
количество итераций через argv в запущенную Golda-программу, а не использует
константу или прозрачный `black_box`; программы проверяют результаты внутри.
Измеряется запуск native-процесса вместе с его startup. Для сравнений нужны те
же исходники, `-O`/target/CPU, iteration counts и окружение. Используйте
парные проценты before/after, а не сравнение лучшего одиночного прогона.

В `golda_01_series` заявлено 500 млн итераций, но при однократном runtime-тесте
получилось около 0.5 ms — это не достоверный runtime workload (вероятно,
оптимизатор свёл его к более короткому вычислению). Поэтому он оставлен только
как compile input; runtime-таблица построена на динамическом argv fixture.

## Baseline

Снято до следующих оптимизаций, на коммите `4d78d7e993baed2d91179873afcc4619fe8ab433`
(включая уже смерженный PR #124), 15 samples на workload. Среда: Linux
x86-64, Intel Xeon Processor @ 2.60 GHz, 2 vCPU; rustc 1.100.1 / LLVM 23.1.5;
Golda собран release-профилем из `Cargo.toml`, Linux x86-64, O3, `x86-64` CPU
profile. Это общий sandbox, не изолированная машина. `p95` — nearest-rank.

### Компиляция через Golda CLI (µs)

Wall — полный `golda build` subprocess; `Golda p50` — длительность компиляции,
которую CLI сообщает в строке `Built ... in ... µs`.

| Исходник | Wall p50 | Wall p95 | Golda p50 |
|---|---:|---:|---:|
| `golda_01_series` | 3,155 | 3,904 | 1,180 |
| `golda_02_popcnt` | 3,264 | 3,786 | 1,384 |
| `golda_03_div_branch` | 3,685 | 4,465 | 1,849 |
| `golda_04_array_sum` | 3,517 | 4,468 | 1,728 |
| `golda_05_futamura_simd_shader` | 6,849 | 7,345 | 4,916 |
| `golda_06_futamura_cyclic_vm` | 10,976 | 14,276 | 9,132 |
| `golda_07_futamura_cogen_regex` | 8,538 | 11,640 | 6,583 |
| `golda_cli_runtime` | 8,701 | 12,701 | 6,746 |
| `16_v10_super_comptime_and_selfhost_kit` | 52,169 | 58,904 | 50,041 |

### Скорость созданного Golda native-бинарника (µs)

| Runtime workload | Work/input | p50 | p95 | min | max |
|---|---|---:|---:|---:|---:|
| `arith_20m` | 20 млн argv-bound xorshift/division iterations | 43,526 | 46,193 | 42,791 | 46,193 |
| `branch_20m` | 20 млн argv-bound PRNG/branch iterations | 15,050 | 16,750 | 14,656 | 16,750 |
| `array_2m` | 2 млн × 64-element array sum | 18,745 | 20,528 | 18,142 | 20,528 |

Исходные измерения: `benchmarks/golda_cli_results/baseline.csv`. Эти числа —
теперь end-to-end reference; прежний `FRONTEND_BASELINE.md` остаётся только
внутренним frontend microbenchmark и диагностическим инструментом.
