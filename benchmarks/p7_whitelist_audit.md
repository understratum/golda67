# P7 whitelist audit (hardening phase 3)

Every enabled certified rule in `src/trust.rs` × (checker exists? negative
tests exist?). Plan refs: `docs/SAFETY_PERFORMANCE_PLAN.md` §6.1 (rewrite
examples), §6.2 (trust boundaries), §7.1 (capsule contents), §14
(adversarial/regression checklist). No new rules were added in this packet.

## Expression rules (`check_rewrite_witness`)

| Rule (name) | Checker | Positive | Negatives (deny class) |
|---|---|---|---|
| add_zero_right | kept-operand, int type | p7_witness positive | PatternMismatch ×2, OperandType (float) |
| add_zero_left | kept-operand, int type | positive | OperandType (float) — phase 3 pin |
| sub_zero_right | kept-operand, int type | positive | PatternMismatch, OperandType (unknown slot) |
| mul_one_right | kept-operand, int type | positive | PatternMismatch, OperandType (float) — phase 3 pin |
| mul_one_left | kept-operand, int type | positive | OperandType (bool) |
| and_true_right | kept-operand, bool type | positive | PatternMismatch, OperandType (int) |
| or_false_right | kept-operand, bool type | positive | PatternMismatch, OperandType (int) — phase 3 pin |
| mul_zero_right | dropped-operand droppable() | positive | PatternMismatch, OperandType (float; Index operand — type class fires before trap class), DroppedEffect (Call), DroppedTrap is reachable via mul_zero_left div |
| mul_zero_left | dropped-operand droppable() | positive | DroppedTrap (Div operand) |
| bitxor_self_zero | dropped-operand droppable() | positive | PatternMismatch (unequal sides), DroppedTrap (Div sides), DroppedEffect (Call sides) — phase 3 pin |
| bounds_check_elimination | full pattern + range proof + elem_size + actual-length bound | positive (incl. len<actual control) | OperandType: inflated declared len, negative literal, float mask operand, negative frame interval, bool/f32 elem_size mismatch — all phase 1; DroppedEffect/DroppedTrap via fallback droppable |

Checker notes:
- Dropped-operand rules evaluate `droppable()` only after `int_typed()`;
  a Call inside the operand is reported DroppedEffect (specific class),
  other non-int operands OperandType. Deny in all cases.
- `droppable` denies Call/StdCall (effects), Div/Rem/SafeDiv and Index
  (traps); pure literals incl. FloatBits allowed (phase-1 fix).

## Statement rules (`check_stmt_witness`)

| Rule (name) | Checker | Positive | Negatives (deny class) |
|---|---|---|---|
| load_forwarding | pattern + recursive interference scan (calls, stores into base, rebinds of base/value — any nesting depth) | positive | DroppedEffect: intervening SliceSet / BufWrite / view creation (phase 1); nested If/While writes and value rebinds (phase 3, recursive scan fixes a confirmed Accept-hole); PatternMismatch: non-Var stored value (hook-expansion phase 3 pipeline pin) |
| dead_store_overwrite | pattern + dropped-code effect scan; generalized (remainder phase 2): FieldAssign form, field identity (`base_slot`, `offset_slots`) carried by witness stmts, second-value-reads-base guard | positive (incl. FieldAssign pair) | DroppedEffect: dropped BufWrite value, dropped Print (host call), effectful index, AllocBuf initializer — phase 1; PatternMismatch: field offset mismatch, second field value reads base; DroppedTrap: Div field value — remainder phase 2 |
| dead_local_store | generalized (hook-expansion phase 1): first store `Let` or `Assign`, first-rebind window, intervening-read scan (`collect_read_slots_stmts`), dropped-init droppable | positive (incl. Assign-first, non-adjacent no-read) | DroppedEffect: AllocBuf initializer — phase 1; DroppedTrap: Assign-first Div RHS; PatternMismatch: intervening read of the slot, no rebind |

## Capsules

| Mechanism | Checker | Negatives |
|---|---|---|
| function capsule (`check_function_capsule`) | dual-engine agreement + baseline==candidate on all cases | CaseMismatch, NoCases, SignatureMismatch, InvalidSir, UnknownFunction, CaseInconclusive (p7_witness) |
| region capsule (`check_region_capsule`) | closure (live-in definedness), 4-way agreement (tree/VM × baseline/candidate incl. observations) | InvalidRegion / RegionNotClosed / EngineDisagreement / CaseMismatch / CaseInconclusive by class; adversarial: shifted region, callee revision change, alias-graph difference, mid-case fuel exhaustion (factual index), region trap, VM-leg failure index — phase 2 |

