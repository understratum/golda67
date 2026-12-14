# E-graph A/B measurement

`python3 benchmarks/egraph_ab.py --before /absolute/path/to/old/golda --after /absolute/path/to/new/golda --samples 9`

The two release binaries should be built with the same Rust, flags and source
snapshot; the only intended difference is `src/egraph.rs`. Each compilation
starts a fresh compiler process. The benchmark alternates order, performs one
untimed warmup per case, checks native output and exit status, reports medians,
individual-run range, binary sizes and SHA-256 values, and computes the median
of paired percentage changes. The current harness also measures peak RSS and
can collect IPC in separate runs with `--ipc`; see `OPTIMIZER_AB.md`. The
historical run below predates those additions. Startup and OS scheduling are
significant at these durations; results are not a general speedup claim.

## Example run

Linux x86-64 container, Intel Xeon 2.60 GHz, Rust/Cargo 1.92 nightly,
`RUSTFLAGS=-Zcrate-attr=feature(atomic_try_update)`, release compilers, O2,
9 measured pairs. The before tree used the same worktree snapshot with only
`src/egraph.rs` replaced by its pre-change version. Times in milliseconds:

| Case | Compile before | Compile after | Runtime before | Runtime after | Binary bytes before/after |
| --- | ---: | ---: | ---: | ---: | ---: |
| Futamura shader | 8.250 | 8.178 | 69.125 | 69.345 | 1256 / 1256 |
| Futamura cyclic VM | 12.460 | 11.904 | 108.725 | 116.767 | 1048 / 1048 |
| Futamura cogen regex | 9.970 | 9.803 | 66.009 | 65.859 | 1472 / 1472 |
| Generated expression stress | 301.577 | 293.766 | 1.597 | 1.559 | 247184 / 247184 |

Compile paired median changes were respectively -1.08%, -0.47%, +1.51%, and
-1.84%; variance and cross-process startup preclude a firm performance claim.
For three cases the binaries were byte-identical across both builds. The cyclic
VM produced the same *two* distinct hashes with both builds (also reproduced
in independent repeated invocations), so whole-compiler byte determinism is
already not established on that case. This benchmark does not locate the
existing nondeterminism or prove it harmless. E-graph-specific deterministic
output is checked separately by the unit tests.
