# P7 integration design: where capsule verdicts must gate rewrites

Status: **design only — no wiring exists yet** (hardening/integration packet,
phase 1). This document was produced after a `src/`-wide audit. Nothing in
`src/` calls the P7 checkers today; this file records where the admission
point must go and which verdict each input needs, so the wiring slice can
be implemented against a fixed contract.

## Audit findings (what exists today)

1. **The P7 checkers are library-only.** `check_rewrite_witness`,
   `check_stmt_witness`, `check_function_capsule`, `check_region_capsule`
   (all in `src/trust.rs`) have **zero call sites outside tests**
   (`tests/p7_witness_tests.rs`, `tests/p7_witness_expansion_tests.rs`).
   No optimizer pass produces witnesses; no pipeline code consumes verdicts.

2. **The only hard gate is post-hoc and inconclusive-tolerant.**
   `tiers.rs` Phase E (O3 only) runs
   `trust::validate_translation_equivalence(pre, prog)` after all passes:
   a single `main()` scalar case (empty args, fuel 50_000, tree engine
   only, via `reference_eval::compare_call`). `Mismatch` fails the build
   (E0904); **`Inconclusive` returns `Ok(0)` and the build proceeds** —
   under a certified policy that is a violation: unknown must deny.

3. **The dual-engine capsule in `main.rs` is diagnostic-only.**
   `oracle_capsule::ScalarCapsule` replays one empty-arg `main` case on
   tree+VM; mismatch exits(1), inconclusive is printed and compilation
   continues. It uses its own `Verdict` type, not the `trust.rs` capsule
   checkers, and covers scalar returns only.

4. **No policy type exists.** There is no certified/legacy/experimental
   policy enum anywhere in `src/`; "legacy" appears only in a doc comment.
   Optimizer passes in `tiers.rs` apply rewrites directly; there is no
   per-rewrite admission hook a checker could plug into.

## Where the admission point must go

Per-rewrite admission belongs **inside the pass pipeline**, at the moment
a pass wants to commit a transformation — not at the end of compilation:

- Each pass that performs a whitelist rewrite (scalar identities,
  bounds-check elimination, load forwarding, dead-store elimination)
  emits a `RewriteWitness`/`StmtWitness` alongside the candidate IR.
- A single gate function (in `trust.rs`, e.g. `admit_rewrite`) calls the
  checker and returns `Admitted` or a typed `Rejected(deny)`.
- Passes run under an explicit `Policy`:
  - `Certified` (default for release builds): only `Accept` admits.
    Any `Deny` — `UnknownRule`, `PatternMismatch`, `OperandType`,
    `DroppedEffect`, `DroppedTrap` — rejects the rewrite (pass keeps the
    pre-rewrite IR for that site; never silently applies it).
  - `Legacy` / `Experimental`: explicit opt-in flags only (CLI/env).
    Under these, a rejected rewrite may be applied anyway, but the fact
    must be recorded in `SuperoptReport` (counts per deny class) and the
    build artifact marked non-certified. Defaults never select these.
- Function/region capsules gate at function granularity: when a pass
  rewrites a whole function or a closed region, admission requires
  `CapsuleVerdict::Accept`. `CaseMismatch` rejects the rewrite;
  `CaseInconclusive`/`EngineDisagreement`/`RegionNotClosed` reject under
  Certified (unknown = refuse), and are recorded under Legacy.
- The existing Phase E whole-program check becomes a backstop, not the
  gate: under Certified its `Inconclusive` must fail the build instead
  of counting 0 validated cases. The `main.rs` diagnostic capsule can
  be replaced by `check_function_capsule` dual-engine replay on the
  same case set.

## Verdict contract per input

| Input to the gate | Certified | Legacy/Experimental (opt-in only) |
|---|---|---|
| `WitnessVerdict::Accept` | admit | admit |
| `WitnessVerdict::Deny(UnknownRule)` | reject rewrite | admit + record; artifact uncertified |
| `WitnessVerdict::Deny(PatternMismatch \| OperandType)` | reject rewrite | admit + record |
| `WitnessVerdict::Deny(DroppedEffect \| DroppedTrap)` | reject rewrite | admit + record (this is the §14 adversarial class; record loudly) |
| `CapsuleVerdict::Accept { agreed > 0 }` | admit | admit |
| `CapsuleVerdict::Deny(CaseMismatch)` | reject rewrite / fail function | admit + record |
| `CapsuleVerdict::Deny(CaseInconclusive \| EngineDisagreement \| InvalidRegion \| RegionNotClosed \| NoCases \| UnknownFunction \| SignatureMismatch \| InvalidSir)` | reject rewrite / fail function | admit + record |

Empty case lists (`NoCases`) and failed region closure must never admit
under any policy that claims certification — they are the "silently
assumed no effects" failure §7.1 forbids; under Legacy they still record.

## Minimal wiring slice (when implemented)

1. `Policy` enum + CLI/env opt-in (`--p7-policy=certified|legacy|experimental`,
   default certified for non-dev builds; the exact default for the dev
   driver is a coordinator decision).
2. `admit_rewrite`/`admit_capsule` gate in `trust.rs` (pure; verdict in,
   decision out).
3. Pass hooks: scalar identity sites in the SIR optimizer first (smallest
   surface), then bounds-check elimination, then statement rules.
4. `SuperoptReport` counters: admitted, rejected per deny class.
5. Pipeline test: a source whose optimizer would apply `x * 0 -> 0` with
   an effectful operand must, under Certified, keep the effect (or refuse
   the build); under Legacy it applies and reports the recorded deny.
   A capsule `CaseInconclusive` (e.g. fuel-starved case) must block
   admission under Certified and pass-with-record under Legacy.

Until that slice lands, the honest statement is: **P7 checkers are
verified library components with adversarial tests, but no rewrite in
the production pipeline is gated by them yet.**
