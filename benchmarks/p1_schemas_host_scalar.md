# P1 Host scalar slice: schemas for Host members with Int/Str operands

Scope: the 109 `StdFn::Host*` members of `StdFn::ALL` whose operands are only `Int` or `Str`
and whose result is `Int` or `Str`, in `ALL` order. Listed in `HOST_SCALAR_FAMILIES`
(src/intrinsic_contracts.rs). Coverage: 91 of 385 -> 200 of 385 (`benchmarks/p1_schema_coverage.py`).

## Schema rules (per member, all derived from the existing tables)
- `operands`, `result`: equal `signature()` (lib test `group_schema_agrees_with_arity_and_signature`).
- `arity`: equal `sir_arity()` (`Exact(n)`, n = operand count; zero-operand members are `Exact(0)`).
- `writes_operand0 = false`: no member of this batch takes a mutable buffer.
- `cross_target = false`: no AArch64 or RISC-V arm exists for any member of the batch.
- `x86_native = x86_runtime_supported()`: true for all 109.
- `pure = !writes && is_pure()`.

## Verifier effect
- Arity, operand kinds, and x86 gating do not change (the schema equals the existing tables).
- Cross targets: the member gate (sir_verify.rs, `cross_target`) now rejects each member by name:
  `E0902 ... is not implemented (group member)`. Before this slice the same programs were rejected
  with E0902 by the generic path. The code is unchanged; the title is different. Recorded here,
  pinned in tests/host_scalar_schema_tests.rs (`cross_target_members_are_rejected_by_name`).

## Tests
- tests/host_scalar_schema_tests.rs: well-typed calls verify; wrong arity is E0901; wrong operand
  kind at every position is E0901 `argument N: expected ..`; cross targets are E0902 by name;
  schema flags equal the batch rules above.
- No execution tests in this slice.

## Not in this slice (remaining Host members)
- 68 Host members with a mutable `ByteSlice` operand (I/O buffers, stat/xattr/uname outputs,
  signal sets, and Host Read/Write variants with non-uniform signatures). They need buffer locals
  for positive tests and an explicit `writes_operand0` decision per member.
- Non-Host members outside the families lists (for example Print, Abs, Futex, Sched*, Dma*, Mmio*):
  separate groups.
