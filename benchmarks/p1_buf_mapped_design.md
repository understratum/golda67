# P1 Phase B: Buf / Mapped group, design note (no code)

Status: DESIGN ONLY. No schema rows, tests, or verifier/lifetime changes are proposed for merge.
Code for this group is blocked until the coordinator decides D1-D4 (section 7).

Baseline: `main` at `3bb3470` (after PR #215 Fat and PR #221 Float). Coverage on that baseline:
`schema-covered ALL instances (all schema families): 69 of 385` (recount before the Float slice
was also 54 on `7901d90`). Line numbers below refer to `src/` at `3bb3470`; re-read them before
implementation, the code is the source of truth.

Method: every fact below was read from the source (the match arms, the helper bodies, and the
test files named in each row). Nothing was taken from a grep count alone; grep counts are used only
as a cross-check for codegen arms, and each codegen arm was opened.

## 1. Scope (22 members, uncovered)

- Buf (9): `AllocBuf`, `EmptyBuf`, `TryResizeBuf`, `FreeBuf`, `BufLen`, `BufRead`, `BufWrite`, `BufCopy`, `BufFill`.
- Mapped (13): `MapPages`, `ProtectPages`, `UnmapPages`, `DropEmptyMappedPages`, `MappedLen`, `MappedRead`,
  `MappedWrite`, `AdvisePages`, `Msync`, `Mincore`, `Mlock`, `Munlock`, `Mlock2`.

(Earlier notes said "11 Buf". The parsed ALL list gives 9 Buf + 13 Mapped = 22.)

## 2. Signatures, arity, and operand types (evidence)

Source of truth: `signature()` (intrinsic_contracts.rs L610-770), `sir_arity()` (L12-52),
`source_arity()` (L62-70). `sir_arity` is checked for every target at `sir_verify.rs` L294.

| Member | sir_arity (line) | signature() operands -> result (line) | source override |
|---|---|---|---|
| AllocBuf | Exact(1) (L38) | (Int) -> Owned (L712) | - |
| EmptyBuf | Exact(0) (L28) | () -> Owned (L613) | - |
| TryResizeBuf | Exact(3) (L30) | (Owned, Int, Slice) -> Owned (L614) | - |
| FreeBuf | Exact(1) (L38) | (Owned) -> Void (L735) | - |
| BufLen | Exact(1) (L38) | (Owned) -> Int (L734) | - |
| BufRead | Exact(3) (L32) | (Owned, Int, Int) -> Int (L733) | - |
| BufWrite | Exact(3) (L32) | (Owned, Int, Int) -> Void (L732) | - |
| BufCopy | Exact(5) (L36) | (Owned, Int, Owned, Int, Int) -> Void (L763) | OneOf(2,5) (L66) |
| BufFill | Exact(4) (L31) | (Owned, Int, Int, Int) -> Void (L764) | OneOf(2,4) (L65) |
| MapPages | Exact(2) (L29) | (Int, Slice) -> Mapped (L713) | - |
| ProtectPages | Exact(3) (L32) | (Mapped, PageAccess, Slice) -> Mapped (L714) | - |
| UnmapPages | Exact(2) (L29) | (Mapped, Slice) -> Mapped (L715) | - |
| DropEmptyMappedPages | Exact(1) (L15) | (Mapped) -> Void (L716) | - |
| MappedLen | Exact(1) (L38) | (Mapped) -> Int (L717) | - |
| MappedRead | Exact(2) (L33) | (Mapped, Int) -> Int (L718) | - |
| MappedWrite | Exact(3) (L32) | (Mapped, Int, Int) -> Int (L719) | - |
| AdvisePages | Exact(2) (L33) | (Mapped, PageAdvice) -> Int (L720) | - |
| Msync | Exact(4) (L24) | (Mapped, Int, Int, Int) -> Int (L721) | - |
| Mincore | Exact(4) (L24) | (Mapped, Int, Int, ByteSlice{mutable:true}) -> Int (L722) | - |
| Mlock | Exact(3) (L25) | (Mapped, Int, Int) -> Int (L723) | - |
| Munlock | Exact(3) (L25) | (Mapped, Int, Int) -> Int (L723) | - |
| Mlock2 | Exact(4) (L27) | (Mapped, Int, Int, Bool) -> Int (L724) | - |

Operand kinds (`ArgKind::accepts_type`, intrinsic_contracts.rs ~L818):
`Owned` accepts only `Type::OwnedBuf`; `Mapped` accepts only `Type::MappedPages`;
`Slice` accepts slices; `ByteSlice{mutable}` accepts `u8` slices (mutable only when `mutable`);
`PageAccess`/`PageAdvice` accept the enum, and `sir_verify.rs` (L820-822, in the argument loop)
also accepts an `Int` literal 0..=2 at that position (`sealed_page_access`, L820-822); any other literal is
rejected with `expected PageAccess, got Int`.

Result kinds: `Owned` and `Mapped` are owner / page handles. No new `ArgKind` or `ResultKind` is
needed: all kinds used by the group already exist (`Owned`, `Mapped`, `Slice`, `ByteSlice{mutable}`,
`Int`, `Bool`, `PageAccess`, `PageAdvice`; results `Owned`, `Mapped`, `Int`, `Void`).

Operand checks already active today: `sir_verify.rs` L796 falls back to `func.signature()` when a
member has no schema row. So arity (L294) and per-position operand kinds (diagnostic text
`"{func:?} argument {i+1}: expected {expected:?}, got {actual:?}"`, carried in the diagnostic
title) are enforced for all 22 members now. A schema row for this group would not add new
operand-kind enforcement; it adds the cross/x86 flags and pins the behaviour in tests.

## 3. Current verifier verdicts per target (evidence)

### 3.1 x86-64 (`verify_target` L518-520 -> `verify_x86_intrinsics` L641)

- `x86_runtime_supported()` (intrinsic_contracts.rs, the arm at L77 ends `=> true`) lists all 22
  members. Verdict on Linux x86-64: accepted by the capability check.
- `requires_linux_host()` (stdlib.rs L475) contains exactly the 13 Mapped members (checked by
  reading the arm: `MapPages ProtectPages UnmapPages DropEmptyMappedPages MappedLen MappedRead
  MappedWrite AdvisePages Msync Mincore Mlock Munlock Mlock2`). No Buf member is in it.
- `verify_x86_intrinsics` L671: `if !func.x86_runtime_supported() || (func.linux_only_host() && target!=TargetOs::LinuxX86_64) || (*func==StdFn::TryResizeBuf && target==TargetOs::BareMetalX86_64)`
  -> `E0902`, text `"{target:?}: runtime intrinsic {func:?} is not implemented"`, fix
  `"use constant arguments for comptime evaluation, or implement this operation with supported source functions"`.

| Target | Buf (9) | Mapped (13) |
|---|---|---|
| LinuxX86_64 | accepted by the capability check | accepted by the capability check |
| WindowsX86_64 | accepted | **E0902** `runtime intrinsic X is not implemented` (linux_only_host) |
| BareMetalX86_64 | `TryResizeBuf`: **E0902** same text (L674); other 8 accepted | **E0902** same text (linux_only_host) |

### 3.2 AArch64 / RISC-V (`page_sir_supported`, sir_verify.rs L556-586)

- Admitted with an argument-count check: `MapPages` (2), `ProtectPages` (3), `UnmapPages` (2),
  `DropEmptyMappedPages` (1), `MappedLen` (1), `MappedRead` (2), `MappedWrite` (3).
- Not admitted (15): `AllocBuf`, `EmptyBuf`, `TryResizeBuf`, `FreeBuf`, `BufLen`, `BufRead`,
  `BufWrite`, `BufCopy`, `BufFill`, `AdvisePages`, `Msync`, `Mincore`, `Mlock`, `Munlock`, `Mlock2`.
- Rejection: `if !supported { return Err(unsupported(f,target,"SIR expression")) }` (L594), the
  text `"{t:?}: unsupported SIR expression in `{fn}`"`, code `E0902`.
- The `cross_target` gate (L589) fires only when the member already has a schema row with
  `cross_target=false`; for this group today the rejection comes from `page_sir_supported`.

Codegen behind the 7 admitted members (read, not grepped):
- AArch64: `codegen_aarch64.rs` L927-929 routes `MapPages|ProtectPages|UnmapPages|MappedLen|MappedRead|MappedWrite`
  to `emit_page_runtime_call` (fn at L166; match at L175 maps them to `__rt_page_map`,
  `__rt_page_protect`, `__rt_page_unmap`, `__rt_page_len`, `__rt_page_read`, `__rt_page_write`).
  `DropEmptyMappedPages` is inline at L930-934 (`CBZ` skip, `BRK #0` on a nonempty inactive owner).
- RISC-V: `codegen_riscv64.rs` L775-777 routes the same six to `emit_page_runtime_call` (fn at L237);
  `DropEmptyMappedPages` is inline at L778-782 (`beq` skip, `ebreak` on mismatch).
- No AArch64 or RISC-V arm exists for the 15 non-admitted members (grep count 0 on both files).

So `cross_target=true` for the 7 admitted members is backed by real arms; `cross_target=false` for
the other 15 matches the verifier.

### 3.3 Existing runtime tests

`tests/page_mapping_runtime_tests.rs` `page_mapping_intrinsics_are_checked_and_linux_only` (L22)
asserts `requires_linux_host`, `!is_pure`, and `x86_runtime_supported` for 8 page members, plus the
AArch64/RISC-V ELF emission test at L56. These are existing coverage, outside the schema inventory.

## 4. What the lifetime pass (`sir_lifetime.rs`) models today (evidence)

Consumption is generic, not per-name. `sir_init.rs` L209 computes
`consumes = func.consumes_argument(i) && linear_result(arg)` and emits `Task::Move` for consumed
operands. `consumes_argument` (intrinsic_contracts.rs L54-58) marks operand 0 as consumed for
`TryResizeBuf`, `ProtectPages`, `UnmapPages`, `DropEmptyMappedPages`, `FreeBuf` (plus other
non-group members). `linear_result` is true for `Type::MappedPages` and `Type::OwnedBuf` (`ast.rs` L386).

| Member | Lifetime treatment (sir_lifetime.rs) |
|---|---|
| FreeBuf | explicit arm L412-415: `generations` cleared, `heap_live = after_free(...)`. Operand 0 consumed by the generic path. |
| TryResizeBuf | explicit arm L749-760 (status must not alias the consumed owner: `resize status aliases consumed owner`, L757). Operand 0 consumed. |
| EmptyBuf, AllocBuf | creation arm L774; constant count in `0..=4096` gets a static field layout (L1379). |
| BufLen | borrow-like no-op in L432 and length read at L845. |
| BufRead | read: L390 classification and payload join at L935-947. |
| BufWrite | write: L391 classification and `write_word` at L1116-1135. |
| BufFill, BufCopy | `target` written via `write_bytes` (L416-431); `BufCopy` also `require_bytes` on the source (L421-427). Write classification at L1116-1129. |
| MapPages, ProtectPages, UnmapPages, DropEmptyMappedPages | No explicit name arm. Operand 0 of `ProtectPages`, `UnmapPages`, `DropEmptyMappedPages` is consumed through the generic path. A later use of the consumed owner gives `owner already consumed or aggregate is partially moved` (L488). |
| MappedLen, MappedRead, MappedWrite, AdvisePages, Msync, Mincore, Mlock, Munlock, Mlock2 | No explicit name arm. Operands are borrowed through the default arm (L433 `_ =>`, `require_bytes` on descriptor args when checking). |

Important gaps found by reading (not by a name grep alone):
- `MappedRead` is not in the read classification (L390) and `MappedWrite` is not in the write
  classification (L391) or the write arm (L1116). A write through a `Mapped` handle is therefore not
  a modelled write effect in the lifetime pass.
- `BufCopy(b, 0, b, 0, n)` with one owner: both operands are borrows (only operand 0 is consumed,
  and it is not consumed here), and the only sibling check (L686-689) rejects a move/read
  conflict between operands, which does not occur here. By reading, no rule rejects the aliasing
  case. This is UNVERIFIED until a test runs it; if it is accepted it is a finding for the
  coordinator, not something this group may hide.

Lifetime diagnostics: `sir_lifetime.rs` L29 `error()` builds `E0901` with title
`resource lifetime in `{fn}`: {msg}`. Operand-kind diagnostics from `sir_verify.rs` carry
`invalid SIR in `{fn}`: ... argument N: expected ...` (`error()` at L9). The Fat test helper
(`tests/fat_ptr_schema_tests.rs` L69-75) already relies on these two texts being distinct.

## 5. `writes_operand0` (evidence)

`sir_verify.rs` L803-811 applies the rule only when `func.group_schema()` returns a row with
`writes_operand0 == true`, and then only rejects `args[0]` being a `Slice { mutable: false }` local
(`write through an immutable slice`). No Buf or Mapped row exists today, so the rule never runs for
this group. Even with a row, it cannot apply: the operand 0 of every Buf/Mapped member is `OwnedBuf`
or `MappedPages`, never a slice.

Consequence: nothing in the verifier protects a write through an owner. Write safety for
`BufWrite`, `BufFill`, `BufCopy` relies on the lifetime model in section 4, and for `MappedWrite`
on a model that does not classify it as a write (section 4, gap 1).

## 6. Proposed schema fields (draft, not code, for D1-D4)

Arity and operand kinds are copied from section 2 and must be re-read at implementation time.

| Member | operands | result | writes_operand0 | cross_target | x86_native |
|---|---|---|---|---|---|
| AllocBuf | Int | Owned | false | false | true |
| EmptyBuf | - | Owned | false | false | true |
| TryResizeBuf | Owned, Int, Slice | Owned | false | false | true |
| FreeBuf | Owned | Void | false | false | true |
| BufLen | Owned | Int | false | false | true |
| BufRead | Owned, Int, Int | Int | false | false | true |
| BufWrite | Owned, Int, Int | Void | false | false | true |
| BufCopy | Owned, Int, Owned, Int, Int | Void | false | false | true |
| BufFill | Owned, Int, Int, Int | Void | false | false | true |
| MapPages | Int, Slice | Mapped | false | true | true |
| ProtectPages | Mapped, PageAccess, Slice | Mapped | false | true | true |
| UnmapPages | Mapped, Slice | Mapped | false | true | true |
| DropEmptyMappedPages | Mapped | Void | false | true | true |
| MappedLen | Mapped | Int | false | true | true |
| MappedRead | Mapped, Int | Int | false | true | true |
| MappedWrite | Mapped, Int, Int | Int | false | true | true |
| AdvisePages | Mapped, PageAdvice | Int | false | false | true |
| Msync | Mapped, Int, Int, Int | Int | false | false | true |
| Mincore | Mapped, Int, Int, ByteSlice{mut} | Int | false | false | true |
| Mlock, Munlock | Mapped, Int, Int | Int | false | false | true |
| Mlock2 | Mapped, Int, Int, Bool | Int | false | false | true |

Notes on the draft:
- `x86_native=true` for all 22 follows from `x86_runtime_supported` (section 3.1). On Windows and
  BareMetal the Mapped members stay rejected by `linux_only_host`, which the schema does not change.
- `cross_target=true` for the 7 admitted members follows from the arms in section 3.2.
- `writes_operand0=false` everywhere is D1's proposal, not a verifier change.

## 7. Decision points for the coordinator (approval needed before code)

**D1. `writes_operand0` for Owned/Mapped.**
- Option A (recommended): set `writes_operand0=false` for all 22 members, keep `sir_verify.rs`
  frozen, and rely on the lifetime model for write safety. The flag cannot protect an owner
  (section 5), so the verifier change would be cosmetic.
- Option B: add a verifier rule for owner mutation. This is new verifier logic in a frozen file,
  so it is a STOP with its own design document, not part of this group.

**D2. Lifetime model of Mapped borrows and writes.**
- Consumption is already modelled (section 4). Recommend pinning it with tests: use after
  `UnmapPages`, double `UnmapPages`, use of the old handle after `ProtectPages`, and `FreeBuf`
  followed by `BufLen`.
- `MappedRead`/`MappedWrite` are not classified as read or write in `sir_lifetime.rs`
  (section 4, gap 1). Option A (recommended): accept the generic borrow model for this package,
  record the gap in the PR, and open a separate STOP design for explicit Mapped read/write
  classification. Option B: add explicit classification now. That is new lifetime logic and needs
  the same STOP design first.
- `BufCopy` with the same owner twice (section 4, gap 2): needs a test. If the lifetime pass accepts
  it, this is a finding for the coordinator to decide (it may be benign depending on the runtime
  copy semantics; the schema cannot decide it).

**D3. Pinning of lifetime negatives.**
- Proposal: lifetime negatives (use after consume, double consume, borrow after free) go into a
  separate file, pin `resource lifetime` in the title (`sir_lifetime.rs` L29), and do not share the
  argument/expected corpus. Operand-kind negatives keep pinning `argument` and `expected` and must not
  contain `resource lifetime`, as the Fat helper does.
- Approve this split, or require a different pin.

**D4. Exec tests for the kernel-facing members.**
- `Msync`, `Mincore`, `Mlock`, `Munlock`, `Mlock2`, `AdvisePages` depend on kernel state
  (`RLIMIT_MEMLOCK`, page residency) and are Linux-only (`linux_only_host`).
- Option A (recommended): verification-only for these 6 members in this package, with the existing
  AArch64/RISC-V ELF test covering the 7 admitted members. Exec only for the 9 Buf members and the
  7 admitted Mapped members.
- Option B: exec with tolerant asserts (accept `ENOMEM`/`EPERM`). Needs the coordinator to accept
  environment-dependent results in the gate.

## 8. Risks and adversarial cases

- R1 Owner write-through (`BufWrite`, `BufFill`, `BufCopy`): the flag cannot protect it (section 5). D1.
- R2 Consumption: modelled (section 4). Needs tests, not a STOP. The earlier note that it was
  "not found" was wrong and is corrected here.
- R3 Use after free or double free: `BufLen(b)` after `FreeBuf(b)`, `FreeBuf` twice. Expected from
  the generic consume path; pin as `resource lifetime` (D3).
- R4 Alias: `BufCopy(b, 0, b, 0, n)`. Section 4, gap 2. Needs a test and a decision.
- R5 Use after unmap: `MappedRead(m, i)` after `UnmapPages(m, ...)`. Same as R3.
- R6 `ProtectPages` returns a new `Mapped` handle: the input is consumed and the result is tracked.
  Test as part of D2.
- R7 Length and offset bounds (`BufRead`, `BufWrite`, `MappedRead`, `Mincore` output): not a schema
  property. Not claimed by this group.
- R8 Kernel side effects: `Mlock`, `Msync`, `Mincore`, `AdvisePages`, `Mlock2`. D4.
- R9 ETXTBSY: exec tests must use the existing `run_with_retry` helper (used in
  `tests/fat_ptr_schema_tests.rs`, `tests/float_schema_tests.rs`,
  `tests/str_slice_array_schema_tests.rs`).
- R10 Operand literal rule for `PageAccess`/`PageAdvice`: an `Int` literal 0..=2 is accepted at
  that position (section 2). Negatives must use a literal outside 0..=2 (e.g. 3) and pin
  `expected PageAccess`.

## 9. Gates (per group PR, as in #210)

- Positive: `verify_program` accepts well-typed calls. Owners come from `AllocBuf`/`EmptyBuf`,
  mapped handles from `MapPages`. x86 exec at O0/O2/O3 for a few source programs (D4 rules apply).
- Negative (argument/expected): arity and per-position operand kind for every member, as in the
  Float slice.
- Lifetime negatives (R3-R5): separate file, `resource lifetime` pinned (D3).
- Cross: named E0902 for each non-admitted member on AArch64/RISC-V; the 7 admitted members checked
  against the arms in section 3.2.
- Windows and BareMetal x86: named E0902 for the 13 Mapped members and BareMetal `TryResizeBuf`.
- Gate: `--lib`, the profile tests, `compiler_tests` (146), full `cargo test`. ETXTBSY only with
  targeted reruns, literal in the PR.

## 10. What is still UNVERIFIED

- Whether the generic consume path is exercised by an existing test for `UnmapPages` and `FreeBuf`
  (no test was found by name for the use-after-consume case; the tests need to be written).
- The `BufCopy` same-owner alias (R4): by reading, not rejected; not executed.
- The exact diagnostic code and text for each negative in section 9: to be produced by the tests,
  not stated here.
