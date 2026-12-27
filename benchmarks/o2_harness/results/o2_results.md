# O2 benchmark results (v1)

- golda: `golda 1.0.0 (strict LL(1) [346 prods, 0 conflicts], Zero-Vtable Static Traits & `impl`, Zero-Copy `str`/`&[T]` ADTs, Zero-Annotation Futamura Engine + Direct LIR CFG, Bounded Generics, `defer`/`errdefer`, Built-in `golda test`, 67 `std` namespaces, 158 `std` types, 180 `@comptime` intrinsics, #![forbid(unsafe_code)], targets: linux-x86_64, windows-x86_64, linux-aarch64, linux-riscv64)`; rustc: `rustc 1.101.0 (4fe83d837 2026-12-22)`; cc: `cc (Debian 12.2.0-14+deb12u1) 12.2.0`; python 3.11.2
- machine: x86_64, kernel 6.1.158+, 2 CPUs, CPU: Intel(R) Xeon(R) Processor @ 2.60GHz
- timing: median of 5 runs (run) and 3 builds (build), wall clock in ms
- reference for correctness and ratio: `c-O2`; rustc flags: `-C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd`
- correctness gate: **PASS**
- Blood: NOT_MEASURED (BLOOD_BIN not set)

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

