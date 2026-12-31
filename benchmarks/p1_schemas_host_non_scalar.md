# P1 Host ByteSlice slice: schemas for the Host members outside the scalar slice

Scope: the 67 `StdFn::Host*` members of `StdFn::ALL` that are not in `HOST_SCALAR_FAMILIES`, in `ALL`
order. Listed in `HOST_NON_SCALAR_FAMILIES` (src/intrinsic_contracts.rs). Coverage:
268 of 385 (`benchmarks/p1_schema_coverage.py`), from 200.

Composition: all 67 members have a `ByteSlice` operand.

Scalar slice: `HOST_SCALAR_FAMILIES` now has 110 members. The #256 list had 109; `HostIdentity`
(Int -> Int, `Exact(1)`) was in the non-scalar list by mistake, because it has no `ByteSlice` operand
and meets the scalar criterion. It was moved in this PR (scalar match arm, `host_scalar_schema_tests`
`MEMBERS` now 110, and a count test). Check: 110 + 67 = 177 = all Host members of `ALL`, with no
duplicates (`benchmarks/p1_schema_coverage.py`, `host_non_scalar_schema_tests` asserts 67).

## Schema rules (per member; sources in brackets)
- `operands`, `result`: equal `signature()` (lib test `group_schema_agrees_with_arity_and_signature`).
- `arity`: equal `sir_arity()`; the operand count equals the arity for all 67.
- `writes_operand0`: true exactly for the eight members whose operand 0 is a mutable `ByteSlice`:
  `HostGetcpu`, `HostGetcwd`, `HostPollMany`, `HostPselect`, `HostSigpending`, `HostSysinfo`,
  `HostTimes`, `HostUname`. Source: `signature()` (operand 0 kind, mutable marker) together with
  `intrinsic_may_write` in src/sir_effects.rs, which is true for all 67. Operand 0 of every other member
  is `Int` or `Str`, which cannot be written through; false.
- `cross_target`: false for all 67. Source: no AArch64/RISC-V arm; a grep of src/codegen_aarch64.rs,
  src/codegen_riscv64.rs and src/sir_verify.rs finds none of the 67 names.
- `x86_native`: equals `x86_runtime_supported()`, which lists each of the 67 once with `=> true`.
- `pure`: `!writes_operand0 && is_pure()` (source: the blocklist in src/stdlib.rs `is_pure`).

## Verifier effect
- Operand kinds and arity: existing checks (`sir_types.rs` bulk-I/O arm, `accepts` in `sir_verify.rs`,
  arity check). `accepts` treats `ByteSlice` as any `Slice`/`Fat` and does not check mutability.
- Operand 0 of the eight writers: new rule in `sir_verify.rs` (existing `writes_operand0` check). An
  immutable slice is rejected with E0901 `write through an immutable slice`. Operand 0 of the other
  members is `Int` or `Str`, so this rule does not apply to them.
- Operands 1..n, immutable slice at a mutable-buffer position: the bulk-I/O arm guard in
  src/sir_types.rs is `!matches!(func, LIST) || mutable`. For the 28 LIST members an immutable u8
  slice at operand 2 (c[1]; the guard reads only that index) is rejected with E0901 `host bulk I/O requires a checked u8 slice with matching mutability`
  (for example `HostRead`, `HostFstat`, `HostSocketRecv`, `HostEpollWait`). Other positions
  (operand 3 and up) are not read by this guard and are not asserted by the test.
  Pinned in tests/host_non_scalar_schema_tests.rs (`immutable_output_buffers_at_other_positions_follow_sir_types`).
- Cross targets: the member gate rejects each member by name, E0902 `... is not implemented (group
  member)`, with literal operands and no locals (`bare()`, as in tests/buf_mapped_schema_tests.rs).
  Before this slice the same programs were rejected with E0902 `unsupported SIR expression`. The code
  is unchanged; the title is different.

## Recorded findings (not corrected, not claimed as correct)
1. `pure` is true for four members because `is_pure()` marks them pure: `HostSocketLocal` and
   `HostSocketPeer` write an output buffer at operand 1 (getsockname/getpeername); `HostRunAt` and
   `HostUtimensat` act on OS state. `writes_operand0` does not cover operands 1..n, so the flag is
   true by formula. The verifier does not read `pure`; only the schema test does. Pinned as recorded
   in tests/host_non_scalar_schema_tests.rs (`recorded_pure_flags_are_the_is_pure_table`).
2. Operand 3 and up of the LIST members (for example `HostFstatat`, `HostSocketRecvFrom`) are not
   read by the sir_types.rs guard; an immutable slice there is not claimed as correct and is not
   asserted by the test.
3. `intrinsic_contracts.rs` test `purity_is_false_exactly_for_mutating_members` lists the members that
   may write their first operand. The eight writers are added to that list (it is the design decision
   the test pins, not a new behaviour).

## Tests
- tests/host_non_scalar_schema_tests.rs: flags follow the rules (incl. the eight writers and the four
  recorded pure flags); well-typed calls verify for every member with mutable buffer locals `v1`..`v3`
  and an immutable parameter `ro`; wrong arity is E0901 `arity`; wrong operand kind is E0901
  `argument N: expected ..` at every position; an immutable operand 0 of a writer is E0901
  `write through an immutable slice`; cross targets reject each member by name (E0902).
- No execution tests in this slice (verify only).

## Not in this slice
- 117 non-Host members (for example Print, Abs, Futex, Sched*, Dma*, Mmio*): separate groups.
