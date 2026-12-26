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
- Legal path: `@int_cast(int, x)`. The frontend lowers a `BitInt` read to an int-typed normalization shape: `x & m` for unsigned narrow (`m = 2^bits-1`), `(x << s) >> s` for signed narrow (`s = 64-bits`), and `x & -1` for unsigned 64. The gate accepts exactly these shapes over a direct `BitInt` local (`is_bitint_normalizer()`). Locals of narrow type always hold in-range values, so the 64-bit result equals the mathematical value of `x`.

Verified: `u8` and `i32` through `@int_cast(int, x)` verify at O0–O3 (`int_cast_programs_verify_at_every_tier_for_narrow_widths`). Narrow and 64-bit `BitInt` operands without `int_cast` are negative tests (`narrow_bitint_operands_are_rejected_for_every_group_member`, `full_width_bitint_operands_are_rejected_without_int_cast`). Constant-folded probe `let a: u8 = 200; @wrap_add(a, 100)` is rejected at compile time (`constant_narrow_operand_is_rejected_before_fold`).

Audited probes, now negative tests (parameter path): `wrapping_add(a,b)`, `saturating_sub(b,a)`, `rotl(a,3)`, `wrapping_mul(a,b)` with `u8` parameters → `E0901`.

### R1 — constant-literal narrow operands: closed

The frontend fold of `StdFn` and of the intrinsic `wrap_*`/`sat_*`/`rotl`/`min`/`max` path no longer folds a call with a `BitInt` operand; it raises `E0901` instead. Probe `let a: u8 = 200; @wrap_add(a, 100)` → rejected at O0 and O2 (no `300` value is produced).

### R2 — `u64` signedness: closed by the rule

`BitInt{bits:64, signed:false}` is no longer an accepted operand, so the group's int64 semantics are never applied to unsigned values. The legal conversion is `@int_cast(int, x)`.

### Residual R3 — `@int_cast(int, u64/i64)` is blocked at -O2 and above (open)

The normalization of a 64-bit `BitInt` is the identity `x & -1` (unsigned) or `(x << 0) >> 0` (signed). The e-graph folds these identities (`src/egraph.rs`, `x & -1 -> x`), so the optimized SIR contains the raw `BitInt` read and the gate rejects it with `E0901`. Result: fail-closed, never wrong code. At -O0 and -O1 the path verifies. Fixing this needs either a dedicated SIR conversion node (`SirExpr::Widen`, touches ast, optimizer, all codegens, interpreter, verifier), or a non-foldable marker in the e-graph (outside this track). Owner decision pending. Until then 64-bit `BitInt` values cannot enter the scalar group at -O2+.

### R4 — non-normalized narrow expressions

The frontend masks a narrow value on store, not on every arithmetic node. A narrow `Var` is always in range, so `int_cast` over a `Var` is exact. `int_cast` over a compound narrow expression (e.g. `(a + b) / 2`) is not normalized per node. Because the gate rejects every `BitInt` read that is not a direct normalization shape, such expressions are rejected too (fail-closed). They are not silently accepted.

## Negative tests (in `src/intrinsic_contracts.rs`, module `scalar_schema_tests`)

- `scalar_group_rejects_bool_operand`, `scalar_group_rejects_str_and_float_operands`: `E0901` for each group member.
- `scalar_group_rejects_wrong_arity`: `E0901` for 0, 1 and 3 operands.
- `scalar_group_positive_int_calls_verify`: valid `Int` operands verify.
- `scalar_group_schema_is_total_pure_and_matches_arity_and_signature`: each member has a schema, is pure, and matches `sir_arity` and `signature()`.
- `scalar_group_fail_closed_for_non_members`: `Abs`, `Clamp`, `Popcnt` have no scalar schema.

The Bool/Str/Float/arity negatives already held through the generic signature check. The new schema makes them an explicit contract for this group. The test suite locks that contract; it does not add new rejection behaviour.

## Not in this slice

Remaining P1 groups are not started. Acceptance of this slice is required before the next group.
