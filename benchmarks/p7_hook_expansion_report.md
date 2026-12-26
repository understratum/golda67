# P7 hook expansion report (agent 4, package after PR #175)

Scope: phases 1-3 of the hook-expansion package (statement-rule hooks,
dual-engine Phase E, pipeline-level counters). Policy default remains
`Legacy` (results unchanged, denies recorded); `Certified` is opt-in
via `--p7-policy=certified` and rejects rewrites by keeping site IR.

## Phase 1 — hooked sites

### bounds_check_elimination (expression rule) — HOOKED
- Site: `src/scev.rs`, `visit_expr` SafeGetOr arm (`run_scev_bounds_and_trip_pass`).
- Witness: `RewriteWitness{rule:"bounds_check_elimination", before: SafeGetOr{..}, after: Index{.., elem_size:8}}` admitted via `admit_rewrite(report.p7_policy)`. On deny the checked `SafeGetOr` stays; on admit the existing SCEV upgrade + counters run.
- Plumbing: `visit_stmts`/`visit_expr` take a `locals_only_view` stub `&SirFunc` (checkers consult only `func.locals`; the pass holds `&mut` body slices).
- Adversarial: trapping fallback `get_or(a, i, 10 / x)` in a proven loop — SCEV proves the index, checker denies `DroppedTrap`. Legacy eliminates + records; Certified keeps `SafeGetOr`+Div. Test: `p7_pipeline_bce_trapping_fallback_gated_by_policy`. Normal case (`get_or(a, i, 0)`, loop var checker-provable): Certified eliminates. Test: `p7_pipeline_bce_loop_index_admits_under_certified`.

### dead_store_overwrite (statement rule) — HOOKED
- Site: `src/ssa_opt.rs`, `run_dse_block` adjacent `IndexAssign` arm.
- Witness: `StmtWitness{rule:"dead_store_overwrite", before:[s_i, s_i+1], after:[s_i+1]}` admitted via new `admit_stmt_witness` (trust.rs, same counter discipline as `admit_rewrite`). On deny the first store stays and the scan advances.
- Adversarial: `a[1] = 10 / x; a[1] = 7` — the pass guard (`is_side_effect_free`) admits the trapping Div; checker denies `DroppedTrap`. Legacy drops + records; Certified preserves both stores. Tests: `p7_pipeline_dead_store_overwrite_trapping_value_gated_by_policy`, `..._pure_value_admits_under_certified`.
- Coverage limit: the sibling `FieldAssign` overwrite arm and the scalar `Assign` overwrite arm in `run_dse_block` have no checker shape (the rule is `IndexAssign`-only) and remain ungated. Hooking them needs checker-shape extensions (rule-definition decisions), not site plumbing.

### dead_local_store — STOP (no matching site)
Checker shape (`check_dead_local`): `before[0]` must be `Let{slot,init}`, `before[1]` a `Let`/`Assign` rebinding the same slot, `after == before[1..]`, init droppable. No optimizer site performs that transformation:
- `run_dse_block` scalar arm eliminates `Assign; Assign` overwrites — first-stmt kind mismatch (permanent `PatternMismatch`; gating it would record a content-free deny on every scalar DSE and block the arm under Certified wholesale).
- `prune_unread_and_collapse_stmts` collapses `Let{slot,init}; Assign{slot,val}` into `Let{slot,val}` — after-kind mismatch (checker requires the `Assign` byte-identical in `after`).
- `prune_unread_and_collapse_stmts` / `run_dce_stmts` unread-`Let` elimination removes stores with no adjacent rebind at all.
Missing, one of: (a) checker extension to Assign-first overwrite (rule-definition change), or (b) an optimizer site doing Let-first adjacent-overwrite elimination. Neither is a site-local hook; left for a coordinator decision. No witness was faked.

