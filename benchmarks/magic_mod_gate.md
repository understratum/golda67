# Magic-division gate: `4503599627370496 % 997` (report on main `ba73704`)

Reported state (commit `c379ca9`, A4 coordination): native `4503599627370496 % 997 = 76`, expected `332`.

**Result: not reproduced on `ba73704`.** No configuration returned a wrong value. No change to
`src/superopt.rs`, `src/codegen_x86_64.rs`, `src/lir_x86_64.rs` or `src/frontend_v10_intrinsics.rs`
was made, because no failing case exists to fix. The expectation in
`tests/p6_oracle_coverage_tests.rs:236` and `tests/compiler_tests.rs:801` is untouched.

## Matrix (release binary `target/release/golda`, one build per cell)

| Route | Tiers | CPU | Cases | Mismatches |
|---|---|---|---|---|
| Grid, divisor fn + literal-folded (generator `/tmp/magic/gen.py`, not committed; 34 divisors × dividends) | O0,O1,O2,O3 | baseline | 4080 each | 0 |
| Same grid | O0..O3 | `-native` (BMI2) | 4080 each | 0 |
| Same grid | O0..O3 | `--cpu x86-64-v3` | 4080 each | 0 |
| Exact A4 form: `4503599627370496 % 997`, `/`, via fn, via `let`, via `while` | O0,O2 | baseline, `-native`, v3 | 7 values each | 0 |
| Loop hoisting: `x % 997`, `x / 997` in `while` (4 iterations) | O0,O2 | baseline | 8 values | 0 |
| Intrinsics: `@magic_div_mul/shift(997)` + `@mul_hi64` + add/shift/sign sequence | O0,O2 | baseline | 4 values | 0 |
| `u64`/`usize` locals (`% 997`, `/ 997`, `2^52`, `2^64-1`) | O0,O2 | baseline | 6 values | 0 |
| Random loop programs mixing divisors, `/` and `%` (generator `/tmp/magic/fuzz.py`, not committed; seeds 0..299) | O0,O1,O2,O3,O3-native,O2-v3 | mixed | 300 programs × 6 | 0 |

Notes on the matrix:
- `u64` function parameters are rejected by the range verifier (`nonnegative dividend annotation is not established`, `src/sir_ranges.rs:181`) unless the dividend interval is proven non-negative. That is the intended guard; it is not a miscompile.
- Division by a compile-time constant on values in `[2^63, 2^64)` is reachable only through `u64` locals with proven intervals; the matrix above covers those.

## Property grid (`tests/magic_division_property_tests.rs`, new)

Simulates the full emitted sequence and compares with an i128/u128 reference:

- signed: `hi = mulhs(x,m); if add { hi += x }; hi >>= s; q = hi + (x>>>63); r = x - q*d` (64-bit wrapping); negative divisors via negated quotient.
- unsigned: `q = mulhu(x,m) >> s; r = x - q*d`.
- divisors: 2,3,5..13, 25, 100, 641, 996..1001, 1009, 65537, 1e9+7, 2^31-1, 2^32-1, 2^32+1, 2^52±3, 2^53±3, all 2^k (k=1..62), i64::MAX, i64::MAX-1.
- dividends: 0, ±1, ±2, ±3, ±332, 996..998 and negatives, ±2^52 (±1), ±2^53 (±1), i64 edges, multiples d·k (k in 1, 2, 3, 997, 2^20, 2^40) with neighbours, 512 xorshift samples per divisor (fixed seed).
- Unsigned adds u64 values in `[2^63, 2^64)`.

Counts (release run): signed grid > 10 000 cases (asserted); unsigned grid **26 592 cases**, 15 divisors without a 64-bit round-up magic (skipped, caller falls back to the signed path, by contract).
Constant check: `4503599627370496 % 997 == 332` on both signed and unsigned sequences.

## Status

- Magic math (`magic_signed_i64`, `magic_unsigned_i64`) and emitted sequences: correct on the grid.
- Open item: the original 76 observation has no reproducer on `ba73704`. Its exact command/binary is needed from the A4 probe to determine whether it came from another revision.
