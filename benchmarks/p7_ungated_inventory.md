# P7 ungated-transformation inventory (hook-expansion remainder, phase 1)

Scan of `src/ssa_opt.rs`, `src/egraph.rs`, `src/superopt.rs`, `src/scev.rs`
against the checker forms in `src/trust.rs` (scalar `RewriteRule`s:
add_zero_{right,left}, sub_zero_right, mul_one_{right,left},
mul_zero_{right,left}, bitxor_self_zero, and_true_right, or_false_right,
bounds_check_elimination; statement rules: load_forwarding,
dead_store_overwrite, dead_local_store) and the hooks already landed
(mul_zero in superopt, BCE in scev, IndexAssign/scalar DSE arms and
load_forwarding interception in ssa_opt). Line numbers as of main
`d399c71`. Classes:

- **A** — checker form exists; the site only needs to emit the witness
  through `admit_rewrite`/`admit_stmt_witness`.
- **B** — an honest checker generalization (same transformation family,
  witness carries every semantic identity the site relies on) makes it
  hookable.
- **C** — no honest witness form today; the refactoring that would be
  needed is named.

## Class A — form exists, hook only

| Site | Transformation | Existing checker |
|---|---|---|
| `superopt.rs` `superopt_binary:1243`, Add arms (~1279/1283) | `x + 0 -> x`, `0 + x -> x` | `add_zero_right` / `add_zero_left` |
| `superopt.rs` `superopt_binary`, Sub arm (~1392) | `x - 0 -> x` | `sub_zero_right` |
| `superopt.rs` `superopt_binary`, Mul `k == 1` (:1483) | `x * 1 -> x`, `1 * x -> x` | `mul_one_right` / `mul_one_left` |
| `superopt.rs` `superopt_binary`, BitXor arm (~1634) | `x ^ x -> 0` (guarded `is_side_effect_free`) | `bitxor_self_zero` |

All four sit in the already-threaded `superopt_binary` (same `func_ctx`
plumbing as the mul_zero hook); the site guards are weaker than the
checkers (no operand-type proof), so under Certified these become
checker-decided — exactly the mul_zero pattern. Caveat: the bool-typed
checkers `and_true_right`/`or_false_right` do **not** match the int
sites below (class B), verified against `check_rewrite_witness`.

## Class B — honest generalization makes it hookable