### load_forwarding — STOP (site needs restructuring)
Checker shape (`check_load_forwarding`): a whole statement window `[IndexAssign{val=Var(vs)}, ..., Let/Assign{dst = Index{base,idx}}]` rewritten to `Var(vs)`, with an interference scan over the window.
The only store-to-load forwarding site, `rewrite_expr_gvn_mem` step 1 in `src/ssa_opt.rs` (plus its `BufRead` twin), is expr-local versioned substitution: `SsaMemState.store_forward` maps `(base_slot, memver, idx_key) -> val_expr`; loads are replaced wherever they occur inside expressions, in any nesting, with no store-stmt provenance recorded. A faithful `StmtWitness` requires missing optimizer restructuring:
1. record store-stmt provenance (stmt clone + owning block identity/index) in `SsaMemState` at `IndexAssign` insertion;
2. a stmt-level interception point for whole-expr `Let`/`Assign` loads to build the window from one block slice;
3. Certified-blocking of the generic expr-level substitution for every non-intercepted forward (otherwise the gate is bypassable) — including nested loads, branch/loop-cloned states, and the `BufRead` heap twin (which has no checker shape at all).
That is a pass/state redesign, not a site hook. Left unhooked rather than faked; the generic substitution continues under both policies today (forwarding is semantics-preserving by the pass's own versioning).

## Phase 2 — Phase E dual-engine capsule backstop
- `validate_translation_capsule_with_policy` (trust.rs) replaces the tree-only `compare_call` inside Phase E (`src/tiers.rs`, O3): `check_function_capsule` with the identical case set (function `main`, no arguments, fuel 50_000). Tree oracle and bytecode VM must agree with each other and with the candidate.
- Verdict mapping preserves the historical policy structure: hard denies (`CaseMismatch`, `EngineDisagreement`, `SignatureMismatch`, `UnknownFunction`, `InvalidSir`) fail the build (E0904) under **every** policy — the former tree `Mismatch` behavior; `CaseInconclusive`/`NoCases` fail only under `Certified`, `Ok(0)` (zero validated) otherwise. `Ok(agreed)` feeds `alive2_validated_rewrites` exactly as before.
- Capsule counters recorded in the merged report via `admit_capsule` (`p7_capsule_admitted`/`p7_capsule_rejected`).
- main.rs diagnostic: the `ScalarCapsule` block is replaced by the same `check_function_capsule` replay (exit 1 on `CaseMismatch`/`EngineDisagreement`, inconclusive line otherwise). The cheap tree-gate line (`validate_translation_equivalence_with_policy`) is unchanged. `ScalarCapsule` remains in `oracle_capsule` (used by `oracle_vm_tests`/`fp_oracle_tests`); it was not deleted.

## Phase 3 — counters at pipeline level
All asserted in `tests/p7_integration_tests.rs` on the merged `SuperoptReport` of compiled programs (not only unit `admit_*`): `p7_admitted`, `p7_rejected_dropped_trap` (dead-store + BCE adversarial, both policies), `p7_capsule_admitted`/`p7_capsule_rejected` (Phase E inconclusive under Legacy; mismatch/agree direct), plus behavioral counters (`dse_eliminations`, `scev_bounds_proven`, `alive2_validated_rewrites`) proving apply-vs-preserve at the site.

## Behavior summary
Default `Legacy` builds: identical output IR/results as before the package; only P7 counters are newly recorded for the two hooked sites and the Phase E capsule verdict. `Certified` builds: trapping-operand BCE and dead-store eliminations are refused (checked forms/stores preserved), inconclusive Phase E refuses the build.

## Resolution addendum (follow-up packet, agent 4 decisions)

Both STOP verdicts above were taken into work by coordinator decision:

- **dead_local_store — resolved (checker generalized).** `check_dead_local`
  now accepts Assign-first overwrites: first store may be `Let` or
  `Assign`, the rebinding store is the first subsequent rebind of the
  same slot, intervening statements must not read the slot
  (`PatternMismatch` otherwise), dropped first RHS must be droppable.
  The `run_dse_block` scalar Assign;Assign arm is hooked through
  `admit_stmt_witness` (trap RHS: Certified preserves, Legacy
  eliminates + records). Pipeline pins:
  `p7_pipeline_dead_local_store_*`; checker pins in
  `p7_witness_expansion_tests` (Assign-first accept, non-adjacent
  no-read accept, read-between `PatternMismatch`, Div `DroppedTrap`).
- **load_forwarding — resolved (provenance + interception).**
  `SsaMemState.store_forward` values now carry the recorded store
  statement (provenance). Phase 2: the generic expr-level substitution
  (Index and BufRead twin) is fail-closed under `Certified`
  (`store_forward_ok` flag; Legacy unchanged). Phase 3: stmt-level
  interception in `run_gvn_memssa_block` builds the `load_forwarding`
  witness window from the same block slice (provenance located by
  equality search) and substitutes only on `admit_stmt_witness`;
  non-intercepted forms (nested/cross-block/Return loads, BufRead)
  stay blocked under Certified. Pipeline pins:
  `p7_pipeline_load_forwarding_*` (fail-closed cross-block/BufRead,
  admitted whole-expr substitution, non-Var stored-value
  `PatternMismatch` adversarial). No GVN restructuring beyond
  provenance recording + the interception point was needed.

## Remainder addendum (P7-остаток package)

- **Inventory (phase 1):** `benchmarks/p7_ungated_inventory.md` —
  every remaining ungated transformation in ssa_opt/egraph/superopt/
  scev classified A (checker form exists: 4 superopt_binary arms),
  B (honest generalization: FieldAssign-overwrite first, then scalar
  identity/cancellation/liveness families), C (named missing
  facility: LEA family, magic synthesis, idiom/closed-form collapses,
  density/egraph extraction, GVN scalar steps, LICM/hoists, CFG
  facilities, single-use forwarding).
- **FieldAssign-overwrite (phase 2, coordinator priority) — HOOKED.**
  `check_dead_store` generalized: FieldAssign pair with identity
  (`base_slot`, `offset_slots`) carried by the witness statements;
  dropped first value must be droppable, second store's value must
  not read the base (it may observe the first store). The
  `run_dse_block` FieldAssign arm (ex-`DseKill::Other`) emits the
  witness through `admit_stmt_witness`. Adversarial `p.x = 10 / d;
  p.x = 7`: Certified preserves both stores + Div (dse=0), Legacy
  eliminates + records `DroppedTrap`; pure value admits under
  Certified. No semantics lost in the witness — field identity is
  structural in the stmts.
