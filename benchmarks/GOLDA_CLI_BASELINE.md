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
end-to-end reference; прежний `FRONTEND_BASELINE.md` остаётся только внутренним
frontend microbenchmark и диагностическим инструментом.

## Проверенная оптимизация `@code_size_of`

Для scalar-функций без вызовов, aggregate/string типов и сложных SIR-конструкций
`@code_size_of` теперь полностью верифицирует изолированную копию только
запрошенной функции и эмитит её. Публичный API и все остальные случаи сохраняют
полную верификацию программы; сложные функции в frontend используют прежний
путь. Критерий допуска консервативный: только scalar params/locals/result,
`let`/assign/expression/return/if и int/bool/var/unary/binary expressions.

Парный A/B: baseline CLI из коммита
`4d78d7e993baed2d91179873afcc4619fe8ab433` против кандидата с изменением,
15 повторов, порядок чередовался. Для `examples/16_v10_super_comptime_and_selfhost_kit.gld`
Golda CLI wall p50 снизился с **48,092 µs** до **40,768 µs** (медиана парных
изменений **−15.22%**); p95 — 56,691 → 44,293 µs. Время, напечатанное самим
Golda, p50: **46,078 → 38,975 µs**. В этом файле `main` содержит
`@code_size_of(leaf)`; дополнительная item-диагностика показала, что время
парсинга/lowering этого item упало примерно с **13.0 ms** до **3.0 ms**. Остальные
compile inputs изменились примерно на −0.3%…−1.6%, что неотличимо от шума и не
считается универсальным ускорением.

На трёх argv-driven native workloads медианные парные изменения составили
−0.18%, +0.79% и +0.38% — убедимого изменения runtime нет. Более сильная
проверка: Golda до и после создал байт-в-байт одинаковые ELF для runtime fixture
и для `examples/16`; SHA-256 обоих вариантов совпал, а вывод `examples/16` также
совпал. Хэши before/after: `examples/16` —
`42228d4c682f56f4e3be77ceb0dea76e26ed3caea37e5cd080e884fa87fbea9d`, runtime
fixture — `cccd705bfef7f4903af3088dab9e19f7aae93b778687b32c6bef3d68cf57949d`.
То есть эта compile-time оптимизация не изменила проверенные программы. Парные
raw samples: `benchmarks/golda_cli_results/isolated-code-size.csv`.

## Optimizer: skip verification when a pass leaves SIR unchanged

A profile of the full CLI compile for the super-comptime workload showed that
four whole-program SIR verifications within O3 took about 41 ms total; three
followed optimizer phases that can leave IR unchanged. After Futamura,
pre-supercompile, and supercompile, full verification now runs only if the phase
actually changed the program. Futamura reports change and also compares the
string pool; pre-supercompile and supercompile compare the exact `SirFunc` before
and after. The previous verifier remains a required barrier after any change.
When IR is byte-for-byte unchanged, verification of that same IR is omitted.

Paired A/B against the CLI baseline at
`ecc1087b254a0b4b47b1fee1a66185e8c0d93247`, 15 alternating samples:

| Source | CLI wall p50 before → after | Median paired change |
|---|---:|---:|
| `golda_05_futamura_simd_shader` | 6,879 → 6,372 µs | −8.03% |
| `golda_06_futamura_cyclic_vm` | 11,041 → 9,024 µs | −17.90% |
| `golda_07_futamura_cogen_regex` | 8,722 → 6,961 µs | −20.39% |
| `golda_cli_runtime` | 8,851 → 7,525 µs | −14.67% |
| `16_v10_super_comptime_and_selfhost_kit` | 42,529 → 33,347 µs | −21.76% |

For the super-comptime case, Golda-reported compile time p50 decreased from
40,592 to 31,380 µs. Paired sample changes had median −21.76%, p10…p90
−25.72…−17.50%. The four simplest workloads changed −3.45%…+0.24%; this is not
a claim of a large general effect on short compile jobs.

Paired runtime changes for arith/branch/array were +0.41%, −0.19%, and −0.77%,
consistent with noise and not evidence of runtime speedup. The runtime fixture
and `examples/16` produced byte-identical before/after ELF files; `examples/16`
output matched as well. `golda_06`'s ELF differs between variants, but both
binaries ran successfully and its in-program assertion passed in the benchmark.
Raw paired samples: `benchmarks/golda_cli_results/noop-phase-verification.csv`.

## Portable SSE2 static qword-array reduction