| Site | Transformation | Generalization needed |
|---|---|---|
| `ssa_opt.rs:564` (`run_dse_block` FieldAssign arm, `DseKill::Other`) | adjacent `s.f = v1; s.f = v2` drops first store | `dead_store_overwrite` FieldAssign form: pair identity (`base_slot`, `offset_slots`) is carried by the stmts in the witness itself; `v1` droppable/no-call; second store's value must not read the base (first store may feed it) — `PatternMismatch`. **Coordinator priority; implemented in phase 2 of this package.** |
| `superopt.rs` BitXor arms (~1626/1630) | `x ^ 0 -> x`, `0 ^ x -> x` | kept-operand int rule `xor_zero_{right,left}` (mirror add_zero) |
| `superopt.rs` BitAnd arm (~1657) | `x & 0 -> 0` (guard `is_side_effect_free(l)`) | dropped-operand `and_zero_right` (mirror mul_zero: `droppable(l)`) |
| `superopt.rs` BitAnd arm (~1661) | `x & -1 -> x` | kept-operand `and_allones_right` (int generalization of bool `and_true_right`) |
| `superopt.rs` BitOr arm (~1727) | `x | 0 -> x` | kept-operand `or_zero_right` (int generalization of bool `or_false_right`) |
| `superopt.rs` BitAnd/BitOr arms (~1665/1731) | `x & x -> x`, `x \| x -> x` | `and_self`/`or_self`: kept operand evaluated twice -> once, require `droppable(kept)` |
| `superopt.rs` Sub arm (~1396) | `x - x -> 0` | `sub_self_zero` dropped-operand mirror of `bitxor_self_zero` |
| `superopt.rs` Mul `k == -1` (:1487) | `x * -1 -> -x` | `mul_neg_one_{right,left}` kept-operand transform |
| `superopt.rs` Div arm (~1552) | `x / 1 -> x` | `div_one_right` kept-operand |
| `superopt.rs` Rem arm (~1599) | `x % 1 -> 0`, `x % -1 -> 0` (guard `is_side_effect_free`) | `rem_one_right` dropped-operand |
| `superopt.rs` Div/Rem pow2 arms (~1560/1605) | `x / 2^k -> x >> k`, `x % 2^k -> x & (2^k-1)` for proven `x >= 0` | interval-carrying rules: witness `Binary` already carries `lhs_iv`; checker verifies `lo >= 0` + pow2 const divisor — **S8/B3 gated** (`div_pow2_shift`/`rem_pow2_mask`; F1 stamper audit in whitelist addendum) |
| `superopt.rs` Mul pow2 arm (~1542) | `x * 2^k -> x << k` | wrapping identity rule (checker recomputes `2^k` shift equality on the const) |
| `superopt.rs` cancellation arms (~1298/1400/1650) | `(a-b)+b -> a`, `(a+b)-b -> a`, `(a^b)^b -> a` (+symmetric, Lea variants) | structural-equal cancellation rules; dropped duplicate operand must be `droppable` (site guard is only `is_side_effect_free`) |
| `superopt.rs` absorption arms (~1740-1783) | `(x&y) \| (x&~y) -> x` (AndNot and BitNot forms) | absorption rule; dropped `y` evaluations droppable, structural identities re-derived |
| `superopt.rs` `superopt_expr` unary arms (~1067/1072/1077) | `-(-x) -> x`, `~(~x) -> x`, `!(!x) -> x` | involution kept-operand rules — **S8/B1 gated** (`neg_neg`/`bitnot_bitnot`/`not_not` + `const_unary_fold`) |
| `superopt.rs` `superopt_expr` Select arm (~1109) | `select(c, t, t) -> t` | dropped-condition rule: `droppable(c)` — **S8/B2 gated** (`select_same_arms`; Bool-literal form `select_const_arm`, source-unreachable) |
| `superopt.rs` const fold (:1256); `ssa_opt.rs:1393/1398` MulHi64/UMulHi64 folds | both-operands-literal evaluation | const-evaluation rules: checker recomputes the exact op (incl. `checked_div`/`checked_rem` None = no fold); MulHi64/UMulHi64 StdCall folds **S8/B5 gated** via the same `const_fold` form |
| `ssa_opt.rs:1372/1378` FatPtr scalarization | `FatPtrRawPtr(FatPtrMake(p,l)) -> p`, len projections | projection-identity rules; dropped other component droppable |
| `ssa_opt.rs:615` trailing dead-assign loop | remove `Assign{slot,val}` when slot unread later in the block | `dead_local_store` liveness variant: checker scans the **whole function** for slot reads (stronger than the site's block-local guard; SIR slots are function-scoped) + `droppable(val)` |
| `ssa_opt.rs` `prune_unread_and_collapse_stmts:1891` (unread sites ~1908/1922), `run_dce_stmts:2058` (~2075) | remove unread `Let`/`Assign` (no reads func-wide per site analysis) | same func-wide no-read checker variant as above (single-stmt window, `after == []`) |
| `ssa_opt.rs:1930` Let+Assign collapse | `Let{s,i}; Assign{s,v} -> Let{s,v}` | collapse form: witness carries both stmts + collapsed result; dropped `i` droppable, `v` must not read `s` |
| `superopt.rs:416` const-branch elimination | `If{cond=Bool} -> taken branch` | stmt rule: const condition (eliminated branch never executes — sound regardless of its effects) |
| `superopt.rs:440/459` branchless-select synthesis | if/else assign (or return) pairs -> `Select` | stmt rule requiring **both** arms `droppable` (Select evaluates both; site guard `is_side_effect_free` admits traps — the hook's adversarial axis) |
| `superopt.rs:374` self-assign elimination | `x = x` stmt removal | trivial stmt pattern rule |

## Class C — refactoring named

| Site | Transformation | Missing facility |
|---|---|---|
| `superopt.rs` LEA fusion family (Add/Sub/Mul arms, ~1309-1368, ~1440, ~1497-1542 incl. `x+x -> Lea`, `*2/*3/*4/*5/*8/*9` synth) | address-arithmetic identities | a Lea-identity checker family (scale/disp algebra over `base`/`index` exprs + droppable side operands). Doable but a new rule family, not a generalization of an existing one. **C1-gated**: `lea_identity` normalizer/checker in `src/trust.rs`, all 8 site groups hooked (audit addendum C1). |
| `superopt.rs` magic division (~1576+, `*d > 1` arms); `ssa_opt.rs:1819` `rewrite_div_to_runtime_magic` | Granlund-Montgomery multiplier synthesis | per-site witness is the wrong tool: correctness is a property of (multiplier, shift, divisor) triples — already covered by the dedicated property grid (`magic_division_property_tests`) + Phase E capsule. A witness form would need a magic-triple verifier in trust.rs. **S9/C2 gated**: F5 verifier landed in `src/trust.rs` (exact re-derivation; audit addendum S9). |
| `superopt.rs:488/569` Kernighan popcnt collapse; BMI idioms AndNot/Blsi/Blsr (~1674-1720) | loop/idiom synthesis | loop-shape + idiom pattern checkers (termination/counting semantics for popcnt). The BMI expr patterns were reclassified class-B in the class-C design rescan (pure expr patterns, not loop collapses) and **gated in S8/B4** (`andn_left`/`andn_right`, `blsi`, `blsr`); the Kernighan popcnt loop remains C3. |
| `superopt.rs:692` `try_collapse_for_range` (Gauss :715, Faulhaber :746, XOR :788), `par_reduce` collapses (:1134/:1159) | closed-form loop replacement | closed-form equivalence checker over ranges (series identities + overflow semantics). Phase E capsule is today's backstop. |
| `superopt.rs:2797` density superoptimization | search-based loop-free block replacement | route through existing `check_region_capsule` per block (admission at site) — the capsule facility exists; the site plumbing (live-in/out computation at the search site) does not. |
| `egraph.rs:1204-1216` saturation + extraction (incl. `fma_contractions` :1214) | e-graph rewrite extraction; Mul+Add -> FMA | extraction-choice certification (per-rewrite justification inside the e-graph) + float exactness analysis for FMA contraction (single-rounding divergence is the *point* — needs an exactness precondition checker). Capsule backstop applies. |
| `superopt.rs:178` callee-inline return remap | call inlining substitution | inlining facility: arg effect/trap accounting at each use site, slot remapping proof. |
| `ssa_opt.rs:1450` GVN copy-prop step 1b; `:1463` GVN available-expr step 2 | versioned scalar substitutions | dataflow-provenance facility (versions/positions are not carried by expr witnesses) — same class of work load_forwarding phase 2/3 did for stores, generalized to scalar defs. |
| `ssa_opt.rs:1505` LICM hoist, `:1584` invariant array-sum hoist, `:1624` runtime-invariant (magic divisor) hoist | loop motion | loop-invariance/preheader provenance facility + (for :1624) the magic-triple verifier above. Divider part **S9-gated** via C2 (`admit_runtime_magic`); all three parts **C9-gated** (predicate write-scan facility in `src/trust.rs`; audit addendum C9). |
| `ssa_opt.rs:1681` `canonicalize_full_array_reduction` | full-array reduction canonicalization | reduction-pattern identity checker over loop bodies. |
| `ssa_opt.rs:252` `fold_cfg_block_local_branch_temps` (inc. :346) | fold block-local branch temps into CFG branch conds | cross-block stmt-window facility (windows spanning blocks/terminators). |
| `ssa_opt.rs:984` `dedup_identical_cfg_blocks` (inc. :1076) | identical-block merging (ICF) | CFG equivalence checker (terminators + jump-target coherence, not just stmt equality). |
| `ssa_opt.rs:1193` `hoist_cfg_branch_chain_loads` (inc. :1305) | load hoisting across branch chains | CFG load-motion facility with trap-exposure analysis. |
| `ssa_opt.rs:2379` `forward_single_use_lets` (inc. :2418) | single-use let forwarding across statements | window-with-arbitrary-use-position facility: window = [Let, ..., use], interference = writes to init deps (site computes `between_writes`); closest C to B — needs the generalized windowed-stmt checker (intervening-write scan over dep slots) rather than today's adjacent forms. |

## Non-transformations noted

- `scev.rs:290` trip-count computation only annotates the SCEV env
  (interval info); the one IR-changing SCEV site (BCE) is hooked.
- `egraph.rs:1204` `egraph_skipped_by_locality` is a counter, not a rewrite.

## Already hooked (for reference)

mul_zero (superopt), bounds_check_elimination (scev), dead_store_overwrite
+ dead_local_store Assign arms and load_forwarding interception
(ssa_opt), Phase E capsule backstop (tiers). See
`benchmarks/p7_whitelist_audit.md` addendum.

## Addendum (S8): B1–B6 gated

All class-B leftovers from the class-C design rescan are now gated,
one commit per piece (rules/sites/pins: `p7_whitelist_audit.md` S8
addendum): B1 unary involutions + literal folds, B2 select collapses,
B3 div/rem pow2 (with F1 stamper audit), B4 BMI expr idioms
(reclassified from the class-C row above), B5 MulHi64/UMulHi64 folds,
B6 add reassociation in codegen prep (rescan find — previously
ungated and uncounted, not inventoried here before S8).


## Addendum (S9): C2 gated; class-C remainder recount

The magic-division class-C row above is gated (facility F5):
`check_magic_triple_signed` / `check_magic_triple_unsigned` with
`admit_magic_signed` / `admit_magic_unsigned` /
`admit_runtime_magic` in `src/trust.rs`, synthesis
single-sourced there (rules/sites/pins: `p7_whitelist_audit.md`
S9 addendum; grid 333,594 cases vs i128/u128, 0 divergences).

Class-C remainder after S9 (design §C enumeration): C1 LEA
family, C3 popcnt, C4 closed forms, C5 density, C6 egraph+FMA,
C7 inlining, C8 GVN scalar steps, C9 LICM parts (1)(2), C10
array-reduction canonicalize, C11 CFG branch-temp fold, C12
block merge, C13 branch-chain load hoist, C14 single-use let
forwarding, C16 len rematerialization -- 14 items (C9 partial;
C2 closed, C15 closed inside B3). Facilities: F5 landed with
C2; F2/F3/F4 remain unbuilt.

C9-divider unblocked: with the magic-triple verifier landed,
the C9 slice no longer waits on C2 (the divider rewrite is
admitted at gate (b); what remains is the invariance/preheader
provenance facility for parts (1)(2)). Recorded here as the
next available slice; not started pending coordinator
confirmation.

## Addendum (C9): LICM family gated; class-C remainder recount

C9 is closed in all three parts (predicate form; audit addendum
C9 in `p7_whitelist_audit.md`): (3) divisor invariance re-derived
by the checker before the divider rewrite materializes anything
(S9 frame proof at each Div unchanged); (1) invariant-Let hoist
gated on recomputed invariance + `droppable` + written-exactly-
once (closes the live zero-trip trap-introduction hole: the site
filter alone admitted trapping Div/Index inits into the
preheader); (2) ArraySum hoist gated on base-unwritten over the
preheader-to-loop span. The trust-side write-scan (nested bodies,
IndexAssign bases, expression memory writers, design call kills,
fail-closed on unaccountable forms) is the F4-lite predicate
facility; the design's While-window StmtRule witness form remains
unbuilt.

Class-C remainder after C9: C1 LEA family, C3 popcnt, C4 closed
forms, C5 density, C6 egraph+FMA, C7 inlining, C8 GVN scalar
steps, C10 array-reduction canonicalize, C11 CFG branch-temp
fold, C12 block merge, C13 branch-chain load hoist, C14
single-use let forwarding, C16 len rematerialization -- 13 items
(C9 closed; C2 closed in S9, C15 closed inside B3). Facilities:
F5 landed with C2; F4-lite predicate facility landed with C9;
F2/F3 and the full F4 witness form remain unbuilt.

## Addendum (C1): LEA family gated; class-C remainder recount

C1 is closed: the `lea_identity` coefficient-form checker
(`check_lea_identity` / `admit_lea_identity` in `src/trust.rs`)
gates all eight superopt Lea site groups (x+x, Add-Lea fusions
+ disp folds, Sub-Lea cancels/disp, Mul small-const LEA) with
hardware-exact after-encodings (scale whitelist, i64-normalized
disp obligation), int-typed atoms from the frame, and
occurrence-count obligations (audit addendum C1 in
`p7_whitelist_audit.md`; property grid 3,000 pairs vs wrapping
reference). Egraph-internal Lea synthesis remains under C6 per
the design.

Class-C remainder after C1: C3 popcnt, C4 closed forms, C5
density, C6 egraph+FMA, C7 inlining, C8 GVN scalar steps, C10
array-reduction canonicalize, C11 CFG branch-temp fold, C12
block merge, C13 branch-chain load hoist, C14 single-use let
forwarding, C16 len rematerialization -- 12 items (C1, C2, C9
closed; C15 closed inside B3). Facilities: F5 landed with C2;
F4-lite predicate facility landed with C9; the C1 normalizer is
a standalone predicate facility (no F-number claimed); F2/F3
and the full F4 witness form remain unbuilt.

## Addendum (S11): F2/F3 facilities built; class-C remainder unchanged

F2 (oracle coverage) is closed: `reference_eval::expression` now
implements Lea, the popcnt family (Popcnt/Tzcnt/Lzcnt/Bswap/Blsi/
Blsr/AndNot), Rotl/Rotr/Abs/Min/Max/Clamp, RuntimeDivMagic,
ClosedForm* and ParReduce with semantics mirrored from the capsule
oracle `trust::eval_expr` (parity grid: 32 form templates x 300
deterministic envs + dedicated edges, in `reference_eval`
`parity_tests`). RuntimeDivMagic's expression meaning is signed
division (mul/shift slots are the preheader encoding, F5's domain);
oversized ParReduce ranges refuse with EvalError::Fuel. The grid
also exposed latent debug panics in both oracles (MIN/-1 division,
i128 overflows in the closed forms), fixed identically on both
sides. Follow-up: `check_function_capsule` now reads one engine's
EvalError::Unsupported as capability asymmetry (inconclusive), not
engine disagreement -- the bytecode VM does not implement the
class-C forms yet, and the pre-F2 verdict for such programs was
inconclusive; Certified still refuses them.

F3 (expr-level capsule) is built: `check_expr_capsule(before,
after, frame)` in `src/trust.rs` gates a single-expression
replacement by sampled equivalence through `trust::eval_expr` --
32 slot envs over both exprs' free slots, equal value/stdout/
final-array-contents per case, heaps cleared per side so
allocation ordinals align, `ExprCapsuleVerdict` with the capsule
policy algebra (`admit_expr_capsule`, same p7_capsule counters).
No consumers yet: C5 (density, S13) and C6 (egraph extraction,
S14) wire it per-site later.

Facilities after S11: F2, F3, F5 built; F4-lite predicate built
(C9), full F4 witness form unbuilt. Class-C remainder unchanged
at 12 items (facilities do not close class-C items): C3 popcnt,
C4 closed forms, C5 density, C6 egraph+FMA, C7 inlining, C8 GVN
scalar steps, C10 array-reduction canonicalize, C11 CFG
branch-temp fold, C12 block merge, C13 branch-chain load hoist,
C14 single-use let forwarding, C16 len rematerialization.

## Addendum (S12): C6 stage-1 gated (egraph exit gating); remainder 11

C6 stage-1 is closed: every egraph extraction application passes
`admit_egraph_extraction` (src/egraph.rs) under `report.p7_policy`
-- identity pass-through (no capsule, no counters), FMA
contraction precondition as a hard deny at any policy (every
FloatBin Mul/Add in the pattern must carry fast_math=true;
re-derived from the expression, never the rule's claim), then the
F3 expr capsule with the standard policy algebra on the
p7_capsule counters. Legacy behavior is preserved modulo the FMA
hard deny and counter movement; Certified now keeps the original
expression when an extraction diverges on sampled cases (pinned
site-level on provably-ULP-divergent FMA constants). The frame is
empty (no program reaches the pass): Call-bearing candidates
would verdict UnsupportedForm, currently unreachable because the
saturation input gate excludes Call-containing expressions.

Stage-2 (justification chains -- per-rule proof past sampled
equivalence) is explicitly deferred, per design.

Class-C remainder after S12: C3 popcnt, C4 closed forms, C5
density, C7 inlining, C8 GVN scalar steps, C10 array-reduction
canonicalize, C11 CFG branch-temp fold, C12 block merge, C13
branch-chain load hoist, C14 single-use let forwarding, C16 len
rematerialization -- 11 items (C1, C2, C6-stage-1, C9 closed;
C15 closed inside B3; C6 stage-2 deferred). Facilities: F2, F3,
F5 built (F3 now consumed by C6 stage-1); F4-lite predicate built
(C9), full F4 witness form unbuilt.

## Addendum (S13): C5 density gated per-segment; remainder 10

C5 is closed: every density segment replacement passes
`admit_density_segment` (src/superopt.rs) at the accept point of
`density_superoptimize_segment`, under `report.p7_policy`. The
segment is a statement list, so the gate is the region capsule
(synthetic single-function witness per side: params = checker-
recomputed order-aware live-ins, live-outs = exactly the segment
defs, locals sized to frame + appended temps; 32 sampled cases,
fuel 50k; `admit_capsule` algebra on the p7_capsule counters).
Structural contract violations hard-deny at any policy with no
counter movement (live-out coverage, appended-temp freshness in
[base_local, candidate_locals), candidate writes confined to
defs U fresh temps, free reads confined to live-ins, pure-int
Let/Assign forms only). The duplicate-model fallback was not
taken. Adversarial pins: shift-semantics drift (x<<64 vs 0)
refused under Certified / recorded under Legacy, live-out drop,
temp collision, out-of-frame candidate forms, order-aware
live-in recomputation (the engine's collect_free_slots is not
trusted). Residual: VM-uncovered forms verdict inconclusive in
the dual-engine region capsule (Certified refuses) until VM
coverage lands; Legacy behavior and artifacts unchanged (full
battery green with zero pin updates; compiler_tests wall median
18.03s -> 17.97s).

Class-C remainder after S13: C3 popcnt, C4 closed forms, C7
inlining, C8 GVN scalar steps, C10 array-reduction canonicalize,
C11 CFG branch-temp fold, C12 block merge, C13 branch-chain load
hoist, C14 single-use let forwarding, C16 len rematerialization
-- 10 items (C1, C2, C5, C6-stage-1, C9 closed; C15 closed inside
B3; C6 stage-2 deferred). Facilities: F2, F3, F5 built (F3
consumed by C5/C6-stage-1); F4-lite predicate built (C9), full
F4 witness form unbuilt.

Addendum S14 (C4 closed forms — facility implemented):

The three O(1) collapse nodes (ClosedFormLinearSum,
ClosedFormSquareSum, ClosedFormXorZeroToN) are admitted only
through exact identity checkers in src/trust.rs
(check_closed_form_linear_for_range / _parreduce,
check_closed_form_square_for_range / _parreduce,
check_closed_form_xor_for_range), wired at every emission site in
src/superopt.rs (ForRange linear/square/XOR branches and the two
ParReduce arms). Each checker re-extracts the summand pattern with
its own extractor (site extractors are claims, not proof), verifies
the candidate node's coefficients/bounds against the re-derivation,
and discharges start <= end from intervals recomputed from
func.locals declarations + expression structure (node-carried
lhs_iv/rhs_iv annotations are never read — mis-stamped intervals
change nothing). The identities are the exact Z-polynomial ones
(Gauss sum with the finite parity lemma that (s+e-1)(e-s) is even;
Faulhaber sum of squares with mod-6 divisibility, sites at
s in {0,1} only; period-4 prefix-XOR table), reduced mod 2^64,
which is where wrapping loops live. Linear additionally requires
the codegen-parity domain (span and s+e-1 fit i64): the x86
codegen computes cnt and s+e-1 in wrapping i64 while the node
semantics is i128, so outside that domain emission is refused —
the one place in C4 where checker and codegen domains had to be
reconciled (probe-verified: Square/XOR codegen is exact on the
whole i64 range; Linear is exact exactly on the gated domain).
Undischarged ranges are structural hard-deny at any policy (no
admit-with-record for exact proof obligations, no ClosedForm node
emitted); the loop/ParReduce stays and
closed_form_collapses_denied (new additive SuperoptReport field,
merged in tiers.rs merge_report next to the density counters)
records the refusal. Existing collapse counters count
post-admission. Tests: tests/closed_form_tests.rs (11: discharged/
undischarged/inverted bounds, mis-stamp discipline, forged
extraction shapes, coefficient/bound forgery, parity-lemma and
identity grids, end-to-end boundary pins incl. e = i64::MAX and
the domain-gate deny near i64::MAX). Latent pre-existing bug
noted, out of C4 scope: loop_nest panics (subtract overflow) on
span-overflowing literal ranges before superopt runs. Full
battery green with zero pin updates; compiler_tests wall median
13.36s -> 14.25s steady-state (+6.7%, under the 10% escalation
threshold; part of the delta is previously-collapsed
variable-bound ParReduce loops now correctly executing as loops).

Class-C remainder after S14: C3 popcnt, C7 inlining, C8 GVN
scalar steps, C10 array-reduction canonicalize, C11 CFG
branch-temp fold, C12 block merge, C13 branch-chain load hoist,
C14 single-use let forwarding, C16 len rematerialization --
9 items (C1, C2, C4, C5, C6-stage-1, C9 closed; C15 closed inside
B3; C6 stage-2 deferred). Facilities: F2, F3, F5 built (F3
consumed by C5/C6-stage-1); F4-lite predicate built (C9), full
F4 witness form unbuilt.

Addendum S15 (C7 inlining — facility implemented; slice 0 landed
first as its own PR, #208 / merge 2414d45):

Slice 0 (prerequisite, separate PR): loop_nest software-prefetch
injection now uses a checked span (`e.checked_sub(*s)`, span >= 64
required) -- the S14-noted latent debug panic on span-overflowing
literal ranges is fixed in src/loop_nest.rs (regression in
tests/closed_form_tests.rs: panics pre-fix, clean post-fix).

C7 divergence map (the reason this took two attempts): the
`inline_expansion` facility was first wired at the superopt
inliner (src/superopt.rs inline_in_expr / inline_stmt_root), but
that site is dead -- tiers.rs invokes superopt with
prior_funcs=&[] (empty), so the superopt inliner never fires and
the checker never saw a witness from it. The live inlining site
is src/whole_prog.rs (run_whole_program_opt at O2/O3): two
registries -- expr callees (single-statement body, terminal
Return or speculatable If -> Select, cost <= 28) and block
callees (2..=6 statements, Lets qword==1 cost<=18, terminal
cost<=24) -- expanded in inline_in_stmts / inline_in_expr over
Let/Assign/Return/Expr/If-cond/IndexAssign roots. Coordinator
decision (option A): the superopt wiring stays as stage-1 (dead
path, checker shared with the kernel interpretation); the live
whole_prog site is gated. Option C (delete the superopt
inliner) was rejected.

Facility (src/trust.rs, rule inline_expansion): the checker
re-derives everything from the enclosing-statement window plus
a callee snapshot -- three interpretations (superopt kernel;
whole_prog expr; whole_prog block with sequential substitution
mirroring the site's growing slot map), generalized roots,
cost mirrors (cf_expr_cost), the speculatable-arm mirror, and
statement-target freshness. Snapshot exclusions mirror the
site registration filters exactly: shared addresses, async,
multi-qword parameters -- NOT purity (the whole_prog registries
never check is_pure; SpanView::weighted in the v09 pin is
impure-flagged and inlines at the site, so a purity condition
in the checker denies legitimate site behaviour). Substitution
is complete on the checker side (cf_subst_complete): where the
site's subst_slots_expr leaves FloatBin/Fma/RuntimeDivMagic/
ClosedForm*/ParReduce/Await untouched, the reconstructed form
diverges and the checker denies -- safe direction, pinned by
subst_incompleteness_denies_site_shape. Non-strict call
positions (Select arms, And/Or RHS spines, ...) require every
materialized prelude Let droppable (arg evaluation count is
preserved); the C7-local cf_droppable admits Div/Rem/SafeDiv
by a nonzero constant (!= -1: idiv INT_MIN/-1 overflow) since a
constant divisor cannot trap -- without it the v05 pin
(step_kernel bodies with x/10, x/16 hoisted under wrapping_add)
regressed. Variable divisors keep the DroppedTrap deny.
Structural obligations are hard-deny at any policy; counting is
post-admission only (p7_admitted via admit_inline_expansion;
whole_prog_inlined incremented only for admitted events).

Wiring (src/whole_prog.rs): both registries snapshot their
callees; inline_in_expr records WpEvents (path, snapshot,
segment range, locals_base); wp_gate_events replays events in
recording order per enclosing statement, rolling back
(caller_locals truncated to locals_base, segment discarded) on
the first deny. Residual, documented and outside S15 scope (by
coordinator confirmation): CfgGraph terms (pre_term appended
at block end) remain ungated and counted as before -- the
stage-1 precedent (cf. C6); they stay on the remainder ledger
as an unnamed residual next to C7's closure.

Tests: tests/inline_expansion_tests.rs (12): trap-arg in a
Select arm denied, effectful arg in && RHS denied, the same
args at strict positions admitted, forged prefixes (missing
Let / double evaluation) denied, callee-form forgeries
(>bounds, async+impure flags, non-Let stmts), Var-alias
param-slot clobber, block accept + forge, subst-incompleteness
pin, and site-level pins for both registries including the
acceptance reproducer add2(inc(noisy(7)), noisy(41)) printing
41,7,49 (pre-fix 7,41,49; verified both directions against
2414d45 file states). Reproducer-shape note: the mirror form
(inc in the LAST argument) is not discriminating -- codegen
pushes Call args right-to-left (emit_push_argument .rev() in
codegen_x86_64.rs) while trust::eval_expr evaluates left-to-
right; that pre-existing backend property (observed on a
guaranteed-non-inlined recursive function) is unchanged by S15
and recorded here as an observation, not a fix.

Numbers: full battery green with zero pin updates in the final
state (the v05/v06/v09 compiler_tests pins flickered during
development and were fixed by mirroring the site -- const-div
droppable, no purity condition -- not by moving pins);
compiler_tests wall median 14.67s -> 15.06s (+2.7%).

Class-C remainder after S15: C3 popcnt, C8 GVN scalar steps,
C10 array-reduction canonicalize, C11 CFG branch-temp fold,
C12 block merge, C13 branch-chain load hoist, C14 single-use
let forwarding, C16 len rematerialization -- 8 items (C1, C2,
C4, C5, C6-stage-1, C7, C9 closed; C15 closed inside B3; C6
stage-2 deferred), with the CfgGraph inlining residual above
carried explicitly (without the caveat the count is 9).
Facilities: F2, F3, F5 built; F4-lite built (C9), full F4
witness form unbuilt.

Addendum S16 (F4-lite built + C14 single-use forwarding):

F4-lite is built in src/trust.rs: `WindowFrame` (a view over a
statement slice) exposing the interference scans the windowed
checkers share -- slot writes (Let/Assign targets + ForRange
iter slots), mem-base writes (IndexAssign/FieldAssign bases +
SimdVecLoop dst), call kills -- at any nesting depth. The
load_forwarding stmt_interferes scanner is reimplemented over
WindowFrame::interferes. The extraction is mechanical:
verdicts on the corpus are unchanged (p7_witness 23 +
expansion 23 + integration 82 green; every rejected/forward
counter identical to pre-S16). One honest widening: the
full F4-lite flavour counts FieldAssign bases, SimdVecLoop dst
and ForRange iter-slot rebinds as interference where the old
scanner ignored them -- unreachable on well-typed windows (an
array base slot cannot be a struct FieldAssign base), and the
iter-slot case was a latent unsound accept. Consumers C8/C11/
C16 ride this facility next; full F4 witness form remains
unbuilt.

C14 is closed: `forward_single_use_lets` (src/ssa_opt.rs) now
gates every forward through the `single_use_forward` stmt rule
(src/trust.rs) before any mutation (deny keeps the Let; site
rollback semantics unchanged). The checker recounts the window
itself (exactly one read of the forwarded slot, in the use
stmt, nested reads and implicit slot reads included; the slot
never rewritten in the window), re-derives init deps and
checks them against F4-lite interference over the between
window (slot writes; mem-base writes against load bases; Call
kill-all when init contains loads) and against execution-order
pre-read interference inside the use stmt (an If-branch dep
write before the read denies; a read in the cond or in the
other branch admits). Init eligibility mirrors the site
(pure-scalar forwardable, no self-read) after the interference
rules, so forged load-carrying inits report DroppedEffect on
the mem/kill rules. The checker substitutes init itself
(complete cf_subst_complete) and compares structurally with
the site stmt -- forged after-shapes deny. Loop-nested uses
deny (pinned semantics: the site's nonloop substitution
refuses loopish shapes at every level; a loop-invariance proof
is never attempted). All obligations are deterministic:
hard-deny at any policy via admit_single_use_forward (counters
post-admission; the site's dce_eliminations likewise).
Tests: tests/single_use_forward_tests.rs (19: §C14 adversarial
set -- IndexAssign base-write, Call kill, loop-use pin, nested
recounts -- plus forged-witness shapes and site-level pins).
Pins: 4 exact-p7_admitted asserts in p7_integration_tests move
by +1 each (one C14 admission per program, previously counted
only in dce_eliminations; measured deltas, rejected counters
unchanged; each explained at the assert). Compile-time wall
median 16.26s -> 15.39s (within baseline run-to-run spread;
no measurable cost).

Class-C remainder after S16: C3 popcnt, C8 GVN scalar steps,
C10 array-reduction canonicalize, C11 CFG branch-temp fold,
C12 block merge, C13 branch-chain load hoist, C16 len
rematerialization -- 7 items (C1, C2, C4, C5, C6-stage-1, C7,
C9, C14 closed; C15 closed inside B3; C6 stage-2 deferred),
with the S15 CfgGraph inlining residual carried explicitly
exactly as recorded in the S15 addendum (without the caveat
the count is 8). Facilities: F2, F3, F5 built; F4-lite built
(C14 consumer landed; C8/C11/C16 next), full F4 witness form
unbuilt.

Addendum S17 (C8 GVN scalar steps gated; F4 second consumer):

Both scalar GVN steps in `rewrite_expr_gvn_mem` (src/ssa_opt.rs)
are now gated: copy-alias (1b, `Var(slot)` -> `Var(src)`) via
the `copy_alias` stmt rule and available-expression (2, key
expr -> `Var(avail)`) via `gvn_available`, admitted through
`admit_gvn_window` (src/trust.rs) -- hard deny at any policy,
all obligations deterministic. The witness is the windowed
stmt form [def, between..., use] (after = before with the use
stmt's single recorded occurrence substituted); the checker
replays it by position and never reads the site's u32 version
counters: any write to a stable slot (avail + free slots of
the key; {slot, src} for copy-alias) between def and use, or
anywhere in the use stmt, denies; for load-bearing keys
(index/buf reads inside the key) mem-base writes to the read
bases and any Call in the between window deny (kill-all), as
does a mem-base write inside the use stmt. The key's
producible shape is re-derived independently (mirror of
`value_key`: literal/Var keys and Call/effectful subexprs
deny -- the site records those on other branches or not at
all), key equality is modulo commutativity, and the replaced
occurrence is located by exhaustive single-substitution
search (occurrence identity is re-derived, never taken from
site traversal bookkeeping). Type mirrors consult
`func.locals`: copy-alias requires equal scalar types
(Int/BitInt/Bool/Enum/Float/F32); gvn_available requires the
avail slot non-Array/Struct/Str/Slice. Wiring records the
post-rewrite def statement as provenance in both tables and
consults before mutating, with the current block slice as
window, a pre-rewrite snapshot of the use stmt, and the
child-ordinal path of the occurrence; deny leaves the
expression intact and uncounted (ssa_gvn_eliminations counts
post-admission only). Fail-closed boundaries, recorded:
cross-block defs find no provenance in the current block
slice and deny (phase-3 precedent); CfgGraph terms are
rewritten with no gate context and their fires deny -- the
S15 CfgGraph inlining caveat below is unchanged and separate.
Residual carried from S16: intra-expression call ordering
inside the use stmt is not analysed (unreachable for the
scalar-stable set; a Call there matters only to
load-bearing keys). Tests: tests/gvn_scalar_tests.rs (33:
clean accepts incl. commuted use, load-bearing clean window
and call-between for scalar keys; stale-version denies
incl. If/While-hidden writes and use-stmt writes; the three
load-base kills IndexAssign/FieldAssign/Call; forged
witnesses -- after-expr mismatch, altered def, missing
occurrence, non-producible keys; type-mirror denies;
repeated dep writes deny by position replay, the synthetic
wrap-boundary case; admit counting; site-level fires and
stale-value output pins). One pre-existing unit test needed
its func_view to carry the body's locals (the checker
type-mirror now consults them). Pins: 1 exact-p7_admitted
assert in p7_integration_tests moves +1 (one S17 admission
on the straight-line load-forward program; probe-measured,
explained at the assert; rejected counters unchanged).
Compile-time wall median 16.31s -> 16.61s (+1.9%, within the
baseline run-to-run spread 15.35-16.96s; below the 10%
escalation threshold for this hot path).

Class-C remainder after S17: C3 popcnt, C10 array-reduction
canonicalize, C11 CFG branch-temp fold, C12 block merge, C13
branch-chain load hoist, C16 len rematerialization -- 6 items
(C1, C2, C4, C5, C6-stage-1, C7, C8, C9, C14 closed; C15
closed inside B3; C6 stage-2 deferred), with the S15
CfgGraph inlining residual carried explicitly exactly as
recorded in the S15 addendum (without the caveat the count
is 7). Facilities: F2, F3, F5 built; F4-lite built (C14 and
C8 consumers landed; C11/C16 next), full F4 witness form
unbuilt.

Addendum S19 (C3 Kernighan popcnt collapse gated):

The While-arm collapse in src/superopt.rs
(`try_collapse_kernighan_popcnt`) now gates through the
`kernighan_popcnt` stmt rule (src/trust.rs) via
`admit_kernighan_popcnt` -- hard deny at any policy, all
obligations deterministic. The checker re-derives the whole
loop shape itself: before = [While{cond, body}], after = the
site's exact [Assign{c, c+Popcnt(x)}, Assign{x, 0}]; cond is
`x != 0` / `0 != x` on a Var slot; body is exactly two plain
Assigns (either order -- the site is order-insensitive and
so is the checker; duplicate roles deny), one writing x in a
mirrored clear-lowest-bit form, one writing a distinct
slot c in a mirrored increment-by-one form; cond and body
subexpressions are droppable by form (Var/Int leaves through
Add/Sub/BitAnd/Ne/Lea/Blsr only -- a load or BitNot subexpr
denies DroppedTrap before form matching). One correction to
design §C3's shorthand, established by probing the live
site: the helper `is_clear_lowest_bit_of` accepts more than
the two named forms -- `Blsr(Var(x))` top-level (reachable
because superopt_expr's gated blsr rewrite processes the
body before the collapse attempt; probe: source
`x & (x - 1)` collapses with hardware_idioms=2, blsr +
collapse), the Add(x, -1) spelling of the sub1 operand, and
both BitAnd operand orders. The checker mirrors the helper
exactly, arm for arm (S15/S17 doctrine: mirror the site
registration, never a paraphrase); §C3 status note updated
accordingly. Proof obligation discharged structurally: each
iteration clears exactly one set bit, so the loop runs
popcount(x) times and ends with c increased by popcount(x)
and x = 0. On deny the While falls through untouched; the
site counters (hardware_idioms_synthesized,
loops_collapsed_o1, estimated_cycles_saved) count
post-admission only. Tests: tests/kernighan_popcnt_tests.rs
(18: full positive matrix -- 6 clear forms x 3 increment
forms x both body orders x both cond orders = 72 combos;
body-len/c==x/duplicate/non-Assign-target denies; wrong-bit
clear forms; cond forgeries; droppable denies; forged
after-shapes; admit counting; site-level edge executions
x=0, 13, -1 (64 bits), i64::MIN pattern, single high bit,
reversed body order). Zero pin moves: no existing program
with a collapsing Kernighan loop carried exact
p7_admitted/hardware-idiom pins (probe deltas are exactly
+1 admission per collapse). Compile-time wall median
15.10s -> 15.33s (+1.5%, within baseline spread
14.76-16.34s; pattern site is cold).

Class-C remainder after S19: C10 array-reduction
canonicalize, C11 CFG branch-temp fold, C12 block merge,
C13 branch-chain load hoist, C16 len rematerialization --
5 items (C1, C2, C3, C4, C5, C6-stage-1, C7, C8, C9, C14
closed; C15 closed inside B3; C6 stage-2 deferred), with
the S15 CfgGraph inlining residual carried explicitly
exactly as recorded in the S15 addendum (without the
caveat the count is 6). Facilities: F2, F3, F5 built;
F4-lite built (C14/C8 consumers; C11/C16 next), full F4
witness form unbuilt.

Addendum S20 (C10 full-array reduction canonicalization):

`canonicalize_full_array_reduction` -- note the site lives
in src/ssa_opt.rs (LICM ForRange arm), not superopt.rs as
design §C10 attributes it -- now gates through the
`full_array_reduction` stmt rule (src/trust.rs) via
`admit_full_array_reduction` (hard deny at any policy;
p7_admitted is the admission record -- the site has no
dedicated counter). The checker mirrors the site extractor
arm for arm, re-derived independently: serial loop, start
Int(0), end Int(len >= 0), body exactly one Assign
`acc = Var(acc) + Index{base, Var(iter), elem_size 8}`,
acc != base, base != iter, index slot == iter slot, and
the locals mirror (base is Array(Int, len) with declared
len == range_len; OperandType otherwise). Probe-established
form facts on live sources: the commuted sum
`acc = arr[i] + acc` is rejected by the site (LHS must be
Var(acc)) and mirrored here; `0..arr.len()` reaches the
site as a folded Int literal and canonicalizes. The
checker additionally requires acc != iter (packet
obligation; the site does not exclude that pathological
shape -- deny is the safe direction, unreachable from
well-typed source). The checker builds the expected
after-form itself (`acc = acc + ArraySum(base)`) from the
re-derived fields and compares structurally (expr_eq;
Binary interval annotations are site output, not shape).
Proof (recorded in code): wrapping i64 addition is
associative/commutative mod 2^64, so ArraySum's reduction
order equals the serial loop's; same elements within the
same literal bounds (declared array length == literal
range length -- no OOB delta); acc != base / base != iter
(no aliasing); single-Assign body (base immutable across
iterations, no dropped effects); iter read only in index
position. On deny the ForRange is emitted untouched.
Tests: tests/full_array_reduction_tests.rs (22: accepts
incl. len 0/1; aliasing/shape/header denies; locals-mirror
OperandType denies; forged-after variants; admit counting;
site O1 canonicalization + deny-shape loop pins + executions
at len 1/128/negatives. Len 0 is checker-pinned only: the
frontend requires positive array lengths). Pins: 2 exact
p7_admitted asserts +1 in p7_integration_tests (the BCE
loop programs expose the exact reduction shape after SCEV
elimination; probe-measured, explained at each assert;
rejected counters unchanged). Compile-time wall median
14.97s -> 15.43s (+3.1%, within baseline warm spread
14.63-15.86s).

Class-C remainder after S20: C11 CFG branch-temp fold, C12
block merge, C13 branch-chain load hoist, C16 len
rematerialization -- 4 items (C1, C2, C3, C4, C5,
C6-stage-1, C7, C8, C9, C10, C14 closed; C15 closed inside
B3; C6 stage-2 deferred), with the S15 CfgGraph inlining
residual carried explicitly exactly as recorded in the
S15 addendum (without the caveat the count is 5).
Facilities: F2, F3, F5 built; F4-lite built (C14/C8
consumers; C11/C16 next), full F4 witness form unbuilt.

Addendum S21 (C11 CFG branch-temp fold):

`fold_cfg_block_local_branch_temps` (src/ssa_opt.rs, owner
step 3c in run_ssa_mem_licm_dce; the per-block GVN-walker
call site named in design §C11 no longer exists -- single
call site) now gates per fold through the
`cfg_branch_temp_fold` stmt rule (src/trust.rs) via
`admit_cfg_branch_temp_fold` -- hard deny at any policy.
Witness = the whole CfgGraph stmt, one block fold per
admission. The checker builds the expected after-graph
itself (target block: pop trailing Assign{tmp, val},
substitute val into the Branch cond -- site subst mirrored
arm for arm incl. the Var(usize::MAX) sentinel -- all
other blocks/edges/entry identical) and compares
structurally. Obligations: term is Branch reading tmp;
tmp written exactly once in the block; val does not read
tmp; no prefix statement reads tmp; val trap-free-pure
(mirror of expr_is_trap_free_pure; calls deny
DroppedEffect, trapping loads/divs DroppedTrap); F4
WindowFrame interference over the post-def window
(generically implemented; empty at the site's trailing-def
shape). Corrections vs design §C11, probe-established: the
def is a trailing **Assign** in the block (not a Let; the
Let{Int/Bool} form is only the top-level candidate init),
and the site scans whole-function tmp candidates, batching
folds across all blocks of all graphs per candidate. The
mutation pass was restructured to per-fold admission (a
denied fold leaves its block untouched; admitted neighbors
are unaffected; batch semantics otherwise unchanged, pinned
by the two-block site test). The whole-function candidate
qualification (tmp never read/written outside the folds)
stays site-side ahead of the per-fold gate -- recorded
residual: the checker verifies each fold plus
graph-structural after-equality, not the global scan.
Reachability: plain sources never leave a CfgGraph in the
final body (probe across gcd/collatz/if shapes at O1-O3:
ssa_gvn_eliminations=0; CfgGraph bodies are produced by
futamura supercompilation), so site tests drive the public
owner on hand-built SIR and execute via the oracle
(both branch directions pinned). Tests:
tests/cfg_branch_temp_tests.rs (21). Zero pin moves
(existing futamura/compiler corpora unaffected -- folds
admit identically or do not fire). Compile-time wall
median 19.03s -> 17.98s (within the session warm spread
17.6-19.8s; the checker runs only on qualified fold
candidates, which plain workloads do not produce).

Class-C remainder after S21: C12 block merge, C13
branch-chain load hoist, C16 len rematerialization -- 3
items (C1, C2, C3, C4, C5, C6-stage-1, C7, C8, C9, C10,
C11, C14 closed; C15 closed inside B3; C6 stage-2
deferred), with the S15 CfgGraph inlining residual carried
explicitly exactly as recorded in the S15 addendum
(whole_prog inlining terms only -- unrelated to C11;
without the caveat the count is 4; its accounted status
is unchanged). Facilities: F2, F3, F5 built; F4-lite built
(C14/C8 consumers; C16 next), full F4 witness form unbuilt.

## Addendum S22 (C12: CFG block merge)

`cfg_block_merge` stmt rule gates `dedup_identical_cfg_blocks`
(`ssa_opt.rs` GVN-walker CfgGraph arm): before/after are the
whole CfgGraph. **Checker (`trust.rs`):** re-derives the
first-occurrence partition by literal structural equality of
(stmts, term) -- term targets are block ids, so `Jump(self)`
with different ids never group (self-loops with distinct ids
are NOT merged, exactly as the site's key behaves); builds
the expected after from the one group in the witness (site
representative preference incl. fallthrough, entry remap,
edge remap over Jump/Branch targets, retain, dense reindex)
and accepts iff after equals it exactly; entry must be
preserved or remapped exactly as the site does, everything
outside the group identical. Hard deny. **Wiring:** per-group
admission (S21 pattern): signature snapshots per pass,
witnesses built from live blocks, applied rewrite is the
site's own operations for the admitted group only; a deny
leaves that group untouched without rolling back admitted
neighbours -- the batch semantics change is pinned by site
tests (`site_batch_two_pairs_both_merge`,
`site_distinct_selfloops_not_merged`). Counters
post-admission (per-group removed summed into
`ssa_gvn_eliminations`). Up to 4 passes as before. Site
reachability on plain sources: zero (probe -- no CfgGraph in
final bodies at O1-O3; CfgGraph bodies come from futamura
supercompilation). Tests: 16 cases in
`tests/cfg_block_merge_tests.rs` (site hand-built SIR through
the owner + oracle execution; checker accepts/denies incl.
entry theft, fallthrough representative, distinct self-loops,
equal stmts with different term targets, forged partial edge
rewrites / wrong representative / stale entry / extra changed
block / two groups in one witness). Pins: zero moves. A/B
median 17.70s -> 17.14s (both medians inside the warm spread;
gate fires only on CfgGraph bodies). **Residual: 2** (C13,
C16), plus the S15 CfgGraph inlining residual unchanged.

## Addendum S23 (C13: CFG branch-chain load hoisting)

`cfg_branch_load_hoist` stmt rule gates
`hoist_cfg_branch_chain_loads` + `extract_pure_cfg_load_in_cmp`
(`ssa_opt.rs` GVN-walker CfgGraph arm, calls before the S22
block merge). **Checker (`trust.rs`):** whole-CfgGraph
witness, one hoist per admission; re-derives the extractable
load (helper mirrored arm-for-arm incl. the mutated-base
scan with slot-64 call-kill mirror), the root-skip rule and
the else-first single-pred chain walk; builds the expected
after (append `Assign{dest, load}` at the root's stmt end +
exact subexpr replacement in root/chain conds) and requires
exact equality. Obligations beyond the mirror:
droppable index expression; window write-scan (F4-lite
rules) over base+index reads covering chain statements
**and** root/chain conditions (a Call in the root cond
evaluating before the load operand would feed the original
load the post-call value) plus an explicit expr-store scan
(`ArrayLit`/`ArrayRepeat`/`StructLit` slot stores are
invisible to the F4-lite scan -- checker strengthening);
destination freshness for the site's shared `__cfg_ch` slot
(later hoist overwriting it while earlier `Var(dest)` reads
stay reachable without reset denies -- a latent site hazard
recorded here). **Trap exposure (core):** form totality
verified in codegen -- `Index` is an unchecked load (never
traps; oracle OOB reads 0), `StrByteAt` returns the -1
sentinel OOB in both VM and oracle; `SliceGet` **traps** in
the VM (panic 102; oracle returns 0 -- pre-existing
divergence, gate judges by VM behavior) and is admitted
only with a BCE in-bounds proof re-derived from dominating
guard edges in the witness (`idx >= 0` via guard or literal
interval, `idx < SliceLen(base)` via guard, no writes to
read slots between guard and root; annotations never
trusted). Note vs. design text: the helper accepts
`Index`/`StrByteAt`/`SliceGet` (no `SafeGetOr` reaches it);
totality judged per actual form. **Wiring:** per-application
admission (S21/S22 pattern); deny leaves the chain
untouched, admitted neighbours unaffected (batch semantics
change pinned by `site_batch_strbyte_accepts_slicegget_denies`);
counters post-admission. Reachability on plain sources:
zero (probe: strbyte chain / regex DFA / array chain at
O1-O3 leave no CfgGraph in final bodies, `gvn_elim=0`), so
site tests are hand-built SIR through the owner + oracle
(dense block ids == positions -- oracle dispatches
positionally; `Let`-init `ArrayLit` / `SliceFromArray`
materialize array/slice bases). Tests: 23 cases in
`tests/cfg_load_hoist_tests.rs` (checker accepts/denies incl.
OOB-unproven SliceGet, partial guards, store-between-guards,
cond-Call, forged insert/substitution/root-skip, freshness;
site: StrByteAt/Index chains hoist + oracle, guarded
SliceGet hoists + oracle on matched and skipping paths,
unguarded SliceGet denied with original semantics pinned by
output). Pins: zero moves. A/B median 16.98s -> 17.16s
(warm spread; gate fires only on CfgGraph bodies).
**Residual: 1** (C16), plus the S15 CfgGraph inlining
residual unchanged.

## Addendum S24 (C16: len(text) rematerialization)

`len_rematerialization` stmt rule gates owner step 3b in
`run_ssa_mem_licm_dce` (len-of-str-param rematerialization:
reads of the `Let{n = StrLen[Var(p0)]}` slot are replaced
by fresh `StrLen[Var(p0)]` computations, Let kept). Witness
= body slice from the defining Let; frame snapshot in
`callee` (S15 pattern: precondition
`params.first() == (_, Str, p0)`, `n != p0`). The checker
mirrors the site's two passes (exact-subexpr sentinel
marking on top exprs, then sentinel subst incl. nested
If/While/ForRange/Switch bodies and CfgGraph block stmts +
Branch conds + Return terms; Let kept) into a self-built
expected-after and compares structurally; reads before the
Let are outside the slice (Q1 -- judged on the slice only).
Window obligations per Q2 (F4-lite): neither n nor p0
written in the window (direct Let/Assign, Call-kill by
mention of Var(n)/Var(p0), `all_mems`, mem-based writes)
plus an explicit expr-store scan (`ArrayLit`/`ArrayRepeat`
slot stores invisible to both F4-lite and the site guard).
This is strictly stronger than the site guard
(`count_slot_writes` is 0/1 membership in the scalars set:
blind to Call mentions and mem/expr stores) -- the
Call-between-Let-and-use shape the site admits is
checker-denied, pinned as a behavioral delta with
identical semantics. `StrLen` is total/pure (oracle:
unknown handle -> 0; VM: length field of the fat pointer),
so no trap obligation. **Wiring:** per-candidate admission
on the live slice; deny leaves the candidate untouched,
admitted neighbours unaffected (batch semantics pinned by
`site_batch_first_denied_second_admits`); counters
post-admission (step 3b counted nothing before). The site
IS reachable from plain sources (probe: repeated
`len(text)` at O1/O2), so site tests drive the public owner
on hand-built SIR + oracle execution, and the full
pipeline fires (probe: plain admitted 1/3 at O1/O2;
callpin rej_de=1). Tests: 21 cases in
`tests/len_rematerialization_tests.rs` (checker
accepts/denies; site naive + Call-deny pin + batch pin +
p0-written guard pin with executions). Pins: zero moves
(p7 exact asserts unmoved by probe+test runs). A/B median
19.67s -> 19.83s (warm spread). **Residual: 0** -- class C
proper closed (C1-C16; C6 stage-2 deferred), with the S15
CfgGraph inlining residual carried explicitly exactly as
recorded in the S15 addendum (without the caveat the
count is 0 as well -- the S15 residual is separate class-B
accounting, unchanged here).
