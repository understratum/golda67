# GVN structural-key A/B

Run `python3 benchmarks/egraph_ab.py --before /path/to/before/golda --after /path/to/after/golda --stress gvn --samples 15`. Both release builds should use the same compiler, flags and worktree snapshot, differing only in the GVN operand comparison (`format!("{key:?}")` versus structural ordering). The generator creates 60 functions with nested commuted arithmetic, consumes their results, and checks a computed expected result. The harness also checks stdout, stderr and exit code on every run, alternates order, and uses one warmup. See `EGRAPH_AB.md` for general limitations.

Example: Linux x86-64, Intel Xeon 2.60 GHz, Rust 1.92 nightly, release builds with `RUSTFLAGS=-Zcrate-attr=feature(atomic_try_update)`, Golda O2, 15 measured pairs after other tests completed. Median milliseconds:

| Case | Compile before | Compile after | Median paired compile delta | Runtime before | Runtime after | Binary bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Futamura shader | 8.168 | 8.272 | -0.29% | 58.861 | 58.842 | 1256 |
| Futamura cyclic VM | 12.884 | 12.884 | -0.97% | 113.148 | 115.432 | 1048 |
| Futamura cogen regex | 10.531 | 10.100 | -3.73% | 91.125 | 90.579 | 1472 |
| Generated GVN stress | 161.085 | 120.984 | -24.61% | 0.353 | 0.355 | 9776 |

The percentage is the median of paired changes, not the ratio of the two reported medians. The synthetic case favors repeated nested keys and demonstrates a workload-specific compile-time improvement, not a general runtime speedup. The other cases are short and sensitive to process startup and scheduling. The cyclic VM produced two binary hashes on both versions, as previously observed; the synthetic case produced 15 different binary hashes within each version. Successful native checks do not prove whole-compiler determinism or correctness for all programs. This change makes the GVN key comparison deterministic; it does not address unrelated compiler nondeterminism.
