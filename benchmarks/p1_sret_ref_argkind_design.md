# P1 phase C: `ArgKind::Any` on `SretBorrow` / `SharedBorrow` — design note

Status: **document only. The schema is not changed.** Changing it needs the
coordinator's approval (per the package). Evidence below comes from reading
the code at `origin/main` (5242f86 at the time of writing). Nothing here is
executed by a new test yet.

## Current schema

`src/intrinsic_contracts.rs`:

- `signature()`: `SretBorrow => [ArgKind::Any] -> ResultKind::Sret`;
  `SharedBorrow => [ArgKind::Any] -> ResultKind::Ref`.
- `group_schema()` (Sret/Ref family, phase 5): `SretBorrow => mk(Arity::Exact(1), &[A::Any], R::Sret, ...)`;
  `SharedBorrow` likewise with `A::Any`.

So the schema accepts any operand type for both members. The arity and the
result kind are checked; the operand kind is not.

## Where the real requirement is enforced today

| Requirement | Where it is checked | Check kind |
|---|---|---|
| `&x` expression is scalar (int/float/bool/future/chan) | `src/frontend.rs` ~L12769 (`other if !mutable && …`), else E0100 | source-level, before SIR |
| `&T` type needs a scalar referent | `src/frontend.rs` ~L3077 (E0114) | source-level type parse |
| `SretBorrow` operand is a nominal struct | `src/memory_oracle.rs` L268 (`"nominal borrow requires struct"`) | runtime oracle only |
| `SretBorrow` operand is a struct, in the verifier | `src/sir_lifetime.rs` ~L805: `let Type::Struct(name) = … else { unreachable!() }` | **panic path, not a diagnostic** |
| `SharedBorrow` operand is scalar | none in SIR verification at construction | — |
| `SharedRead` referent is one complete scalar of the right encoding | `src/sir_lifetime.rs` ~L740 (`shared-reference read lacks one complete scalar referent`, encoding check) | verifier, at the read |

## Risks

1. **Panic instead of rejection (SretBorrow).** A malformed SIR whose
   `SretBorrow` argument is not a struct local reaches `unreachable!()` in
   `sir_lifetime.rs`. The schema says `Any`, so no earlier check rejects it.
   That violates fail-closed: the outcome must be a named diagnostic, not a
   panic. Source programs cannot reach it (the frontend only creates
   `SretBorrow` for struct returns), so this is a defence-in-depth gap, not a
   reachable user bug. This was found by reading; a test that feeds a
   non-struct `SretBorrow` to `verify` is needed to confirm it.
2. **SharedBorrow accepts non-scalars at SIR level.** The verifier builds a
   descriptor with `len: Some(1)`, `bytes: 8` and `encoding` from the local's
   type for any local. A non-scalar `SharedBorrow` is accepted until a
   `SharedRead` touches it, and a borrow that is never read is accepted
   silently.
3. **Oracle asymmetry.** `memory_oracle.rs` rejects non-struct `SretBorrow` at
   run time but has no check for `SharedBorrow`. The static and dynamic
   answers can differ.

## Proposal (not applied)

Add two operand kinds, so the schema states the requirement:

```rust
pub enum ArgKind { ..., NominalStruct, Scalar, ... }   // new
// SretBorrow  => [ArgKind::NominalStruct] -> ResultKind::Sret
// SharedBorrow => [ArgKind::Scalar]       -> ResultKind::Ref
```

What this changes, and what it needs:

- Every `ArgKind` match in `sir_verify.rs` and in the arity/operand checks must
  handle the new kinds. The current `Any` arm for these two members goes away.
- `SharedBorrow` on non-scalar locals becomes a named `E0901` at verification,
  instead of a silent acceptance. Existing source programs are unaffected,
  because the frontend already rejects them with E0100.
- `SretBorrow` on non-struct locals becomes `E0901`, which removes the
  `unreachable!()` path. Source programs are unaffected.
- Tests to add with the change: a non-struct `SretBorrow` rejected with E0901
  (not a panic); a struct `SharedBorrow` rejected with E0901; the existing
  `shared_borrow_then_read_verifies_for_each_kind` and
  `wrong_arity_is_rejected_for_every_member` stay green. Then
  `group_schema_agrees_with_arity_and_signature` must still pass.
- The coverage script (`benchmarks/p1_schema_coverage.py`) counts instances, not
  operand kinds, so its numbers do not change.

## What is not claimed

- No schema or verifier change is made in this note.
- The panic path (risk 1) is established by reading the code. It is not yet
  reproduced by a test.
- The proposal has not been approved. Until it is, the `Any` schema stays, and
  the risks above stay open.
