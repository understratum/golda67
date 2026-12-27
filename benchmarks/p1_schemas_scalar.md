# P1 — exhaustive intrinsic schemas, scalar group (first slice)

Source of truth in code:
- `src/intrinsic_contracts.rs`: `SCALAR_GROUP`, `StdFn::scalar_schema()`, `ScalarSchema`, `WordAbi`.
- `src/sir_verify.rs`: `intrinsic_type()` takes operands and result from `scalar_schema()` for group members (fail-closed: other variants use the exhaustive `signature()`).

Columns:
- **operands / result** — `ArgKind` / `ResultKind` in the explicit schema.
- **effects** — `pure` from `StdFn::is_pure()`; the group has no side effects.
- **width / ABI** — `WordAbi::Int64`: every operand and the result is a 64-bit two's-complement `int` word.
- **missing before** — what the schema did not state before this slice.

Before this slice, operand and result kinds were in the generic `signature()` match. Purity came from `is_pure()`. Width and ABI were stated nowhere.

| # | Variant (`std.*` name) | operands | result | effects | width / ABI | missing before |
|---|---|---|---|---|---|---|
| 1 | `Min` (`std.math.min`) | Int, Int | Int | pure | Int64 | width/ABI statement |
| 2 | `Max` (`std.math.max`) | Int, Int | Int | pure | Int64 | width/ABI statement |
| 3 | `Pow` (`std.math.pow`) | Int, Int | Int | pure | Int64 | width/ABI; overflow behaviour not stated |
| 4 | `Gcd` (`std.math.gcd`) | Int, Int | Int | pure | Int64 | width/ABI statement |
| 5 | `Lcm` (`std.math.lcm`) | Int, Int | Int | pure | Int64 | width/ABI statement |
| 6 | `DivCeil` (`std.math.div_ceil`) | Int, Int | Int | pure | Int64 | width/ABI; zero-divisor behaviour not stated |
| 7 | `WrappingAdd` (`std.math.wrapping_add`) | Int, Int | Int | pure | Int64 | **width**: operates on 64 bits, see finding A |
| 8 | `WrappingMul` (`std.math.wrapping_mul`) | Int, Int | Int | pure | Int64 | **width**: see finding A |
| 9 | `SaturatingAdd` (`std.math.saturating_add`) | Int, Int | Int | pure | Int64 | **width**: see finding A |
| 10 | `SaturatingSub` (`std.math.saturating_sub`) | Int, Int | Int | pure | Int64 | **width**: see finding A |
| 11 | `Rotl` (`std.bits.rotl`) | Int, Int | Int | pure | Int64 | **width**: rotates a 64-bit word, see finding A |
| 12 | `Rotr` (`std.bits.rotr`) | Int, Int | Int | pure | Int64 | **width**: see finding A |
| 13 | `BitGet` (`std.bits.bit_get`) | Int, Int | Int | pure | Int64 | index domain not stated |
| 14 | `BitSet` (`std.bits.bit_set`) | Int, Int | Int | pure | Int64 | index domain not stated |
| 15 | `BitClear` (`std.bits.bit_clear`) | Int, Int | Int | pure | Int64 | index domain not stated |
| 16 | `BitToggle` (`std.bits.bit_toggle`) | Int, Int | Int | pure | Int64 | index domain not stated |

## Decision: variant 1 (fail-closed), applied (rule tightened)

The owner chose variant 1 by default. The whole scalar group is int64-only, `int` (`Type::Int`) only:
- Any `BitInt` operand (every width and sign, including `u64` and `i64`) is rejected in a width-sensitive scalar-group call.
- SIR: `E0901`, title `… BitInt operand is unsupported in the scalar group (int64-only ABI); convert with @int_cast(int, x)`. Enforced in `src/sir_verify.rs` (`reads_bitint()`) for the `StdCall` path of every member with `scalar_schema()`, and for the dedicated nodes `SirExpr::Rotl/Rotr/Min/Max`.
- Frontend: the same `E0901` is raised at the call site (`reject_bitint_scalar_operand` in `src/frontend.rs`), before any comptime fold. Constant operands lower to plain literals, so SIR cannot see their width.
- Legal path: `@int_cast(int, x)`. The frontend lowers a `BitInt` read to an int-typed normalization shape: `x & m` for unsigned narrow (`m = 2^bits-1`), and `(x << s) >> s` for signed narrow and for 64 bits of either sign (`s = 64-bits`, so `s = 0` at 64). The gate accepts exactly these shapes over a direct `BitInt` local (`is_bitint_normalizer()`). Locals of narrow type always hold in-range values, so the 64-bit result equals the mathematical value of `x`.

Verified: `u8` and `i32` through `@int_cast(int, x)` verify at O0–O3 (`int_cast_programs_verify_at_every_tier_for_narrow_widths`). Narrow and 64-bit `BitInt` operands without `int_cast` are negative tests (`narrow_bitint_operands_are_rejected_for_every_group_member`, `full_width_bitint_operands_are_rejected_without_int_cast`). Constant-folded probe `let a: u8 = 200; @wrap_add(a, 100)` is rejected at compile time (`constant_narrow_operand_is_rejected_before_fold`).

