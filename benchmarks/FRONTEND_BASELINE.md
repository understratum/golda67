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

No baseline numbers are recorded yet. The current Arena workspace does not have
`rustc` or `cargo` installed or on `PATH`, so the benchmark could not be built
or run here. Do not treat synthetic expected results or measurements from other
revisions as a baseline for this branch. Run the command above in a Rust-enabled
environment before making performance claims or selecting the next frontend
optimization.