`emit_superscalar_4way_slice_sum` now has a portable x86-64 SSE2 path for
statically sized 16…128-element qword arrays. It adds two elements per packed
`paddq`, fully unrolls the reduction, horizontally combines the two lanes, and
uses a scalar tail for odd array lengths. Existing AVX2/AVX-512 paths still take
precedence when their CPU profile is enabled. It accelerates `array_sum` and
matching fixed-array summation loops that the optimizer lowers to the reduction
path; it is not a general vectorizer for arbitrary indexed loops.

The CLI/runtime fixture covers both 2,000,000 argv-driven repetitions of
`array_sum(values)` and the original explicit nested indexed loop over the same
64 values. Values are initialized at runtime; each generated binary asserts the
expected final total. Paired A/B used the previous compiler at
`0e2c9027a35adcf6b410f6881e4f59e56ec00d54` vs this change, 31 alternating
samples, default portable `x86-64` profile:

| Generated native-binary runtime | p50 before → after | Median paired change |
|---|---:|---:|
| 2M repeated 64-element `array_sum` | 18,217 → 7,873 µs | −56.41% |
| 2M repeated explicit 64-element indexed sum | 17,771 → 7,968 µs | −54.43% |
| 20M arithmetic iterations | 42,598 → 42,740 µs | −0.06% |
| 20M branch iterations | 14,655 → 14,611 µs | +0.49% |

For the `array_sum` and explicit-loop workloads, paired changes ranged from
−58.47% to −53.49% and −56.76% to −52.73% (p10…p90), respectively. This is a
repeatable runtime win for static qword-array reduction on the portable profile;
no speedup is claimed for arithmetic/branch workloads. Golda CLI compile p50 for
the runtime fixture was 8,082 → 7,979 µs (+0.13%, no meaningful compile-time
change). Correctness was tested at both portable baseline and native ISA
profiles, including an odd-length 17-element reduction to exercise the scalar
tail. Raw paired samples: `benchmarks/golda_cli_results/portable-sse2-array-sum.csv`.

## LICM: repeated invariant fixed-array sums

The LICM pass recognizes the narrow loop form `acc = acc + array_sum(fixed_array)`
when the loop is serial and the array is not mutated or rebound in the body. It
computes the reduction once in the loop preheader and reuses that value on each
iteration. Other loop forms remain unchanged.

Paired A/B used the compiler at base commit
`ba4496ba99bc57a9181def510aff9488ab4cf0ab` vs this change, 31 alternating
samples, default portable `x86-64` profile:

| Generated native-binary runtime | p50 before → after | Median paired change |
|---|---:|---:|
| 2M repeated 64-element `array_sum` | 7,771 → 879 µs | −88.68% |
| 2M explicit indexed-array loop | 7,836 → 7,660 µs | +0.66% |
| 20M arithmetic iterations | 42,634 → 42,718 µs | +0.15% |
| 20M branch iterations | 14,700 → 14,615 µs | −0.73% |

The win is specific to the repeated invariant reduction; the other runtime cases
show no material change. Correctness is covered for positive, zero, and negative
trip counts on baseline and native CPU profiles; all 143 compiler integration
tests and 68 library tests passed. Raw paired samples:
`benchmarks/golda_cli_results/repeated-array-sum-licm.csv`.

## Canonicalize full-range fixed-array reductions

LICM now recognizes a serial loop over exactly `0..N` whose only body statement
adds `array[iter]` to its accumulator, where `N` is the fixed integer-array
length. It rewrites that reduction to `array_sum(array)`, allowing the existing
portable SIMD reduction backend to handle explicit indexed loops as well. The
narrow form and unchanged-array requirement avoid changing loops with additional
work or writes.

Paired A/B used base commit
`b6acc8a099048abc188edac52fb1f68de13c5f18` vs this change, 31 alternating
samples, default portable `x86-64` profile:

| Generated native-binary runtime | p50 before → after | Median paired change |
|---|---:|---:|
| 2M repeated 64-element explicit indexed reduction | 10,846 → 858 µs | −91.84% |
| 2M repeated 64-element `array_sum` | 894 → 886 µs | −1.63% |
| 20M arithmetic iterations | 52,426 → 52,667 µs | +0.07% |
| 20M branch iterations | 20,302 → 20,265 µs | +0.05% |

The speedup is specific to the explicit indexed reduction; arithmetic and branch
workloads were unchanged within noise. The integration test checks positive,
zero, and negative outer trip counts for the indexed and `array_sum` forms on
baseline and native CPU profiles. Raw paired samples:
`benchmarks/golda_cli_results/indexed-array-reduction-licm.csv`.

## SIR escape analysis: promote loop-local small buffers