Audited probes, now negative tests (parameter path): `wrapping_add(a,b)`, `saturating_sub(b,a)`, `rotl(a,3)`, `wrapping_mul(a,b)` with `u8` parameters → `E0901`.

### R1 — constant-literal narrow operands: closed

The frontend fold of `StdFn` and of the intrinsic `wrap_*`/`sat_*`/`rotl`/`min`/`max` path no longer folds a call with a `BitInt` operand; it raises `E0901` instead. Probe `let a: u8 = 200; @wrap_add(a, 100)` → rejected at O0 and O2 (no `300` value is produced).

### R2 — `u64` signedness: closed by the rule

`BitInt{bits:64, signed:false}` is no longer an accepted operand, so the group's int64 semantics are never applied to unsigned values. The legal conversion is `@int_cast(int, x)`.

### R3 — `@int_cast(int, u64/i64)` at -O1..-O3: closed (variant 1 follow-up)

Coordinator decision: the shift-pair form for 64-bit BitInt is approved. A `x & -1` node is not required.

Cause: the 64-bit normalization was the identity `x & -1` (unsigned) or `(x << 0) >> 0` (signed). Two identity rules erased it: `superopt.rs` (`x & -1 -> x`, ungated, runs at O1..O3) and `egraph.rs` (`x << 0 -> x`, O2/O3). Both only see SIR, not local types.

Fix (no new SIR node, no type plumbing in superopt):
- `frontend.rs` `normalize_bitint_to_int`: 64-bit of either sign now uses the shift pair with shift 0, `Shr(Shl(x, 0), 0)`. Unsigned narrow keeps the mask.
- `egraph.rs`: the `x << 0 -> x` rule is skipped when the operand's e-class reads a `BitInt` local (`EGraph::class_reads_bitint`, slots from `func.locals`). The `x & -1 -> x` rule has the same guard.
- `superopt.rs` is unchanged. Its `x & -1` rule no longer applies to this shape, because the frontend does not emit `AND -1`.
- `sir_verify::is_bitint_normalizer` already accepts `(x << s) >> s` for `0 <= s < 64`.

Verified (`tests/int_cast_bitint_tests.rs`, runtime at O0, O1, O2, O3): `u64` = `@bit_cast(u64, -1)` gives `-1`; `g` gives `0`; `u64` 41 gives `42`; `i64` -7 gives `-21`. `u64::MAX` (above `i64::MAX`) keeps its 64-bit pattern as `int -1`.

### R4 — non-normalized narrow expressions

The frontend masks a narrow value on store, not on every arithmetic node. A narrow `Var` is always in range, so `int_cast` over a `Var` is exact. `int_cast` over a compound narrow expression (e.g. `(a + b) / 2`) is not normalized per node. Because the gate rejects every `BitInt` read that is not a direct normalization shape, such expressions are rejected too (fail-closed). They are not silently accepted.

## Lea (linux-aarch64 and linux-riscv64, scales 1/2/4/8)

The e-graph introduces `SirExpr::Lea` for small multiplies and shifts. The subset verifier
(`sir_verify.rs`, `verify_target`) accepts `Lea` for `linux-aarch64` and `linux-riscv64` only
when the scale is 1, 2, 4 or 8. Both emitters lower it as shift + ADD (AArch64 `codegen_aarch64.rs`,
RISC-V `codegen_riscv64.rs` `SirExpr::Lea`). Scale 3 and other scales stay E0902.
Before phase 4, RISC-V had no emitter and was E0902 (history: `benchmarks/p1_cross_o3_e0902.md`).

Phase 4 evidence (`tests/riscv64_lea_subset_tests.rs`, Unicorn matrix in
`benchmarks/p1_riscv64_lea_execution.md`): positive optimizer forms at O2/O3, scales 1/2/4/8 with
and without base, displacement accepted, scale 3 E0902. Execution: the Lea-bearing callee is
run on live inputs in a RISC-V Unicorn emulator; `main` is constant-folded, so the callee is
called directly (see the caveat in that report).

## Coverage (scalar group)

`python3 benchmarks/p1_schema_coverage.py`: scalar group members 16, ALL instances 16. Explicit
schema for all 16. The full combined count (scalar + string/slice/array) is in
`benchmarks/p1_schemas_strings_slices.md`.

## Negative tests (in `src/intrinsic_contracts.rs`, module `scalar_schema_tests`)

- `scalar_group_rejects_bool_operand`, `scalar_group_rejects_str_and_float_operands`: `E0901` for each group member.
- `scalar_group_rejects_wrong_arity`: `E0901` for 0, 1 and 3 operands.
- `scalar_group_positive_int_calls_verify`: valid `Int` operands verify.
- `scalar_group_schema_is_total_pure_and_matches_arity_and_signature`: each member has a schema, is pure, and matches `sir_arity` and `signature()`.
- `scalar_group_fail_closed_for_non_members`: `Abs`, `Clamp`, `Popcnt` have no scalar schema.

The Bool/Str/Float/arity negatives already held through the generic signature check. The new schema makes them an explicit contract for this group. The test suite locks that contract; it does not add new rejection behaviour.

## Not in this slice

Remaining P1 groups are not started. Acceptance of this slice is required before the next group.
