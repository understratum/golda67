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

The executable performs two untimed warmups per case, then 15 independent
frontend invocations. It reports source bytes, lexed token count, resulting SIR
function count, p50, nearest-rank p95, minimum, and maximum in microseconds.
The lexer pass used to count tokens is outside the timed region. The fixtures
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

| Case | Bytes | Tokens | SIR functions | p50 µs | p95 µs | Min µs | Max µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| tiny_hello | 414 | 55 | 2 | 32.696 | 119.528 | 30.861 | 119.528 |
| identifier_chain_512 | 17,434 | 3,080 | 1 | 1,298.574 | 1,607.826 | 1,191.105 | 1,607.826 |
| unused_functions_400 | 31,542 | 12,015 | 1 | 2,538.238 | 3,390.001 | 2,216.819 | 3,390.001 |
| called_functions_400 | 39,832 | 14,415 | 401 | 6,635.132 | 8,846.474 | 5,856.772 | 8,846.474 |
| generics_adts_defer | 8,009 | 1,659 | 13 | 1,315.104 | 1,374.730 | 1,246.734 | 1,384.414 |
| traits_impls_views | 8,174 | 1,871 | 50 | 3,049.475 | 3,780.318 | 2,658.134 | 3,780.318 |
| super_comptime | 2,304 | 549 | 52 | 10,474.350 | 11,741.283 | 9,447.503 | 11,741.283 |

Environment: Linux x86-64, kernel `6.1.158+`, Intel Xeon @ 2.60 GHz, 2 vCPUs;
`rustc 1.100.1 (20ddd0171 2026-11-25)`, LLVM 23.1.5, release profile from
`Cargo.toml`. The toolchain was installed in a temporary Python virtual
environment with `pip install rustc-bin==1.100.1`. For this prebuilt wheel, the
system linker was selected with:

```sh
RUSTFLAGS='-C linker=cc -C linker-flavor=gcc -C link-self-contained=no -C linker-features=-lld'
```

The source files and benchmark inputs were unchanged between the baseline
measurement and this record. The raw CSV was emitted to `/tmp/frontend-baseline.csv`
in the sandbox and is not part of the repository.

Initial observations, not yet a profile attribution: `super_comptime` is the
slowest fixture despite having only 549 tokens, while repeated-function and
identifier cases scale differently. This suggests the next step should profile
semantic/comptime and token/lookahead work separately rather than assume one
lexer bottleneck. The tiny case has a large p95 outlier; use paired A/B runs for
future comparisons.
