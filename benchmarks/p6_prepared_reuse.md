# PreparedProgram reuse measurement (integration packet, phase 4)

Question: prepare-once + N executions vs prepare-per-call — when does
reuse pay? Measured by `tests/p6_prepared_reuse_tests.rs`
(`#[ignore]`, run with `--release --ignored --nocapture`); medians of 5
batches. Environment: this sandbox, x86_64 Linux, release profile
(rustc 1.99.0). Function under test: medium — a 64-element array loop
plus a 16-slot heap-buffer write/read loop (observations emitted).

| Metric | µs/call |
|---|---|
| prepare (`PreparedProgram::new`) | 2.2 |
| execute (`replay_record`, prepared) | 27.6 |
| A: prepare-per-call (direct, n=300/cell) | 29.9 |
| B: prepare-once + reuse (direct, n=300/cell) | 27.9 |
| prepare share of per-call cost | 7.3% |

Projected totals (prepare P=2.2µs, execute E=27.6µs):

| N | A = N·(P+E) | B = P+N·E | saved |
|---|---|---|---|
| 10 | 298 µs | 278 µs | 6.6% |
| 100 | 2,975 µs | 2,760 µs | 7.2% |
| 1,000 | 29,753 µs | 27,584 µs | 7.3% |
| 10,000 | 297,526 µs | 275,818 µs | 7.3% |

## Conclusion

Reuse pays off from the second execution onward (any N≥2, since B−A =
−(N−1)·P), but for medium functions the ceiling is the prepare share of
per-call cost — ~7% here because execute ≫ prepare (27.6µs vs 2.2µs);
a >25% win requires prepare ≥ execute/3, i.e. tiny cases replayed over
a large program. Reuse is hygiene, not an optimization lever, at this
scale. (No JIT, per instructions.)
