# P1 slice 3: string / slice / array group schemas

Scope: the string, slice and array members of `StdFn`, with no width effect on the
scalar ABI (widths are checked by the shape rule below). Schemas live in
`src/intrinsic_contracts.rs` (`StdFn::group_schema`, `slice_element_shape_ok`) and are
enforced in `src/sir_verify.rs` (`intrinsic_type`, `verify_x86_intrinsics`, `verify_target`).

## Contract per member

Each schema fixes: arity, operand kinds, result kind, `pure` (false when the first operand
is written), `cross_target` (lowered by AArch64/RISC-V), and `x86_native`.

| family | operands | result | pure | x86-64 | AArch64 / RISC-V | execution (x86-64, O0/O2/O3) |
|---|---|---|---|---|---|---|
| StrEq | Str, Str | Bool | yes | native | E0902 | ok |
| StrEqIgnoreCase | Str, Str | Bool | yes | native | E0902 | ok |
| StrStartsWith | Str, Str | Bool | yes | native | E0902 | ok |
| StrEndsWith | Str, Str | Bool | yes | native | E0902 | ok |
| StrContains | Str, Str | Bool | yes | native | E0902 | ok |
| StrFind | Str, Str | Int | yes | native | E0902 | ok |
| StrByteAt | Str, Int | Int | yes | native | E0902 | ok |
| StrCountByte | Str, Int | Int | yes | native | E0902 | ok |
| StrSlice | Str, Int, Int | Str | yes | native | E0902 | ok |
| StrTrim | Str | Str | yes | native | E0902 | ok |
| StrHash64 | Str | Int | yes | native | E0902 | ok |
| StrParseInt | Str, [Int] (arity 1–2) | Int | yes | native | E0902 | ok |
| StrParseFloat | Str | Float | yes | native | E0902 | ok |
| SliceFromBuf | Owned, Int | Slice | yes | native | E0902 | ok (buffer freed) |
| SliceFromArray | Array, Int | Slice | yes | native | **lowered** (AArch64; RISC-V with local storage) | ok |
| SliceGet | Slice, Int | Int (Float if f32) | yes | native | **lowered** only for 8-byte lanes | ok |
| SliceSet | Slice, Int, Word | Void | **no** (writes operand 0) | native | E0902 | ok |
| SliceLen | Slice | Int | yes | native | E0902 | ok |
| SliceSum | Slice | Int | yes | native | E0902 | ok (`s.sum()`) |
| SliceSubslice | Slice, Int, Int | Slice | yes | native | E0902 | ok |
| ArrayContains | Array, Any | Bool | yes | **E0902** (no native lowering) | E0902 | explicit E0902 |
| ArrayCount | Array, Any | Int | yes | **E0902** | E0902 | explicit E0902 |
| ArraySum | ArrayOrSlice | Int | yes | native | E0902 | ok |
| ArrayMin | ArrayOrSlice | Int | yes | native | E0902 | ok |
| ArrayMax | ArrayOrSlice | Int | yes | native | E0902 | ok |
| ArraySort | Array | Void | **no** (writes operand 0) | **E0902** | E0902 | explicit E0902 |
| ArrayReverse | Array | Void | **no** (writes operand 0) | **E0902** | E0902 | explicit E0902 |
| BinarySearch | Array, Any | Int | yes | **E0902** | E0902 | explicit E0902 |
| DotProduct | Array, Array | Int | yes | native | E0902 | ok |

"native" means the x86-64 backend emits the member. "E0902" means an explicit
diagnostic with the variant name, not a silent skip.

## Enforced rules (each has a test)

- Arity: `sir_arity` equals the schema arity. A wrong count is `E0901` (`wrong_arity_is_rejected_for_every_family`).
- Operand kinds: every position, except `Any`/`Word`, rejects `Bool` with `E0901` (`wrong_operand_type_is_rejected_for_every_family_and_position`).
- Slice lane shape: lanes are 1, 2, 4 or 8 bytes; the logical width `bits` is `1..=8*elem_size` (a `u23` view in 4-byte lanes is valid, values are stored masked); `f32` only at 4 bytes (f32 `SliceGet` ignores `bits`, as `sir_verify` does; fixed in phase 4 after `storage_contract_tests` caught the over-strict check). Other shapes are `E0901` (`slice_lane_widths_outside_int64_shapes_are_rejected`); valid shapes verify (`slice_lane_widths_inside_int64_shapes_verify`, including `SliceSum` on `u23`, the case from `test_v04_fat_pointer_slices_array_and_ownedbuf_interop`).
- Mutation: `SliceSet` through an immutable slice is `E0901` (`writing_through_immutable_slice_is_rejected`).
- Cross target: members without a lowering are `E0902` naming the variant (`cross_target_members_outside_lowering_are_explicit_e0902`). Members with a lowering pass the member gate (`cross_target_lowered_members_pass_the_member_gate`).
- x86-64: the five members without a native lowering are `E0902` naming the variant, at SIR level and at source level (`x86_native_gaps_are_explicit_e0902_not_silent`, `x86_native_gaps_are_explicit_e0902_at_source_level`).
- Consistency: `group_schema` agrees with `sir_arity`, `signature()`, `is_pure()` and the cross/x86 flags (`src/intrinsic_contracts.rs`, module `str_slice_array_schema_tests`).

## Known gaps (not closed in this slice)

- Cross-target slices from source are not reachable yet. The function-level page-ABI gate
  rejects any function with a `Slice` or `Array` local on AArch64/RISC-V before member checks run
  (`unsupported page-mapping ABI type`). The member lowering for `SliceGet(8)` and `SliceFromArray` is in the
  backends, and the member gate passes it. Lifting the page-ABI gate is a separate change.
- `ArrayContains`, `ArrayCount`, `BinarySearch`: the search operand is `Any`; no element-type check is made against the array element type.
- `DotProduct`: the two array lengths are not checked for equality in the verifier.
- `ArraySort` and `ArrayReverse` do not check the element type; the operand is any `Array`.
- `StrParseInt` arity 1 or 2: the optional operand is type-checked only when present.
- Source-level execution covers one representative per family. Other element widths are covered by the SIR shape tests, not by runtime execution.
- The five `x86_native = false` members are E0902 on every target. Implementing them natively is a new backend task, not a verifier task.

## Coverage

Counted by `python3 benchmarks/p1_schema_coverage.py` (reads `StdFn::ALL` and the family list):

- Group families: 29. Each has an explicit schema and at least one `ALL` instance: **29 / 29**.
- `ALL` instances in the group: 29 (one per family in `ALL`). Parameterized members (`SliceGet`, `SliceSet`, `SliceSum`, `SliceSubslice`) are covered by the lane shape rule across all widths, not by one `ALL` entry per width.
- Scalar group (previous slice): 16 / 16.
- Total schema-covered `ALL` instances: 45 of 385.

Behavior by target (x86-64 execution table, O0/O2/O3): 24 families execute and return the
expected value (23 via `/tmp/p3/run_probes.py`, `StrSlice` via the integration test); 5 families are explicit E0902
(`ArrayContains`, `ArrayCount`, `ArraySort`, `ArrayReverse`, `BinarySearch`). `SliceFromBuf` has no execution probe yet. Cross-target: the two lowered members pass the
member gate; all other members are explicit E0902.

## Tests

- `tests/str_slice_array_schema_tests.rs`: 11 tests (arity, operand kinds, lane shape, mutation, x86 gaps, cross target, cross positive gate, x86-64 execution, source-level gaps).
- `src/intrinsic_contracts.rs`, module `str_slice_array_schema_tests`: 7 unit tests.
