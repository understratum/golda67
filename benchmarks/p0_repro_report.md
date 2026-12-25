# P0 — build determinism report

- Generated (UTC): 2026-12-25T17:04:34.829460+00:00
- Binary: `/home/user/golda67/target/release/golda`
- Runs per file: 10
- Command: `./target/release/golda build <file> -o <tmp>`

| File | Runs | Distinct SHA-256 | Exit codes | Sizes (bytes) | Deterministic |
|---|---|---|---|---|---|
| benchmarks/golda_05_futamura_simd_shader.gld | 10 | 1 | 0,0,0,0,0,0,0,0,0,0 | 1256..1256 | YES |
| benchmarks/golda_06_futamura_cyclic_vm.gld | 10 | 2 | 0,0,0,0,0,0,0,0,0,0 | 1048..1048 | NO |
| benchmarks/golda_07_futamura_cogen_regex.gld | 10 | 1 | 0,0,0,0,0,0,0,0,0,0 | 1472..1472 | YES |
| examples/01_hello.gld | 10 | 1 | 0,0,0,0,0,0,0,0,0,0 | 1314..1314 | YES |
| examples/05_superopt_showcase.gld | 10 | 1 | 0,0,0,0,0,0,0,0,0,0 | 1701..1701 | YES |
| examples/09_nextgen_optimizer.gld | 10 | 1 | 0,0,0,0,0,0,0,0,0,0 | 3336..3336 | YES |

## First divergence per file

- **benchmarks/golda_06_futamura_cyclic_vm.gld**: run 3 hash `7ba975d8641fdde3486d68ab4de45d8f6305b01f2122bcd3da037b3ce756565f` != run 1 hash `78ebf9ad185d1d0c9ed051fd1ab591b37a5ed1cb08bc77aef0f40048a03bb52a`

Raw per-run data: `benchmarks/p0_repro_report.json`.
