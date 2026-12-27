# O2 benchmark harness (v1)

Third-party-style harness: the same four tasks in Golda, Rust and C (plus an
optional Blood path), one command to build and run them, a correctness gate,
sha256 of every binary, build and run times, and raw logs. Losses are reported
as they are.

Part of phase O2 of the overtake plan (`docs/GOLDA_IDEAL_OVERTAKE_PLAN.md`,
which lives on branch `arena/2b627d7a-golda67`, not on `main`). This harness
does not change the compiler or any frozen file.

## Layout

```
benchmarks/o2_harness/
  README.md          this file
  run_o2.py          harness (Python 3 standard library only)
  tasks/<task>/      golda.gld, rust.rs, c.c  (same semantics, same output line)
  results/           o2_results.json, o2_results.md, logs/ (build logs, stdout)
```

## Tasks

| task | what it does | input | output line |
|---|---|---|---|
| `fib` | naive recursive Fibonacci | `black_box(35)` | `fib(35) = 9227465` |
| `sort` | bubble sort of 3000 LCG values (20-bit) + checksum | seed `black_box(12345)` | `sort n=3000 first=… last=… checksum=…` |
| `search` | naive 7-symbol substring search in a 50000-symbol LCG text, 400 passes | seed and passes via `black_box` | `search n=50000 passes=400 matches=800` |
| `arx` | 8-word ARX mixing (add, 32-bit rotate, xor), sha-like | rounds `black_box(2000000)` | `arx rounds=2000000 digest=… …` |

Why these tasks: the repo has no existing task with the fib / sort / search /
sha-like categories and a printed result. The `benchmarks/golda_01..04` programs
only `assert` and print nothing, and the `golda_05..07` programs are
Futamura-specific. So new tasks were written, each with a Golda, Rust and C
implementation with the same semantics. Inputs go through `black_box` (the
same convention as `golda_01..04`) so that no implementation can fold the whole
computation at compile time. The four tasks were cross-checked by hand: all
three languages print the same line.

Golda's per-function initialized-byte budget (E0901, 1 000 000 bytes) is why
the search text is 50 000 elements and why it is filled by a helper function.

## Implementations

| label | command |
|---|---|
| `golda-O0` | `golda build <src>.gld -O0 -o <bin>` |
| `golda-O2` | `golda build <src>.gld -O2 -o <bin>` |
| `rust-O` | `rustc -O -C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd -o <bin> <src>.rs` |
| `c-O2` | `cc -O2 -o <bin> <src>.c` (reference for correctness and ratios) |
| `blood` | optional, see below |

The rustc linker flags are the repo's sandbox convention (the cargo
`RUSTFLAGS` used by all gates). Override with `O2_RUSTC_FLAGS`.

## Exact commands

Toolchains used for the recorded run:

- golda: built from `main` at `c7bbb95` (1.0.0, see `results/o2_results.json` env)
- rustc 1.101.0 (`pip install --user --break-system-packages rustc-bin`, binary in `~/.local/bin`)
- cc (Debian 12.2.0-14+deb12u1) 12.2.0
- Python 3.11.2, Linux 6.1.158+ x86_64, 2 CPUs, Intel Xeon 2.60 GHz

```bash
# 1. build golda from the repo (separate target dir, same linker flags as the gates)
cd /home/user/golda67
export PATH="$HOME/.local/bin:$PATH"
CARGO_TARGET_DIR=/tmp/target_o2 \
RUSTFLAGS="-C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd" \
cargo build --release --bins

# 2. run the whole harness (builds, gate, timings, results/)
python3 benchmarks/o2_harness/run_o2.py \
  --golda /tmp/target_o2/release/golda --runs 5 --build-runs 3

# optional Blood (NOT_MEASURED unless BLOOD_BIN points at an executable and
# tasks/<task>/blood.* sources exist; none ship with v1)
BLOOD_BIN=/path/to/blood python3 benchmarks/o2_harness/run_o2.py --golda /tmp/target_o2/release/golda
```

Exit status: `0` if every measured pair passes the correctness gate, `1` otherwise.

## Measurement discipline

- **Correctness gate (mandatory):** for each task, stdout and exit code of every
  measured implementation must equal the `c-O2` reference, and must be identical
  across all timed runs. Any mismatch makes the script exit 1.
- **Hashes:** sha256 of every binary; the hash must also be identical across the
  build repetitions (`build_hash_stable`).
- **Times:** wall clock (`perf_counter_ns` around the subprocess), median of
  `--runs` (default 5) runs per binary and median of `--build-runs` (default 3)
  builds per pair. Times include process start-up, identically for every
  implementation. CPU-cycle counters are not used as a metric.
- **Separate directories:** golda is built into its own `CARGO_TARGET_DIR`; the
  harness writes into a fresh temp work dir (`--work` to pin it). Task sources
  are copied out of the repo before compiling, so the repo path cannot leak
  into binaries or logs.
