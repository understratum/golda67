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

## Addendum (S8): class-B leftovers gated (B1–B6)

Design: `benchmarks/p7_class_c_facility_design.md` §B. One commit per
piece; per-piece adversarial tests (trap/effect preserved under
Certified, admitted-with-record under Legacy, normal case admitted
under Certified) and `p7_*` counters on every new rule. Checker pins
in `tests/p7_witness_tests.rs` (`p7_s8_b*_witnesses`), pipeline pins
in `tests/p7_integration_tests.rs` (`p7_pipeline_*_s8` shapes below).

| Rule(s) | Site | Under Certified | Pins |
|---|---|---|---|
| neg_neg, bitnot_bitnot, not_not | `superopt_expr` Unary involution arms | unprovable operand class (e.g. Call result) keeps the double negation | checker `p7_s8_b1_unary_involution_witnesses`; pipeline `-(-a)`/`!!b` admit, `-(-g(a))` kept (`p7_rejected_operand_type=1`) |
| const_unary_fold | `superopt_expr` Unary literal arms | checker re-evaluates wrapping fold; direct literals fold upstream in the frontend, a copy-propagated literal reaches the site at O1 | checker `p7_s8_b1_const_unary_fold_witnesses`; pipeline `p7_pipeline_const_unary_fold_admits_under_certified` |
| select_const_arm | `superopt_expr` Select, Bool-literal cond | unreachable from source (frontend folds literal-cond selects); `after` must be the taken arm re-derived by the checker | checker `p7_s8_b2_select_witnesses`; pipeline unreachable pin |
| select_same_arms | `superopt_expr` Select, structurally equal arms | trapping cond `(10/d)==0` kept (DroppedTrap); site guard remains `is_side_effect_free` | checker (same); pipeline `p7_pipeline_select_same_arms_*` |
| div_pow2_shift, rem_pow2_mask | `superopt` Div/Rem pow2 arms | unproven lhs range denies OperandType (BCE precedent); Div/Rem kept | checker `p7_s8_b3_pow2_witnesses`; pipeline refined-dividend admits + wrapped-negative pin |
| andn_left, andn_right | `superopt` BitAnd BMI arms | non-int operand denies OperandType; kept-both otherwise; each rule accepts only its own BitNot side | checker `p7_s8_b4_bmi_witnesses`; pipeline `p7_pipeline_bmi_idioms_admit_under_certified` |
| blsi, blsr | `superopt` BitAnd BMI arms (Sub + Lea spellings) | duplicated trapping operand kept (`(10/d) & (-(10/d))`, DroppedTrap); effectful x DroppedEffect | checker (same); pipeline `p7_pipeline_blsi_trapping_operand_gated_by_policy` |
| const_fold (StdCall MulHi64/UMulHi64 form) | `ssa_opt::rewrite_expr_gvn_mem` | hi word recomputed via i128/u128; signed/unsigned conflation denies PatternMismatch | checker `p7_s8_b5_mulhi_const_fold_witnesses`; pipeline O1 copy-prop reachability admits |
| add_reassociate_right | `ssa_opt::try_reassociate_acc_add` via `prep_stmts`/`finalize_scalar_codegen_prep` (report threaded from `tiers.rs`) | acc-reading rest keeps original nesting (PatternMismatch); non-Add spine, no-op, swapped rest deny | checker `p7_s8_b6_add_reassociate_witnesses`; pipeline `p7_pipeline_add_reassociate_*` |

Counter evolution in S8: gating the inner andn sites means the S4
`or_absorption` pipeline cases now also count the inner admitted BMI
rewrite (`p7_admitted` 1 -> 2 where absorption admits; in the trapping
case the kept-both andn admission counts, the absorption DroppedTrap
record is unchanged). Test comments updated in B4.

F1 stamper audit (B3 slice obligation): both producers of the `lhs_iv`
annotation on Div/Rem nodes were re-read — frontend refined types
(source-annotated intervals) and `finalize_scalar_codegen_prep`'s
`stamp_nonneg_expr`, which stamps `[0, MAX]` only under
`expr_proven_nonneg` (recursive proof over nonneg-tracked slots and
literals). The wrapped-negative pipeline pin
(`p7_pipeline_pow2_wrapped_negative_never_reduced`) proves
end-to-end that a negative-going dividend earns no stamp.
`scev.rs` trip-count intervals feed the same annotation class and
stay a named F1 obligation for their consuming slices (C9).


## Addendum (S9): C2 magic-triple verifier (facility F5)

