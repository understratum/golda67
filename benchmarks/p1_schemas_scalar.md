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

## Finding A — narrow `BitInt` operands are not width-checked (open, needs decision)

The verifier maps `Type::BitInt{..}` to `Scalar::Int` (`scalar_type` in `src/sir_verify.rs`). A `u8` or `i32` operand therefore passes the `Int` operand check. The group then computes on the full 64-bit word.

Observed with the current compiler (`golda run`, `let a: u8 = 200`, `let b: u8 = 100`):

| call | result observed | result under 8-bit semantics |
|---|---|---|
| `std.math.wrapping_add(a, b)` | 300 | 44 |
| `std.math.wrapping_mul(a, b)` | 20000 | 32 |
| `std.math.saturating_add(a, b)` | 300 | 255 |
| `std.math.saturating_sub(b, a)` | -100 | 0 |
| `std.bits.rotl(a, 3)` | 1600 | 70 |
| `std.bits.rotr(a, 3)` | 25 | 25 |
| `std.math.pow(a, 2)` | 40000 | — |
| `std.bits.bit_toggle(a, 7)` | 72 | 72 |

The spec (`docs/SPEC.md` §3.3) defines these operations on `int`. It does not define them for narrow `BitInt`. The schema therefore states the 64-bit contract explicitly and does **not** change the verifier's acceptance of `BitInt` operands. Choosing between these options changes language behaviour, so it needs a decision:
1. Keep 64-bit semantics for every operand and reject narrow `BitInt` at the group's boundary (fail-closed). This breaks any program that calls these functions with `u8`/`i32` operands.
2. Make the group width-aware: `wrapping_*` and `saturating_*` wrap or clamp at the operand width, and `rotl`/`rotr` rotate within that width. This needs the verifier to see operand types, not only the `Scalar` class.

## Negative tests (in `src/intrinsic_contracts.rs`, module `scalar_schema_tests`)

- `scalar_group_rejects_bool_operand`, `scalar_group_rejects_str_and_float_operands`: `E0901` for each group member.
- `scalar_group_rejects_wrong_arity`: `E0901` for 0, 1 and 3 operands.
- `scalar_group_positive_int_calls_verify`: valid `Int` operands verify.
- `scalar_group_schema_is_total_pure_and_matches_arity_and_signature`: each member has a schema, is pure, and matches `sir_arity` and `signature()`.
- `scalar_group_fail_closed_for_non_members`: `Abs`, `Clamp`, `Popcnt` have no scalar schema.

The Bool/Str/Float/arity negatives already held through the generic signature check. The new schema makes them an explicit contract for this group. The test suite locks that contract; it does not add new rejection behaviour.

## Not in this slice

Remaining P1 groups are not started. Acceptance of this slice is required before the next group.
