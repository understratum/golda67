# Golda frontend baseline

This benchmark measures the Golda frontend only: source text through
`SinglePassCompiler::compile_unoptimized()` to the resulting SIR. It does not
include optimization passes, the post-frontend verifier, machine-code emission,
CLI startup, file I/O, or execution of the generated program.

## Run

From the repository root with the same Rust toolchain and release profile for
all comparisons:

```sh
cargo run --release --example frontend_profile_bench -- 15 > /tmp/frontend.csv
```

The executable performs two untimed frontend warmups per case, then 15
independent frontend invocations. It also times a separate lexer-only pass 15
times per case. It reports source bytes, lexed token count, resulting SIR
function count, lexer p50, frontend p50, nearest-rank p95, minimum, and maximum
in microseconds. Lexer and frontend samples are separate measurements; do not
subtract their p50 values as if they were paired. The fixtures
cover a tiny example, repeated identifier lookup, many unused and called
functions, generics/ADTs/defer, traits/impls/views, and super-comptime.

For comparisons, build the candidate and baseline with the same compiler,
release flags, target, and machine. Run A/B variants in alternating order,
with no concurrent builds or benchmark load; preserve raw CSVs and record the
source revision, `rustc -Vv`, CPU/OS, and command. Use paired samples and report
p50/p95 and ranges rather than comparing a single best run. The benchmark is
in-process, so it excludes CLI/process startup by design.

`examples/lexer_bench.rs` remains the narrower lexer-only microbenchmark, and
`examples/lazy_analysis_bench.rs` remains a targeted deferred-body benchmark;
neither should be treated as a complete frontend profile.

## Initial measurement status

## Captured baseline

Captured on the current branch before frontend implementation changes, using
15 samples per case. This is an initial baseline on a shared 2-vCPU sandbox, not
an isolated-machine result. Results are microseconds; p95 is nearest-rank and
can be sensitive to scheduler noise on this host.

| Case | Bytes | Tokens | SIR functions | Lexer p50 µs | Frontend p50 µs | Frontend p95 µs | Frontend min µs | Frontend max µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| tiny_hello | 414 | 55 | 2 | 1.157 | 32.049 | 37.664 | 29.453 | 37.664 |
| identifier_chain_512 | 17,434 | 3,080 | 1 | 71.445 | 1,470.062 | 2,514.429 | 1,263.205 | 2,514.429 |
| unused_functions_400 | 31,542 | 12,015 | 1 | 307.372 | 2,613.394 | 3,143.632 | 2,273.177 | 3,143.632 |
| called_functions_400 | 39,832 | 14,415 | 401 | 242.019 | 7,083.129 | 9,214.973 | 5,933.282 | 9,214.973 |
| generics_adts_defer | 8,009 | 1,659 | 13 | 32.190 | 1,217.472 | 1,719.930 | 1,138.145 | 1,719.930 |
| traits_impls_views | 8,174 | 1,871 | 50 | 62.112 | 3,908.043 | 4,234.072 | 2,934.042 | 4,234.072 |
| super_comptime | 2,304 | 549 | 52 | 10.097 | 9,719.643 | 11,481.068 | 9,494.392 | 11,481.068 |

Environment: Linux x86-64, kernel `6.1.158+`, Intel Xeon @ 2.60 GHz, 2 vCPUs;
`rustc 1.100.1 (20ddd0171 2026-11-25)`, LLVM 23.1.5, release profile from
`Cargo.toml`. The toolchain was installed in a temporary Python virtual
environment with `pip install rustc-bin==1.100.1`. For this prebuilt wheel, the
system linker was selected with:

```sh
RUSTFLAGS='-C linker=cc -C linker-flavor=gcc -C link-self-contained=no -C linker-features=-lld'
```

The source files and benchmark inputs were unchanged between the baseline
measurement and this record. The raw CSV was emitted to
`/tmp/frontend-baseline-v2.csv` in the sandbox and is not part of the repository.

Initial observations, not a sampling-profiler attribution: `super_comptime` is
the slowest fixture despite having only 549 tokens. Its separate lexer p50 is
about 10 µs versus roughly 9.7 ms for the frontend; this points away from raw
lexing as the main cost and toward semantic/comptime/deferred-body work. The
lexer p50 is also a relatively small fraction of the identifier and called
function cases. These are separately timed runs, so ratios are directional,
not exact phase attribution. The tiny and identifier cases show scheduler
outliers; use paired A/B runs for future comparisons.