The existing `sroa_escape` pass stack-promoted small constant-size `OwnedBuf`s,
but only discovered top-level allocation statements. It now also discovers
allocations nested in `if`, `for`, and `while` bodies that its rewriter supports,
while retaining the strict local-use / non-escape proof. Each loop-body allocation
reinitializes its frame-backed array, and `free_buf` becomes a no-op. The SIR
rewrite also now recognizes the actual three-operand `buf_read(buffer, index,
fallback)` form and preserves its fallback value; unsupported expression shapes
that hide a buffer reference conservatively fail the promotion proof.

Paired A/B used base commit
`3d397fcf62083a35cd31c0c1111edf0304d55eed` vs this change, 31 alternating
samples, default portable `x86-64` profile. The allocation benchmark is a
separate generated program so its enlarged stack frame cannot affect the other
runtime cases:

| Generated native-binary runtime | p50 before → after | Median paired change |
|---|---:|---:|
| 20K iterations of allocate/write/read/free for an 8-int buffer | 136,087 → 355 µs | −99.74% |
| 20M arithmetic iterations | 54,059 → 53,322 µs | −2.34% |
| 20M branch iterations | 20,264 → 20,285 µs | +0.42% |
| 2M repeated 64-element `array_sum` | 945 → 923 µs | −5.08% |
| 2M explicit indexed-array reduction | 863 → 865 µs | −1.28% |

The large gain is specific to the repeated allocation workload; the other
runtime cases show no material regression. Correctness coverage asserts a
positive, zero, and negative loop trip count on baseline/native profiles and
checks an out-of-bounds `buf_read` fallback survives the rewrite. Raw paired
samples: `benchmarks/golda_cli_results/loop-buffer-stack-promotion.csv`.

## Complete stack promotion through Switch and direct-CFG SIR

The stack-promotion candidate walk and rewrite now cover `SirStmt::Switch`
(case bodies, default body, and scrutinee) and `SirStmt::CfgGraph` (each block's
statements and branch/return terminator expressions). The local-use proof already
understood these forms; extending collection and rewriting keeps promotion from
leaving an `OwnedBuf` reference in control-flow nodes that were previously copied
through unchanged. Direct SIR tests execute both forms with the memory oracle,
check the return value and verify that heap allocation count drops to zero.

A separate 31-sample source-level match workload (20K iterations, one small
buffer allocated in a selected arm) was also measured against base commit
`97880d709606f483ce43b906ed80f79ec4639626`:

| Generated native-binary runtime | p50 before → after | Median paired change |
|---|---:|---:|
| 20K match-arm buffer iterations | 167 → 165 µs | −0.14% |

This is no measurable runtime gain; source-level match currently does not show
the missed-SIR-pattern case, so this change is a correctness/completeness fix for
Switch/CFG SIR rather than a general speedup claim. The strong measured runtime
wins remain the loop-local buffer and array cases above. Raw paired samples:
`benchmarks/golda_cli_results/switch-cfg-stack-promotion.csv`.

## Bounded dynamic-size buffer stack promotion

Stack promotion now also accepts `alloc_buf(n)` when the SIR interval proves
`1 <= n <= 64`. It reserves a fixed stack array at the proven maximum while
storing and returning the actual runtime length. Promotion is refused when any
buffer access cannot be proven valid for every length in the interval; the
original heap path remains in that case. The benchmark fixture obtains both its
loop count and requested buffer length from argv, validates/refines the size to
`1..=8`, and writes/reads only index zero.

Paired A/B compares base commit `adec73d28eca33d7e96e472ebc5f5c29b4b00653`
against the working tree, with the same Rust 1.100.1 toolchain (installed via
PyPI `rustc-bin`), release compiler builds, default `x86-64` target profile,
20,000 runtime iterations and 31 alternating samples. Runtime includes starting
the generated executable; every run validates its result in-program.

| Generated native runtime | p50 before → after | Paired median change | p10…p90 paired change |
|---|---:|---:|---:|
| 20K dynamic-size alloc/write/read/free iterations, size 8 | 144,045 → 375 µs | −99.73% (about 384× faster) | −99.80%…−99.60% |

The gain is specific to the repeated small-buffer allocation workload: this
change removes 20,000 heap allocations in the measured run. Golda-reported
compile p50 for this fixture was 3,771 → 5,056 µs; the compile-time delta was
noisy (paired median +25.55%, p10…p90 −11.30%…+61.13%) and is not claimed as a
stable general compile-time regression. Both before/after executables also
passed correctness runs at requested sizes 1, 4, and 8. Raw paired samples:
`benchmarks/golda_cli_results/dynamic-bounded-buffer-promotion.csv`.
