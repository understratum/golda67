# Optimizer A/B: e-graph and GVN

## Reproduce

Build two release `golda` executables with the same Rust toolchain, target,
profile and flags from otherwise identical source snapshots. For an isolated
comparison, replace only the optimization being tested in the before snapshot;
record the source revisions and uncommitted changes separately. Then run:

```sh
python3 benchmarks/egraph_ab.py \
  --before /absolute/path/to/before/golda \
  --after /absolute/path/to/after/golda \
  --samples 15 --stress both --ipc > optimizer-results.json
python3 -m unittest discover -s benchmarks -p test_egraph_ab.py -v
```

Requires Linux x86-64, Python 3 and GNU `time` or BusyBox with its `time`
applet. No network access is used. The harness alternates A/B order, uses one
unrecorded warmup pair and fresh compiler/native processes, and checks exit
status and exact stdout/stderr across all runs. The generated stress cases
also check computed results; real Futamura cases are differential comparisons,
not independent correctness oracles. The JSON contains each sample, min/max,
median, paired median percentage changes, source/compiler/binary hashes,
platform and CPU. Earlier results in `EGRAPH_AB.md` and `GVN_AB.md` used the
older harness, so timings are not directly comparable to this run.

`--ipc` attempts a `perf stat` probe. If the executable or permissions are
missing, JSON gives the reason and no IPC numbers. If available, counters are
collected in separate compiler/runtime executions, whose results are checked;
these extra executions do not affect recorded wall-time samples. Failures or
unavailable counters fail closed rather than being reported as zero. Hardware
counter multiplexing and short runs can still make IPC unreliable.

RSS is the direct child's Linux `wait4` high-water RSS reported by external
`time`, in KiB; this is not a concurrent process-tree sum. Its lightweight
wrapper avoids charging the Python benchmark's pre-exec memory to the child.
The harness calibrates against a child's `getrusage`: some BusyBox builds
multiply already-KiB `ru_maxrss` by the page size in KiB, so the detected factor
is corrected and recorded. Calibration fails closed for an unexpected scale.
Wall time includes process and `time` wrapper startup; very short runtime
numbers are dominated by this overhead. Runs were not CPU-pinned or isolated,
and medians and min/max do not establish statistical significance.

## Example: combined stages 1 and 2

`optimizer_ab_example.json` contains all 15 paired samples from Linux x86-64,
Intel Xeon 2.60 GHz, Rust 1.92 nightly, release build, Golda O2 and
`RUSTFLAGS=-Zcrate-attr=feature(atomic_try_update)`. The before snapshot was
identical to the after worktree except `src/egraph.rs` from commit
`51cb52217092828dace4f85ff5f7d30210be6e47` and the original GVN
Debug-string comparison. The snapshots include other uncommitted work; this is
not a comparison with a clean `main`. The measured after binary predates the
later bare-metal UART fix; rebuild both compilers for a new run. The `perf` executable was absent, so IPC
was not measured. BusyBox `time` calibration factor was 4.

Times are median [minimum–maximum], in milliseconds. RSS is median [min–max]
of compiler peak RSS in KiB. Runtime includes wrapper startup.

| Case | Compile before | Compile after | Compiler RSS before | Compiler RSS after | Runtime before | Runtime after | Bytes before/after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Futamura shader | 8.321 [8.046–9.435] | 8.159 [7.847–8.742] | 7800 [7664–7936] | 7788 [7680–8028] | 58.588 [58.224–62.190] | 58.794 [58.317–62.977] | 1256 / 1256 |
| Futamura cyclic VM | 13.318 [13.009–15.368] | 13.111 [12.852–20.435] | 7704 [7540–7944] | 7744 [7560–7968] | 114.162 [112.890–120.812] | 113.686 [112.803–127.943] | 1048 / 1048 |
| Futamura cogen regex | 10.691 [10.055–11.667] | 10.524 [10.169–10.990] | 7864 [7568–8104] | 7936 [7676–8144] | 91.337 [87.001–94.853] | 92.093 [87.328–94.357] | 1472 / 1472 |
| Generated e-graph stress | 333.388 [305.999–394.588] | 306.445 [294.304–390.256] | 52836 [52568–57004] | 53656 [52736–55372] | 0.687 [0.622–0.781] | 0.663 [0.640–0.781] | 247184 / 247184 |
| Generated GVN stress | 157.191 [156.330–161.254] | 121.532 [120.028–124.583] | 11016 [10828–11196] | 11188 [10744–11468] | 0.587 [0.559–0.698] | 0.587 [0.544–0.667] | 9776 / 9776 |

The GVN stress workload intentionally exercises nested commutative keys and is
not representative of all programs. The two synthetic runtime measurements
are too short to distinguish program performance from startup. The cyclic VM
and GVN stress generated multiple binary hashes within each version; matching
output on these inputs does not establish whole-compiler binary determinism.