- **Blood:** `BLOOD_BIN` unset or not executable gives an explicit
  `NOT_MEASURED` row with the reason. The harness never invents Blood numbers.

## Limitations

- One machine, 2 CPUs, shared sandbox. The timings are indicative, not a
  publication-grade benchmark. Re-run with more `--runs` before quoting a ratio.
- Only four tasks, all single-threaded and CPU-bound. No I/O, allocation-heavy or
  string-heavy workloads yet.
- Blood is not measured in v1 (no Blood binary in the sandbox, no Blood sources).
- Golda loses several rows (see below); those rows are part of the result.

## Results (recorded run)

Copied from `results/o2_results.md` (run with `--runs 5 --build-runs 3`):

| task | impl | status | build ms (median) | run ms (median) | ratio vs c-O2 | sha256 (16) | gate | stdout / exit |
|---|---|---|---:|---:|---:|---|---|---|
| fib | golda-O0 | MEASURED | 2.6 | 88.9 | 4.19 | 21f2c850cf3061c3 | PASS | `fib(35) = 9227465` exit=0 |
| fib | golda-O2 | MEASURED | 2.5 | 63.9 | 3.01 | 66b6a09d8f5b5721 | PASS | `fib(35) = 9227465` exit=0 |
| fib | rust-O | MEASURED | 161.5 | 28.5 | 1.34 | 368b8309b0861d1b | PASS | `fib(35) = 9227465` exit=0 |
| fib | c-O2 | MEASURED | 70.9 | 21.2 | 1.0 | d2e93325eb1ef2b1 | PASS | `fib(35) = 9227465` exit=0 |
| fib | blood | NOT_MEASURED | - | - | - | - | - | BLOOD_BIN not set |
| sort | golda-O0 | MEASURED | 6.5 | 27.4 | 1.32 | f7436bdd451b8c89 | PASS | `sort n=3000 first=89 last=1048148 checksum=3167472113845` exit=0 |
| sort | golda-O2 | MEASURED | 16.7 | 16.4 | 0.79 | 738b669090a9b4f1 | PASS | `sort n=3000 first=89 last=1048148 checksum=3167472113845` exit=0 |
| sort | rust-O | MEASURED | 185.6 | 5.2 | 0.25 | dc2fc5b5d9d66fef | PASS | `sort n=3000 first=89 last=1048148 checksum=3167472113845` exit=0 |
| sort | c-O2 | MEASURED | 56.1 | 20.8 | 1.0 | ff06d0c5530f58d8 | PASS | `sort n=3000 first=89 last=1048148 checksum=3167472113845` exit=0 |
| sort | blood | NOT_MEASURED | - | - | - | - | - | BLOOD_BIN not set |
| search | golda-O0 | MEASURED | 63.2 | 186.5 | 2.41 | 555cd43523695461 | PASS | `search n=50000 passes=400 matches=800` exit=0 |
| search | golda-O2 | MEASURED | 161.8 | 125.9 | 1.62 | ba9fa3ae2990011d | PASS | `search n=50000 passes=400 matches=800` exit=0 |
| search | rust-O | MEASURED | 178.0 | 80.9 | 1.04 | 9de29feff68e219c | PASS | `search n=50000 passes=400 matches=800` exit=0 |
| search | c-O2 | MEASURED | 57.8 | 77.5 | 1.0 | 2312d0c8ad943728 | PASS | `search n=50000 passes=400 matches=800` exit=0 |
| search | blood | NOT_MEASURED | - | - | - | - | - | BLOOD_BIN not set |
| arx | golda-O0 | MEASURED | 3.4 | 161.6 | 8.46 | ae106daee691a8b3 | PASS | `arx rounds=2000000 digest=1598239936 1314902848` exit=0 |
| arx | golda-O2 | MEASURED | 4.1 | 29.8 | 1.56 | 895fbc9c3839a840 | PASS | `arx rounds=2000000 digest=1598239936 1314902848` exit=0 |
| arx | rust-O | MEASURED | 152.2 | 14.3 | 0.75 | ed095269dfda7c02 | PASS | `arx rounds=2000000 digest=1598239936 1314902848` exit=0 |
| arx | c-O2 | MEASURED | 51.9 | 19.1 | 1.0 | 304dd975d376e383 | PASS | `arx rounds=2000000 digest=1598239936 1314902848` exit=0 |
| arx | blood | NOT_MEASURED | - | - | - | - | - | BLOOD_BIN not set |

Reading the table: on these four tasks golda-O2 is 1.6–3.0× slower than C -O2
on `fib` and `search` and about on par on `sort` (faster than C in this run).
`golda-O0` is 4.2× slower on `fib` and 8.5× slower on `arx`. Rust is the fastest on `sort` and `arx`
here. These are single-machine numbers from a shared 2-CPU sandbox.