## Plan §6.1 rows NOT enabled (no checker — honest boundary)

| Plan row | Status |
|---|---|
| tail-call lowering | not enabled — `UnknownRule` pinned by test |
| vectorization | not enabled — `UnknownRule` pinned by test |
| closed-form loop | not enabled — `UnknownRule` pinned by test |

These rows stay unsupported until a dedicated checker exists; the
unknown-rule deny guarantees they can never be silently "verified".

## Findings fixed in this packet

1. **bounds_check_elimination false-range hole** (phase 1): declared
   `len` was never compared with the array's actual length; idx 5 on a
   4-element array with declared len 8 accepted. Fixed: `len <= actual`.
2. **load_forwarding nested-interference hole** (phase 3): interference
   scan was top-level only; a conditional store inside `If`/`While`
   accepted. Fixed: recursive `stmt_interferes`.
3. **droppable(FloatBits)** (phase 1): pure float literal falsely denied
   DroppedEffect on valid f32-array witnesses. Fixed.

No enabled rule was found dishonest beyond the two holes above; no rule
needed demotion to unsupported/experimental in this packet.

## Addendum (integration packet, phase 3): fuel parity

Tree and VM fuel units are identical by construction and verified
exhaustively on an observation-emitting program: for every budget
0..=104 (full run), both engines agree on completion, `EvalError::Fuel`
on exhaustion, the partial observation prefix, and exact `fuel_used`
(`tests/p6_corpus_differential_tests.rs::p6_fuel_parity_sweep_mid_observation_stream`).
Units: tree = 1 tick per call entry / statement / expression node /
CfgGraph block step (`reference_eval::tick`); VM = same ticks bundled
per instruction at prepare time (`pending_fuel`), charged lump-sum.
No gap.

## Addendum (hook-expansion packet): optimizer-site hooks

Which certified rules are actually enforced at optimizer sites under
`Policy::Certified` (default `Legacy` applies with deny recorded).
Pipeline pins in `tests/p7_integration_tests.rs`; checker units in
`tests/p7_witness(_expansion)_tests.rs`.

| Rule | Site | Under Certified | Pipeline pin |
|---|---|---|---|
| bounds_check_elimination | `scev.rs` SafeGetOr upgrade (`scev_bounds_proven`) | deny keeps checked `SafeGetOr` (trap fallback) | `p7_pipeline_bce_trapping_fallback_gated_by_policy`, `..._bce_loop_index_admits_under_certified` |
| dead_store_overwrite | `ssa_opt::run_dse_block` adjacent IndexAssign arm + FieldAssign arm (generalized form, remainder phase 2) | deny keeps first store (trap value) | `p7_pipeline_dead_store_overwrite_*` (incl. `*_field_*`) |
| dead_local_store | `ssa_opt::run_dse_block` scalar Assign;Assign arm (checker generalized Assign-first + no-read-between window) | deny keeps first assign (trap RHS); read-between window denies PatternMismatch | `p7_pipeline_dead_local_store_*` |
| load_forwarding | `ssa_opt::run_gvn_memssa_block`: `store_forward` carries provenance (recorded store stmt); stmt-level interception builds the witness window from the same block slice; generic expr-level substitution is fail-closed off under Certified (incl. BufRead twin — no checker shape) | substituted only via admitted interception (whole-expr Let/Assign load, same-block provenance, Var stored value); nested/cross-block/Return/BufRead loads never substitute | `p7_pipeline_load_forwarding_*` |

Still ungated (no checker shape; unchanged under both policies):
`run_dse_block` FieldAssign overwrite arm and trailing dead-assign
loop, `prune_unread_and_collapse_stmts` Let+Assign collapse and
unread-Let elimination, scalar (non-load) GVN copy/expression
substitutions in `rewrite_expr_gvn_mem` steps 1b+.

Remaining ungated transformations are inventoried with classes
(A: form exists / B: honest generalization / C: facility missing) in
`benchmarks/p7_ungated_inventory.md`.

Phase E backstop (`tiers.rs`, O3) now runs `check_function_capsule`
(tree+VM) via `validate_translation_capsule_with_policy`: hard denies
fail under every policy; `CaseInconclusive` only under Certified.
