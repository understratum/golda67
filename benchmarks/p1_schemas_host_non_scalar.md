# P1 Host ByteSlice slice: schemas for the Host members outside the scalar slice

Scope: the 68 `StdFn::Host*` members of `StdFn::ALL` that are not in `HOST_SCALAR_FAMILIES`, in `ALL`
order. Listed in `HOST_NON_SCALAR_FAMILIES` (src/intrinsic_contracts.rs). Coverage:
268 of 385 (`benchmarks/p1_schema_coverage.py`), from 200.

Composition: 67 members have a `ByteSlice` operand. `HostIdentity` (Int -> Int) is the 68th; it has no
`ByteSlice` operand and was not in the scalar slice. It is included so that the non-scalar Host set is
complete. Note: it meets the scalar slice's own criterion (Int/Str operands and result), so the scalar
slice (#256, 109 members) was one short. Not corrected in place; recorded here.

## Schema rules (per member; sources in brackets)
- `operands`, `result`: equal `signature()` (lib test `group_schema_agrees_with_arity_and_signature`).
- `arity`: equal `sir_arity()`; the operand count equals the arity for all 68.
- `writes_operand0`: true exactly for the eight members whose operand 0 is a mutable `ByteSlice`:
  `HostGetcpu`, `HostGetcwd`, `HostPollMany`, `HostPselect`, `HostSigpending`, `HostSysinfo`,
  `HostTimes`, `HostUname`. Source: `signature()` (operand 0 kind, mutable marker) together with
  `intrinsic_may_write` in src/sir_effects.rs, which is true for all 68. Operand 0 of every other member
  is `Int` or `Str`, which cannot be written through; false.
- `cross_target`: false for all 68. Source: no AArch64/RISC-V arm; a grep of src/codegen_aarch64.rs,
  src/codegen_riscv64.rs and src/sir_verify.rs finds none of the 68 names.
- `x86_native`: equals `x86_runtime_supported()`, which lists each of the 68 once with `=> true`.
- `pure`: `!writes_operand0 && is_pure()` (source: the blocklist in src/stdlib.rs `is_pure`).

## Verifier effect
- Operand kinds and arity: existing checks (`sir_types.rs` bulk-I/O arm, `accepts` in `sir_verify.rs`,
  arity check). `accepts` treats `ByteSlice` as any `Slice`/`Fat` and does not check mutability.
- Operand 0 of the eight writers: new rule in `sir_verify.rs` (existing `writes_operand0` check). An
  immutable slice is rejected with E0901 `write through an immutable slice`. Operand 0 of the other
  members is `Int` or `Str`, so this rule does not apply to them.
- Operands 1..n, immutable slice at a mutable-buffer position: the existing rule in `sir_types.rs`
  (bulk-I/O arm, `!matches!(func, ...)` exemption list) decides. 29 members are exempt and accept an
  immutable u8 slice (for example `HostRead`, `HostFstat`, `HostSocketRecv`); the other ByteSlice
  output members reject it with E0901 `host bulk I/O requires a checked u8 slice with matching
  mutability`. Pinned in tests/host_non_scalar_schema_tests.rs
  (`immutable_output_buffers_at_other_positions_follow_sir_types`); the exempt list is copied from
  src/sir_types.rs.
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
2. Writers that are not in the exempt list reject an immutable slice at operand 0 and at other
   output positions with the sir_types.rs message. Non-writers with an output buffer at operand 1..n
   (the exempt members) accept an immutable slice; that is the existing contract and is pinned, not
   corrected.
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
