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
# Optional case filter; useful with item-level profiling:
GOLDA_FRONTEND_ITEM_TIMINGS=1 cargo run --release --example frontend_profile_bench -- 3 super_comptime
```

The executable performs two untimed frontend warmups per case, then 15
independent frontend invocations. It also times a separate lexer-only pass 15
times per case. It reports source bytes, lexed token count, resulting SIR
function count, lexer p50, frontend p50, nearest-rank p95, minimum, and maximum
in microseconds. Lexer and frontend samples are separate measurements; do not
subtract their p50 values as if they were paired. An optional exact case name
as the second argument limits the run to one fixture. Setting
`GOLDA_FRONTEND_ITEM_TIMINGS=1` additionally writes CSV-like top-level item
parse durations to stderr; this diagnostic path has extra timing and label
allocation overhead, so use it to find expensive items, not as a performance
measurement. The fixtures cover a tiny example, repeated identifier lookup,
many unused and called functions, generics/ADTs/defer, traits/impls/views, and
super-comptime.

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
| tiny_hello | 414 | 55 | 2 | 1.135 | 31.802 | 62.884 | 28.378 | 62.884 |
| identifier_chain_512 | 17,434 | 3,080 | 1 | 72.454 | 1,280.483 | 1,569.447 | 1,159.147 | 1,569.447 |
| unused_functions_400 | 31,542 | 12,015 | 1 | 190.509 | 2,565.463 | 3,868.062 | 2,329.345 | 3,868.062 |
| called_functions_400 | 39,832 | 14,415 | 401 | 254.799 | 6,435.180 | 7,374.467 | 6,001.976 | 7,374.467 |
| generics_adts_defer | 8,009 | 1,659 | 13 | 40.358 | 1,300.424 | 1,471.742 | 1,248.235 | 1,471.742 |
| traits_impls_views | 8,174 | 1,871 | 50 | 45.947 | 3,107.347 | 3,640.581 | 2,993.590 | 3,640.581 |
| super_comptime | 2,304 | 549 | 52 | 18.148 | 11,002.145 | 11,524.745 | 10,760.882 | 11,524.745 |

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
`/tmp/frontend-before-opt-final.csv` in the sandbox and is not part of the repository.
The optional item-level profile was disabled for this timed run.

Initial observations, not a sampling-profiler attribution: `super_comptime` is
the slowest fixture despite having only 549 tokens. Its separate lexer p50 is
about 11 µs versus roughly 11.1 ms for the frontend; this points away from raw
lexing as the main cost and toward semantic/comptime/deferred-body work. The
lexer p50 is also a relatively small fraction of the identifier and called
function cases. Separate runs make these ratios directional, not exact phase
attribution. Item-level instrumentation showed the `@code_size_of(leaf)`
statement in that fixture taking roughly 11 ms by itself. The implementation
now verifies the full program but emits only the requested function. The
regression test checks that this reports exactly the same size as full-program
emission for several functions, including a called function and one with an
unrelated function present.

Two post-change 15-sample runs measured `super_comptime` at 10,089/10,831 µs
and 10,069/10,456 µs (p50/p95), versus 11,002/11,525 µs in the pre-change
run. These are directionally better but are not paired or controlled results,
so they do not establish a reliable frontend speedup. Diagnostic phase timings
measured 8.7–11.6 ms for `VerifiedProgram::new` plus target verification, about
15–33 µs for setup and single-function emission, and under 0.1 µs for the
additional CPU check. Verification now clearly dominates this query; reducing
its cost must preserve the full-program verification boundary. The tiny and
identifier cases show scheduler outliers; use paired A/B runs for future
comparisons.
