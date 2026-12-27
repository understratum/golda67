# P2 plan: sealed boundaries (document only, no P2 code)

Gate (from `docs/AGENT_COORDINATION.md`, wave P2): **"Sealed нельзя изменить через API"**
(a sealed revision cannot be changed through the API). Tasks: immutable revisions (A1) and
the environment (A6). Scope here: ownership-based immutable function revisions / `FrozenEnv`,
copy-on-write snapshots, dependency checks, handoff without repeated scans. Applicable parts
only, without breaking the borrowed seal.

This document makes no code change. Facts below were read from the code at this revision.

## 1. What exists (facts)

`src/verified.rs`:
- `VerifiedProgram<'a>`: borrowed seal over `&CompiledProgram`. Construction runs
  `sir_verify::verify_program_with_stats`. A `compile_fail` doctest proves the borrowed program
  cannot be cleared through the seal.
- `VerifiedRevision`: `Arc<RevisionData>` (program + stats). `clone()` shares the revision.
  `same_revision` is `Arc::ptr_eq`. `into_program` is copy-on-write in effect: `try_unwrap` when
  unique, otherwise a clone.
- `FuncId { revision, index }` and `LocalId { function, index }`: handles bound to the exact
  revision. A stale or foreign handle is rejected with E0901 (`revision_error`).
  A `compile_fail` doctest checks that a local handle is not accepted where a function handle is required.
- `EditTransaction`: candidate starts as a clone of the baseline. `program_mut` invalidates the whole
  environment (no changed-flag API by design). `commit` re-verifies the candidate through
  `VerifiedRevision::new`. An untouched transaction returns the same revision (`Arc` shared).

`src/sir_verify.rs`:
- `verify_target` runs only target gates (`sir_physical_abi::validate` plus x86 intrinsics, or the
  page subset). It does **not** re-run the structural pass. So `VerifiedProgram::for_target`
  adds no second structural scan on top of `new`.

Call sites (static count, not measured):
- 13 uses of `VerifiedRevision` / `VerifiedProgram::new` / `for_target` outside `verified.rs`.
- 48 uses of `verify_program` / `verify_program_with_stats` outside `sir_verify.rs`.

## 2. Gaps against the P2 gate

1. **No `FrozenEnv` type.** `VerifiedRevision` is the closest object, but it holds one whole program.
   There is no frozen environment that owns several function revisions.
2. **Edits invalidate the whole environment.** `program_mut` clones the whole program and
   the commit re-verifies everything. There is no per-function dirty set.
3. **No dependency record.** Revisions do not store which functions a function calls,
   so a dependency check cannot be done today.
4. **Scan count is not measured.** The 48 external verify call sites imply repeated work per compile,
   but nothing counts passes per compile. Any "no repeated scans" claim needs a counter first.
5. **Escape hatch.** `EditTransaction::program_mut` is a legacy `&mut` path. It keeps the
   gate open until the API is replaced.

## 3. Applicable now, without breaking the borrowed seal (proposed order)

Each step is a separate PR, one invariant per PR.

- **S1. Scan counter (measurement only).** Count structural verification passes per compile
  behind `cfg(test)` or a test-only hook. Record the count for `golda build` on the corpus.
  Gate: a table of passes per compile. No behaviour change.
- **S2. Dependency record in `RevisionData` (read-only).** Compute, during the existing single
  structural pass, the call edges of each function (user `Call` targets). Store them in
  `RevisionData`, not in a mutable API. Gate: a unit test that the edges match the SIR.
- **S3. Handoff without rescans.** Pass one `VerifiedRevision` / `TargetVerifiedProgram` from the
  driver to the emitter instead of verifying again. Enumerate the call sites from S1 first.
  Gate: S1 count drops to 1 structural pass per publication.
- **S4. Seal the escape hatch.** Remove or restrict `program_mut` to a transaction that
  records the touched function. Gate: compile_fail doctest that an edit cannot change a committed revision.

## 4. Blocked or out of scope for P2 (needs a decision)

- **Per-function `Arc` storage** (`CompiledProgram.funcs: Vec<Arc<SirFunc>>`). This is a real
  COW snapshot, but it changes the type used by frontend, codegen and the oracle. It is not a
  local change and breaks the "without breaking" rule. Needs a coordinator decision and a
  cross-track plan.
- **Incremental verification** (re-verify only the dirty functions on commit). Allowed only
  after the P5 gate "incremental == full on corpus" exists. Until then, commit stays a full
  re-verify. No partial-verify claims.
- **Changing the borrowed seal** (`VerifiedProgram<'a>` lifetime or fields). Out of scope:
  the seal's `compile_fail` doctests are the regression gate and must stay as they are.

## 5. Tests the P2 gate needs

- Existing: the two `compile_fail` doctests in `verified.rs`; `FuncId`/`LocalId` staleness.
- To add with S1–S4: scan-count test (S1); dependency edges (S2); one-pass handoff (S3);
  committed revision not editable through any public API (S4, compile_fail).

## 6. Status

- P2 code: **not started**. This document is the plan only.
- Next step needs a coordinator decision on section 4 (per-function `Arc` storage).