Design: `benchmarks/p7_class_c_facility_design.md` §C2 + §F5,
as amended by the coordinator instruction (single source; sites
switched to the verifier, no duplicate helpers). Synthesis
(`magic_signed_i64` / `magic_unsigned_i64`) moved from
`superopt.rs` into `trust.rs`; every consumer (superopt notes,
codegen templates, lir imm64 counting, frontend comptime
intrinsics, tests) resolves through trust. Verifiers
`check_magic_triple_signed` / `check_magic_triple_unsigned`
re-derive the canonical triple from `d` alone and require exact
equality. Exactness is deliberate (deviation from the design's
GM-sufficiency sketch): a round-up unsigned triple can satisfy
the signed Granlund-Montgomery break condition at a larger
shift (d = 5: unsigned `(0xCCCC...CCCD, 2)` is a valid signed
magic at shift 2), so a sufficiency-style check cannot deny
signed/unsigned conflation; synthesis correctness is pinned by
the property grid instead (below).

| Gate | Site | Under Certified | Pins |
|---|---|---|---|
| (a) const-divisor admission | superopt Div/Rem `*d > 1` note arms via `admit_magic_signed` / `admit_magic_unsigned` (unsigned when `lhs_iv.lo >= 0` and non-pow2, else signed -- mirroring codegen's template choice) | deny records `p7_rejected_pattern_mismatch` and drops the note, counter, and cycle estimate | pipeline `p7_pipeline_magic_const_div_rem_admit_under_certified` (signed + unsigned, div + rem) |
| (b) runtime-divisor rewrite | `ssa_opt::rewrite_div_to_runtime_magic` via `admit_runtime_magic` (frame re-read: divisor slot `Type::Int` interval `lo >= 2`, dividend `lhs_iv.lo >= 0`; LICM collection guard stays as pre-filter) | unproven frame denies OperandType; plain Div with trap semantics kept | pipeline `p7_pipeline_runtime_magic_refined_admits_under_certified`; adversarial `..._unproven_local_denied_under_certified` (`let d = b + 1` -- LICM collects, frame type unrefined, deny) |
| (c) codegen materialization | unsigned BMI2/mul and signed imul templates verify the triple before emitting; on divergence control falls through to generic idiv (signed template verifies before emitting `lhs`, so no double evaluation) | no unverified triple is ever templated | checker pins `s9_verifier_*` / `s9_admit_magic_*` / `s9_runtime_magic_frame_predicate`; grid `s9_magic_grid_vs_i128_u128_reference` |

Domain honesty: verifiers require `d >= 2` (signed) and
`2 <= d <= i64::MAX`, non-power-of-two (unsigned). Divisors
0/1/-1 never reach a template, so the `MIN / -1` Overflow trap
is preserved structurally, not by case analysis. Pow2 unsigned
pairs are outside the verifier domain (shift/mask fastpaths own
them in codegen; signed pow2 uses the synthesis special case).

Property grid (this slice): 2,112 divisors (2..=2048, pow2
1..2^62, 2^52/2^53 neighbourhoods, MAX-1/MAX, misc large) x edge
+ random dividends vs i128/u128 reference division, simulating
the codegen-exact signed sequence (post-shift sign correction):
`cases=333594 unsigned_none=788 divisors=2112`, 0 divergences --
9x the agent-2 grid precedent (36k+ cases). 788 divisors have no
64-bit unsigned round-up magic and use the signed fallback, as
before.

Counter evolution in S9: the B3 wrapped-negative pipeline pin
(`p7_pipeline_pow2_wrapped_negative_never_reduced`) now counts
`p7_admitted == 1` -- the C2 magic admission for the const
divisor (2 / 4) -- where S8 pinned 0 because no gate existed at
that site. The pow2 witness itself still never fires there
(site pre-filter `lhs_iv.lo >= 0`); the Div-kept / no-Shr shape
pins are unchanged. Test comment updated in S9.

C9 note: the LICM divider hoist's C2 dependency is discharged
by gate (b). The remaining C9 parts (invariant-Let and
invariant-ArraySum hoist provenance) are recorded in
`p7_ungated_inventory.md` as the next available slice -- not
started here.

## Addendum (C9): LICM family gated (divider invariance + parts (1)(2))

All three sites in `ssa_opt::run_licm_and_runtime_hoist` now pass a
trust-side predicate gate before anything materializes. The checker
facility is a write-scan over a loop body recomputed in `src/trust.rs`
(`LicmWrites`: scalar writes = Let/Assign slots, mem writes =
IndexAssign/FieldAssign bases, nested bodies recursed, expression
memory writers mirrored from the site scan) -- deliberately STRICTER
than the site sets in one respect, per the design's "call kills": a
user `Call` mentioning `Var(s)` anywhere in its arguments marks `s`
written (&mut aliasing cannot be excluded at SIR level; the site scan
tracks only mem kills through calls). Scan failure on an unaccountable
form fails closed. Deny class is OperandType throughout; counter
algebra matches `admit_runtime_magic` (Certified denies and keeps the
original stmt; Legacy admits with the deny recorded).

| Gate | Site | Under Certified | Pins |
|---|---|---|---|
| (3) divisor invariance | `collect_invariant_runtime_divisors` candidates via `admit_divisor_invariant` before slot allocation; S9 frame proof unchanged per Div | deny leaves the loop body byte-identical -- no dead `__hoist_div_*` locals, no dead Lzcnt preheader (mul/sh slots now allocate lazily inside the rewrite on the first admitted Div) | units `c9_divisor_invariant_*` / `c9_admit_divisor_invariant_*`; pipeline `p7_pipeline_runtime_divisor_call_kill_denied_under_certified` (O1; at O2 the inliner folds first) |
| (1) invariant Let | site filters kept (`is_side_effect_free`, `expr_is_loop_invariant`, prior-write count); checker re-derives over the current body (remaining ++ candidate ++ tail): init reads subset of never-written slots, init `droppable`, slot written exactly once | trapping inits the site filter admits (Div/Index -- `is_side_effect_free` does not exclude them) stay in the body: no zero-trip trap introduction. Loop-carried reads and double-written slots deny | units `c9_licm_let_*`; pipeline `p7_pipeline_licm_let_clean_hoist_admits`, `..._trapping_init_denied_under_certified` (Div let; part (3) then rewrites the in-body Div under its own gate), `..._index_init_denied_under_certified` |
| (2) invariant ArraySum | `admit_arraysum_hoist` over `preheader ++ body` span before the sum slot allocates | aliasing write (`arr[i] = ...`), preheader-span write, call kill, or all-mems poison on the base denies; writes before the preheader point (e.g. an array-fill loop) happen-before and correctly do not deny | units `c9_arraysum_*`; pipeline `p7_pipeline_arraysum_hoist_admits_under_certified`; execution equivalence unchanged (`compiler_tests` licm repeated-array-sum pin) |

Form honesty: these are predicate gates (F4-lite), not the design's
While-window StmtRule witness form -- the same exact-re-derivation
precedent S9 set against GM-sufficiency. The full windowed witness
facility remains unbuilt class-C infrastructure.

Counter evolution in C9: the S9 refined-divisor pipeline pin now
counts `p7_admitted == 2` (divisor-invariance admission + S9 frame
admission) where S9 pinned 1; the unproven-local pin additionally
asserts the fail-closed body (no `Lzcnt`, no `__hoist_div_*` locals)
under Certified.

Residual caveats (recorded, not gated here):
- Part (1) zero-trip VALUE effect: an admissible let still writes
  its slot in the preheader on a zero-trip loop. If that slot were
  read after the loop, the value differs from the pre-loop value.
  This is pre-existing site behavior (the gate only restricts
  hoists); the design's three obligations do not include post-loop
  deadness, and let slots are frontend temps in practice. Not
  checker-proven either way.
- Call-kill strictness costs some Certified hoists the site scan
  would have allowed (by-value reads of the divisor in a call
  argument deny invariance). Design-mandated; Legacy unaffected.
- Legacy semantics are unchanged everywhere in C9 (gates record
  admits/denies only); all C9 behavior change is Certified-only
  restriction toward the pre-hoist forms.

## Addendum (C1): LEA fusion family gated (lea_identity facility)

All eight Lea site groups in `superopt::superopt_binary` now pass
`admit_lea_identity` (`src/trust.rs`) before returning: x+x,
Add-Lea fusions (disp folds both base variants, base attaches
both orientations) and the x+disp synth, Sub-Lea cancels (both)
and the Sub disp synth, Mul small-const synthesis
(*2/*3/*4/*5/*8/*9). One normalizer/checker for the family, per
the design's recommendation over per-shape rules.

Facility: both sides normalize to coefficient form
`(const, Σ coeff_i·atom_i)` over structural atoms (`expr_eq`
identity; non-decomposable subexprs are atoms), coefficients
compared as wrapping i64. Obligations re-derived in the checker:

| Obligation | Mechanism | Deny class |
|---|---|---|
| linear forms both sides | normalizer (fail-closed 64-term cap) | PatternMismatch |
| after-Lea encoding hardware-exact | scale whitelist {1,2,4,8} (scale-3-shaped encodings deny even when the identity holds); disp: node field is i32 and normalization runs in i64, so any pair whose implied disp overflows i32 cannot match a representable after form -- the re-derivation of the sites' `i32::try_from` guard for ALL forms, not only the Add disp-folds the sites pre-check | PatternMismatch |
| atoms int-typed in frame | `int_typed` (float-bits atoms deny; Index/Call atoms deny here too -- `int_typed` is the frame predicate and does not prove them) | OperandType |
| equal forms mod 2^64 | wrapping coefficient comparison | PatternMismatch |
| occurrence counts | decrease (Sub-Lea cancels: 2->0) requires `droppable` atom; equal admits regardless of trapping; increase admits via purity (below) | PatternMismatch |

Count semantics, stated precisely (the design's informal gloss
"Mx `*3` keeps count 2=2" is occurrence counting under a
different convention): implemented counting is syntactic atom
occurrences in the expression tree. x+x is 2->2 (equal: trapping
Div atom admits, pinned at checker and pipeline level -- a trap
fires identically in both forms). *2/*4/*8 are 1->1. *3/*5/*9
are 1->2 INCREASES; they admit because int-typed atoms are pure
(leaves are Int/Var, ops are arithmetic -- no effects exist to
duplicate, and a pure trap fires at its first evaluation either
way). Effectful atoms (Call) never reach the count rule: they
deny OperandType at the int-typed obligation (pinned: `g(a) * 2`
denied Certified, fused Legacy with record). Decreases are the
soundness-critical direction and are gated as designed: the
trapping Sub-Lea cancel `(a/b + a/b) - (a/b)` is denied
PatternMismatch under Certified (pipeline pin; at checker level
both cancel orientations). This closes a second latent hole of
the same family as C9 part (1): the site pre-filter
`is_side_effect_free` admits trapping cancelled operands.

Property grid (`tests/lea_identity_property_tests.rs`, exact
wrapping reference evaluator, no sufficiency shortcut): 3,000
generated pairs (valid=575, perturbed=2425, admitted=575);
admit implies eval-equal on 52 assignments (basis, i64
extremes, randoms); template-valid pairs admit; scale-3,
disp-off-by-one, implied-disp-overflow, and coeff-swap
perturbations deny.

Counter evolution in C1: every Lea fusion now records a
`p7_admitted`, so 22 pre-existing integration pins asserting
exact program-wide admission counts were updated by their
measured deltas (+1 per program containing a Lea fusion;
const_branch_elimination counts 3 where it pinned 1). Two pins
(add_zero_right/sub_zero_right, Call-operand programs) now also
record the LEA OperandType deny on the kept expression
(`p7_rejected_operand_type` 1->2) and assert the Certified body
keeps the plain Add -- the "later LEA normalization may still
shape the kept expression" those pins anticipated is itself
gated now. All shape assertions otherwise unchanged.

Residuals (recorded, not gated here):
- Egraph-internal Lea synthesis untouched (design: covered
  under C6 extraction).
- The scale whitelist constrains after-Lea encodings at these
  sites only; pre-existing Lea nodes from other constructors
  are decoded by the normalizer at face value on the before
  side (identity math is scale-agnostic).
- Index atoms deny OperandType even for equal-count x+x
  (conservative `int_typed`); Certified loses those fusions
  vs Legacy. Soundness-neutral restriction, documented in
  the unit pin.
- Predicate-facility form (no witness fabricated), C9
  precedent; Legacy semantics unchanged everywhere.

## Addendum (S11): F2 oracle parity + F3 expr capsule (facilities, no sites)

F2: `reference_eval` gains the class-C expression forms with
semantics mirrored from `trust::eval_expr`, pinned by a parity
grid (32 templates x 300 envs; inconclusive reference results
make no claim, every comparable case must agree bit-exactly, every
template must produce comparable cases). Residual: the bytecode
VM still does not implement these forms, so function capsules on
programs using them verdict CaseInconclusive (capability
asymmetry) -- `check_function_capsule` now classifies a lone
EvalError::Unsupported that way instead of EngineDisagreement
(F2 fixup). Certified still refuses; Legacy admits-with-record,
matching pre-F2 outcomes. When the VM gains coverage, capsules
start accepting on two-engine evidence with no checker change.

F3: `check_expr_capsule` / `admit_expr_capsule` in `src/trust.rs`
(Phase-E, per-site, all tiers; same counters and policy algebra
as function/region capsules). Sampled: 32 envs, value + stdout +
final array contents compared; scalar finals unobservable
(ParReduce-vs-closed-form accepts); interpreter heaps cleared per
side (ordinal alignment). Unsupported forms (Await/StructLit/
standalone ArrayLit/ArrayRepeat, unknown callee) and fuel
exhaustion are inconclusive denies. No site consumes it yet (C5/
C6 later); Legacy semantics everywhere unchanged because nothing
calls it today.

## Addendum (S12): egraph extraction gated (FMA precondition + F3 capsule)

`opt_expr` in src/egraph.rs no longer applies extractions
unconditionally. `admit_egraph_extraction` runs, in order:
(1) identity (`trust::expr_eq`, now pub(crate)) -- pass-through,
no capsule, no counters;
(2) FMA precondition -- a candidate introducing any Fma node
requires every FloatBin Mul/Add node in the input pattern to
carry fast_math=true (`fma_contraction_permitted`, re-derived
from the SIR; the saturation rule's fast_math match is treated
as the site's claim and not trusted). Violation hard-denies
under Legacy and Certified alike: the unfused form stays and no
p7_capsule counter moves (a hard deny is not a capsule verdict);
(3) F3 expr capsule via `admit_expr_capsule` on `report.p7_policy`
(same counters/algebra as function capsules). `egraph_saturations`
accounting is preserved on the deny path; `fma_contractions`
counts post-admission contractions only.

Frame note: tiers.rs hands the pass `&mut SirFunc` only (frozen,
untouched); the capsule frame therefore carries no callees, so a
Call-bearing candidate would verdict UnsupportedForm (Certified
deny). In practice unreachable at this site: `safe_bounded_input`
already excludes Call-containing expressions from saturation, and
call arguments are gated as their own attempts.

Residuals (recorded, not gated here):
- Stage-2 justification chains deferred per design; stage-1
  soundness rests on rule equivalences + sampled capsule as
  backstop (32 envs), with the FMA precondition removing the one
  rounding-changing contraction class from sampling's remit.
- FMA precondition scope is the whole expression being replaced
  (conservative): an unrelated non-fast_math FloatBin Mul/Add in
  the same expression also denies a licensed contraction.
- Capsule under Legacy still applies diverging extractions
  (admit-with-record) -- unchanged pre-S12 behavior, now counted.
- Compile-time: compiler_tests wall-clock median 16.69s -> 16.95s
  (+1.6%, same-session A/B; one 19.54s sandbox outlier in 7 runs).

## Addendum (S13): density segments gated (structural contract + region capsule)

`density_superoptimize_segment` (src/superopt.rs) no longer
splices replacements unconditionally: on a cheaper candidate it
calls `admit_density_segment(seg, candidate, base_local,
base_local + new_locals.len(), report.p7_policy, report)`.
Checker-recomputed contract: live-ins = order-aware
read-before-def slots of the original segment (not the engine's
inlined-form `collect_free_slots`); live-outs = exactly the
segment defs. Structural violations -- candidate forms outside
Let/Assign pure-int, writes outside defs U [base_local,
candidate_locals) (freshness/collision), dropped before-defs
(live-out coverage), free reads outside live-ins -- hard-deny at
any policy with no p7_capsule movement (S12 precondition
precedent). Sampled divergence goes through `check_region_capsule`
(synthetic witness: params = live-ins for definite-init, locals
sized to candidate_locals; 32 cases from the shared corpus) and
`admit_capsule`: Certified keeps the original segment, Legacy
applies with record. Density's own counters
(density_superoptimized_blocks / density_instructions_saved)
count post-admission only. Capsule level is region (not expr)
because the replaced unit is a statement list; the §F1
duplicate-model fallback remains rejected.

Residuals (recorded, not gated here):
- Dual-engine region capsule: forms the bytecode VM does not
  implement yet (several class-C forms post-F2) verdict
  inconclusive, so Certified refuses such segments until VM
  coverage lands. Legacy artifacts byte-identical (battery pins
  unchanged, zero pin updates in S13).
- Live-outs compare ALL segment defs (including dead ones):
  stricter than reads-after intersection; the engine always
  emits every output, so no false denies observed.
- Compile-time: compiler_tests wall median 18.03s -> 17.97s
  (-0.3%, same-session A/B medians of 3; density segments in
  that corpus are few).

Addendum S14 (C4 closed forms): the ClosedForm* whitelist entries
are now exact-proof obligations, not sampled capsules. Admission
requires the trust.rs identity checkers to re-derive the summand
shape with an independent extractor (the superopt site extractors
extract_linear_in_var / extract_additive_update /
is_var_squared are claims), match the candidate node's
coefficients and bounds, and discharge start <= end from
intervals recomputed out of func.locals + structure; stamped
lhs_iv/rhs_iv annotations on the surrounding binary are never
read (mis-stamp pins in closed_form_tests.rs). Undischarged range
is structural hard-deny at any policy — admit-with-record does
not apply to exact identities, and no ClosedForm node is emitted
(loop/ParReduce unchanged); refusals counted in the new additive
closed_form_collapses_denied counter (post-admission collapse
counters unchanged). Linear also requires the codegen-parity
domain (span and s+e-1 fit i64), because the wrapping-i64 x86
codegen and the i128 node semantics diverge outside it; Square
and XOR codegen are exact on the full i64 range (empirical
boundary pins: e = i64::MAX Gauss, 10^9 squares, 10^12 XOR,
near-i64::MAX domain-gate deny). Residuals (recorded): interval
soundness for Type::Int locals remains the named section-F1
stamper obligation (checkers trust declarations as data only);
loop_nest debug-panics on span-overflowing literal ranges before
superopt (pre-existing, outside C4). Battery: zero pin updates;
compiler_tests wall median 13.36s -> 14.25s (+6.7% steady-state,
under escalation threshold).

Addendum S15 (C7 inlining): the `inline_expansion` stmt rule
(src/trust.rs) admits whole-function inline expansions at the
live whole_prog site (src/whole_prog.rs registries; the earlier
superopt wiring is stage-1 on a dead path -- tiers.rs passes
prior_funcs=&[]) only when the checker re-derives the expansion
from the witness window plus a callee snapshot: site-shaped
interpretations (superopt kernel; whole_prog expr cost<=28
single terminal; whole_prog block 2..=6 Lets with sequential
substitution), generalized roots (Let/Assign/Return/Expr/
If-cond/IndexAssign), cost and speculatable mirrors, and
snapshot exclusions mirroring the site registration filters
exactly (shared addresses, async, param qword>1; purity is not
a site condition and is not checked). Two checker-side
completeness properties carry the safety argument: substitution
is complete (site subst gaps on FloatBin/Fma/RuntimeDivMagic/
ClosedForm*/ParReduce/Await deny on divergence -- safe
direction, test-pinned), and at non-strict positions every
materialized prelude Let must be droppable (constant-divisor
Div/Rem/SafeDiv by k != 0,-1 admitted as non-trapping in the
C7-local cf_droppable; variable divisors deny DroppedTrap;
effectful args deny DroppedEffect). Structural obligations
hard-deny at any policy with no counter movement; admission
increments p7_admitted and the site counts whole_prog_inlined
post-admission only, rolling back caller_locals/segment on
deny. Residuals (recorded): CfgGraph pre_term expansions stay
ungated-counted (stage-1 precedent, outside S15 scope);
codegen evaluates Call args right-to-left while
trust::eval_expr is left-to-right (pre-existing backend
property, observed not changed); compile-time wall median
14.67s -> 15.06s (+2.7%), battery green with zero pin updates.

Addendum S16 (F4-lite + C14 single-use forwarding): the new
`single_use_forward` stmt rule (src/trust.rs) admits
forward_single_use_lets substitutions (src/ssa_opt.rs) only
when the checker re-derives the whole window: pure-scalar
init eligibility (site mirror, evaluated after interference
so effect-class violations report first), independent recount
(exactly one read of the forwarded slot, located in the use
stmt, nested/implicit reads counted; the slot unwritten
throughout the window), F4-lite WindowFrame interference over
the between window (slot writes vs init deps, mem-base writes
vs init load bases, Call kill-all when init loads) and
execution-order pre-read interference inside the use stmt
(If-branch sensitive), loopish/shared-address use denials
mirroring the site's nonloop subst shapes, and structural
equality between the site stmt and the checker's own complete
substitution (cf_subst_complete). Obligations are
deterministic: hard-deny at any policy via
admit_single_use_forward; p7_admitted and the site's
dce_eliminations count post-admission. F4-lite itself
(WindowFrame slot/mem/call scans, load_forwarding
stmt_interferes reimplemented over it) is verdict-identical
on the corpus -- rejected and forward counters unchanged in
every suite; the full flavour's FieldAssign/iter-slot/SimdVec
interference widening is unreachable on well-typed windows.
Residuals (recorded): loop-nested uses deny by pinned
semantics (no loop-invariance proof attempted -- mirrors the
site); intra-expr call ordering before the read is not
analysed (unreachable interference for pure-scalar inits:
scalar deps are unwritable by calls and load-carrying inits
deny on eligibility). Pins: 4 exact p7_admitted asserts in
p7_integration_tests +1 each (one C14 admission per program;
measured, explained at each assert); compile-time wall median
16.26s -> 15.39s (within baseline spread). Consumers C8/C11/
C16 ride WindowFrame next.

Addendum S17 (C8 GVN scalar steps): the `copy_alias` and
`gvn_available` stmt rules (src/trust.rs) admit the two GVN
scalar steps of rewrite_expr_gvn_mem (src/ssa_opt.rs) only
when the checker re-derives the whole window by position:
def shape (Var copy for copy-alias; Let/Assign with a
producible key for gvn_available -- literal/Var keys deny,
Call/effectful subexprs deny), type mirrors from
func.locals (equal scalar types for copy-alias; avail not
Array/Struct/Str/Slice), occurrence location by exhaustive
single-substitution search with key equality modulo
commutativity, and F4-lite interference over the window:
stable-slot writes (avail + key free slots; {slot, src})
anywhere between def and use or in the use stmt deny; for
load-bearing keys, mem-base writes to read bases
(IndexAssign/FieldAssign/SimdVecLoop) and Call kill-all in
the between window deny, as does a mem-base write in the
use stmt. No site version counter is ever read -- position
replay is wrap-immune by construction (pinned by the
synthetic repeated-writes case). Obligations are
deterministic: hard-deny at any policy via admit_gvn_window;
p7_admitted and the site's ssa_gvn_eliminations count
post-admission only (deny leaves the expression intact).
Residuals (recorded): cross-block defs deny fail-closed
(provenance not found in the current block slice -- phase-3
precedent); CfgGraph terms carry no gate context (fires
deny); intra-expr call ordering inside the use stmt is not
analysed (S16 residual, unreachable for the scalar-stable
set). Pins: 1 exact p7_admitted assert +1 in
p7_integration_tests (probe-measured, explained at the
assert); compile-time wall median 16.31s -> 16.61s (+1.9%,
within baseline spread, under the 10% hot-path threshold).
Consumers C11/C16 ride WindowFrame next; full F4 witness
form remains unbuilt.

Addendum S19 (C3 Kernighan popcnt): the `kernighan_popcnt`
stmt rule (src/trust.rs) admits the superopt While-arm
collapse only when the checker re-derives the full loop:
cond `x != 0`/`0 != x` on a Var slot; body exactly two
plain Assigns (either order, duplicate roles deny) -- one
x-write in a mirrored clear-lowest-bit form, one distinct
slot-c write in a mirrored increment-by-one form; cond/body
subexpressions droppable by form (loads/BitNot deny
DroppedTrap before form matching); after exactly
[Assign{c, c+Popcnt(x)}, Assign{x, 0}] (interval annotations
on the site-constructed Add are output, not re-derived).
The clear-form mirror follows the site helper arm for arm
-- Blsr(Var(x)) top-level (reachable: the gated blsr expr
rewrite runs on the body first), Sub/Add(-1)/Lea sub1
spellings, both BitAnd orders -- correcting design §C3's
two-form shorthand by probe evidence. Obligations are
deterministic: hard-deny at any policy via
admit_kernighan_popcnt; p7_admitted and the site's
hardware_idioms/loops_collapsed counters count
post-admission only; on deny the While is untouched.
Residuals: none new (exact-shape rule; no interval or
frame obligations beyond the window). Pins: zero moves
(probe-measured +1 admission per collapse, no exact-pin
program carries a collapsing loop). Compile-time wall
median 15.10s -> 15.33s (+1.5%, within baseline spread).

Addendum S20 (C10 full-array reduction): the
`full_array_reduction` stmt rule (src/trust.rs) admits the
LICM canonicalization (src/ssa_opt.rs -- design §C10's
superopt.rs attribution is stale) only when the checker
re-derives the exact serial-reduction loop: !is_parallel,
start Int(0), end Int(len >= 0), body exactly one Assign
`acc = Var(acc) + Index{base, Var(iter), elem_size 8}`
(commuted sums deny -- the site rejects them too,
probe-confirmed), acc != base, base != iter, index == iter,
acc != iter (checker-stricter, packet obligation), and the
locals mirror Array(Int, len == range_len) (OperandType).
The checker builds the expected after-form itself and
compares structurally (expr_eq; intervals ignored).
Proof: wrapping-add associativity/commutativity mod 2^64,
identical element set and literal bounds, no aliasing,
single-stmt body (base immutable, no dropped effects).
Deterministic obligations: hard-deny at any policy via
admit_full_array_reduction (locals-slice admission -- the
LICM walker holds no SirFunc); on deny the ForRange is
emitted untouched; p7_admitted counts post-admission.
Residuals: none new. Pins: 2 exact p7_admitted asserts +1
in p7_integration_tests (BCE programs canonicalize after
SCEV elimination; probe-measured, explained at asserts).
Compile-time wall median 14.97s -> 15.43s (+3.1%, within
baseline warm spread).

Addendum S21 (C11 CFG branch-temp fold): the
`cfg_branch_temp_fold` stmt rule (src/trust.rs) admits
each fold of fold_cfg_block_local_branch_temps
(src/ssa_opt.rs step 3c; single call site -- design §C11's
GVN-walker per-block call no longer exists) only when the
checker re-derives it from the whole-graph witness: it
builds the expected after-graph itself (target block:
trailing Assign{tmp,val} popped, val substituted into the
Branch cond with the site's sentinel subst mirrored arm
for arm; every other block/edge/entry identical) and
compares structurally. Obligations: Branch term reading
tmp; tmp written exactly once in the block; val reads not
tmp; no prefix reads of tmp; val trap-free-pure (calls
DroppedEffect, trapping shapes DroppedTrap); F4
WindowFrame interference over the post-def window (empty
at the trailing-def shape, implemented generically).
Deterministic: hard-deny any policy via
admit_cfg_branch_temp_fold; the mutation pass is restructured
to per-fold admission (denied fold = block untouched,
neighbors unaffected; batch semantics pinned by test);
ssa_gvn_eliminations counts post-admission only.
Residuals (recorded): the site's whole-function candidate
scan (tmp uniqueness across the body) stays site-side ahead
of the gate -- the checker verifies per-fold soundness and
graph-structural equality, not the global scan; plain
sources do not reach the site (CfgGraph bodies come from
futamura supercompilation -- probe: zero folds on
gcd/collatz/if shapes at O1-O3), so site tests are
hand-built SIR through the public owner + oracle execution.
Pins: zero moves. Compile-time wall median 19.03s -> 17.98s
(within session warm spread; checker runs only on qualified
fold candidates).

## Addendum S22: cfg_block_merge (C12)

Site: `dedup_identical_cfg_blocks`, GVN-walker CfgGraph arm
(`ssa_opt.rs`), after `hoist_cfg_branch_chain_loads`, up to
4 passes. Rule `CfgBlockMerge` (whole-graph): exact
first-occurrence partition by literal (stmts, term) equality
(`Jump(self)` with distinct ids never groups) +
expected-after built by mirroring the site (representative
with fallthrough preference, entry/edge remap, retain, dense
reindex). Per-group admission; deny leaves the group, admitted
neighbours stay (pinned). 16 tests; pins zero moved; A/B
17.70s -> 17.14s median (warm-spread noise; gate fires only on
CfgGraph bodies, unreachable from plain sources per probe).
Residual C: 2 (C13, C16).

## Addendum S23: cfg_branch_load_hoist (C13)

Site: `hoist_cfg_branch_chain_loads` +
`extract_pure_cfg_load_in_cmp` (GVN-walker CfgGraph arm,
ssa_opt.rs). Rule `CfgBranchLoadHoist` (whole-graph): helper
mirrored arm-for-arm (mutated-base scan, root-skip,
else-first chain walk) + checker-built expected-after
exact equality. Trap discharge by actual form (verified in
codegen): `Index` total (unchecked VM load), `StrByteAt`
total (-1 sentinel), `SliceGet` traps (VM panic 102;
oracle 0) -> admitted only with BCE proof from dominating
guards (`idx>=0`, `idx<SliceLen(base)`, write-free span).
Plus: droppable index, window write-scan incl. conds and
expr-store scan, shared-`__cfg_ch`-slot freshness (latent
site hazard gated). Per-application admission; deny leaves
the chain, neighbours unaffected (pinned). 23 tests; pins
zero moved; A/B 16.98s -> 17.16s median (warm-spread noise;
gate fires only on CfgGraph bodies, unreachable from plain
sources per probe). Residual C: 1 (C16).

Addendum S24 (C16 len rematerialization): `LenRematerialization`
stmt rule gates owner step 3b per-candidate (slice witness from
the defining Let, frame snapshot in callee; checker mirrors the
sentinel two passes incl. CfgGraph terms into a self-built
expected-after; Q1 slice-only). Window = F4-lite no-write for
n and p0 (Call-kill Var(n)/Var(p0), all_mems) + expr-store scan
(Q2) -- strictly stronger than the site's count_slot_writes
guard (Call-mention shape site-admits / checker-denies, pinned
delta, semantics identical). StrLen total/pure. Per-candidate
deny leaves neighbours unaffected (batch semantics pinned).
21 tests (checker + site via owner + oracle); plain sources
reach step 3b (probe: admitted 1/3, callpin rej_de=1); pins
zero moved; A/B 19.67s -> 19.83s median (warm spread).
Residual C: 0 (S15 CfgGraph inlining residual unchanged).
