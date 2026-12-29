# P7 class C facility design (design-only package, base main `a74a89f`)

Rescan of `src/superopt.rs`, `src/egraph.rs`, `src/scev.rs`, `src/ssa_opt.rs`
and `src/codegen_x86_64.rs` / `codegen_aarch64.rs` / `codegen_riscv64.rs` /
`lir_x86_64.rs` against the post-phase-2 gated baseline (PR #181 merged:
S1–S7 + pre-existing mul_zero/BCE/DSE/load_forwarding hooks + Phase E
capsule backstop). Line numbers as of `a74a89f`. src is untouched by this
package; every item below names sites, the missing piece, a recommended
design, adversarial risk, and an implementation estimate in hours
(impl + checker pins + pipeline adversarial; checker-only slices exclude
facility build-out, called out separately).

## Gated baseline (for reference)

- `RewriteRule` (31): S1 add/sub-zero, mul-one, bitxor-self; S2 xor/or-zero,
  and-allones, div-one, mul-neg-one, mul-pow2-shift; S3 and-zero/self,
  or-self, sub-self, rem-one, rem-neg-one (frame proof); S4 cancellations
  ×5 + or-absorption; S5 const-fold (re-evaluated); S7 fatptr-projection;
  pre-existing mul-zero ×2, and/or-bool, bounds-check-elimination.
- `StmtRule` (8): load-forwarding, dead-store-overwrite (IndexAssign +
  FieldAssign), dead-local-store, S6 self-assign/const-branch/
  branchless-select, S7 let-assign-collapse/dead-unread-store.
- Phase E (`tiers.rs:562-576`, O3 only): whole-function translation
  capsule pre-vs-post via the `trust.rs` evaluator (supports Lea, Popcnt,
  ClosedForm*, RuntimeDivMagic, ParReduce) over generated inputs. Sampled
  equivalence, not per-site proof; `Inconclusive` is a hard error only
  under Certified. O1/O2 have no net.

## Cross-cutting facilities (build once, reuse)

### F1. Interval-annotation trust boundary

Several admissible proofs (BCE, S3 rem-neg-one, proposed B3) read
`Interval` annotations stamped on SIR (`lhs_iv`, slot `Type::Int(Interval)`).
Annotations originate in (a) frontend refined types, (b) `scev.rs` env
propagation (trip counts → AddRec intervals, `scev.rs:289-300`), (c)
`finalize_scalar_codegen_prep` nonneg stamping (`ssa_opt.rs:2965,2995,3185`).
The checkers are only as sound as the stampers. Today every stamper is
internal analysis; a stamper bug becomes a checker-approved miscompile.
Design: keep the discipline (checkers re-derive from the annotation as
*data*, never from the site's claim) and treat stamper soundness as a
named proof obligation in each consuming slice (B3, C9). No new facility;
per-slice adversarial must include a mis-stamped-interval case.
Cost: 0 (discipline) + per-slice tests.

### F2. Oracle coverage split (`reference_eval` vs `trust::eval_expr`)

`reference_eval::expression` has **no** arms for `Lea`, `Popcnt`, `Tzcnt`,
`Lzcnt`, `Bswap`, `Blsi`, `Blsr`, `AndNot`, `RuntimeDivMagic`,
`ClosedForm*`, `ParReduce` (grep `Lea` = 0 hits); `trust::eval_expr`
(the capsule oracle, `trust.rs:472-586,1026`) implements all of them.
Consequences: (1) Phase E works, (2) any future checker wanting
eval-based proof for class-C forms must either use `trust::eval_expr`
semantics (pattern proofs preferred anyway) or extend `reference_eval`.
Design: close the `reference_eval` gaps for the forms it lacks
(small, mechanical: popcnt family via `i64::count_ones` etc., Lea as
wrapping arith, RuntimeDivMagic via stored mul/shift slots — note
RuntimeDivMagic eval needs the preheader slots populated, which the
env carries) so both oracles cover the same SIR; pin with a parity test
over a form corpus. Est. **6–8 h**. Recommended as part of the first
class-C slice touching these forms (C1 or C3), not standalone.

### F3. Expr-level capsule (sampled expr equivalence)

Region capsules (`check_region_capsule`) are stmt-list shaped. Density
(C5) and egraph extraction (C6) replace single expressions/segments where
a pattern rule is infeasible; gate them with a sampled equivalence:
`check_expr_capsule(before, after, frame)`: generate ≤k slot envs for the
free slots of both exprs (reuse capsule case generation + fuel), evaluate
both via `trust::eval_expr`, require equal values/observations/trap
behavior on every case; `Inconclusive` on unsupported/fuel (deny under
Certified, record under Legacy — same policy algebra as capsules).
Trust level = Phase E, but local and per-site at all tiers.
Est. **8–10 h** (facility) + 2–4 h per consuming slice (plumbing).
Recommended before C5/C6.

### F4. Generalized windowed-stmt facility (provenance + interference)

`load_forwarding` phase 2/3 proved the pattern: window `[i..j]` + checker
replays a small abstract state (versions, writes, mem mutations) over the
window. C8 (GVN), C11 (CFG temps), C14 (single-use forwarding), C16 (len
rematerialization) all need the same shape with different predicates.
Design: extract the load-forwarding interference walkers
(`collect_mutations`-style: slot writes, IndexAssign/FieldAssign base
writes, Call kills) into trust.rs helpers + a `WindowFrame` view
(frame body slice); each consumer adds its own predicate.
Est. **8–10 h** to generalize + 3–5 h per consumer. Recommended before
C14, then C8/C11/C16.

**Status (S16 implemented, F4-lite):** `WindowFrame` built in
trust.rs (slot writes incl. ForRange iter slots, mem-base writes
incl. FieldAssign bases + SimdVecLoop dst, call kills);
load_forwarding's stmt_interferes reimplemented over it,
verdict-identical on the corpus. First consumer: C14. C8/C11/C16
follow; full F4 witness form unbuilt.

### F5. Magic-triple verifier

See C2. Est. inside C2.

## Class B leftovers found by rescan (cheap; not class C, listed for completeness)

These were class B in the phase-1 inventory but are **not** in S1–S7.
Recommendation: one pre-slice (S8) before class C proper.

### B1. Unary involutions + unary literal folds — `superopt.rs:1115-1131`

Sites: `-(-x)->x` (1117), `~(~x)->x` (1122), `!(!x)->x` (1127), plus
literal folds `-(Int)`, `~(Int)`, `!(Bool)` (1115/1120/1125, uncounted).
Counters increment ungated today.
Missing: checker variants only (`neg_neg`, `bitnot_bitnot`, `not_not`,
`const_unary_fold` — extend S5 re-evaluation to Unary). Kept-operand
discipline: operand evaluated once both sides; int/bool-typed via frame.
Adversarial: `!(!b)` on int-typed operand (type confusion), `-(MIN)`
literal fold = wrapping MIN (checker recomputes `wrapping_neg` — same
value, fine). Est. **3–4 h**.

### B2. Select collapses — `superopt.rs:1154-1160`

Sites: `select(Bool(b),t,e)->taken` (1154, uncounted, drops other arm —
never evaluated under lazy Select semantics, but codegen-lowering of
Select may not be lazy on all targets; admitting it as a rule forces the
question) and `select(c,t,t)->t` gated only by `is_side_effect_free(c)`
(1159).
Missing: `select_const_arm` (cond literal + after == taken arm) and
`select_same_arms` (droppable(c); arms structurally equal). Adversarial:
trapping cond dropped (`10/x` cond) — checker droppable denies;
non-lazy codegen evaluating dropped arm — killed by literal-cond form
(arm still dropped at SIR level before codegen, identical exposure to
B2's existing behavior, now recorded). Est. **3 h**.

### B3. Div/Rem pow2 strength reduction — `superopt.rs:1826` (Shr), `:1878` (mask)

Guards: literal pow2 divisor + `lhs_iv.lo >= 0` trusted from annotation.
Missing: interval rules `div_pow2_shift` / `rem_pow2_mask`: checker
re-derives from `before`: divisor literal pow2, `lhs_iv.lo >= 0`
(F1 obligation), after == exact Shr/BitAnd form. Kept-once, no eval
drop.
Adversarial (the point of the slice): mis-stamped nonneg interval on a
value that goes negative ⇒ `(-7)/2 = -3` vs `(-7)>>1 = -4`;
`(-7)%2 = -1` vs `(-7)&1 = 1` — silent divergence. Certificate: the
stampers named in F1 must be re-audited in-slice; add a pipeline test
with a wrapped-negative dividend proving the checker still admits only
via the interval (and a checker pin with `lo < 0` denying).
Est. **4–5 h**.

### B4. BMI idioms — `superopt.rs:2066,2074` (andn), `:2084` (blsi), `:2100,2112` (blsr)

Inventory lumped these with the popcnt *loop*; rescan reclassifies:
pure expr patterns. `andn`: `(~a)&b -> AndNot(a,b)` kept-both-exact.
`blsi`/`blsr`: `x & (-x)`, `x & (x-1)` (Sub and Lea-disp forms) — x
evaluated twice → once: checker requires `droppable(x)` + int-typed
pattern re-derivation. `trust::eval_expr` already defines the semantics
(`trust.rs:484-496`). Adversarial: trapping x double-eval collapse
(deny), overlapping not-patterns (`(~a) & (~b)` ambiguity — match order
in checker mirrors site: outer BitNot on either side).
Est. **3–4 h**.

### B5. MulHi64/UMulHi64 literal folds — `ssa_opt.rs:1447,1452`

Inside `rewrite_expr_gvn_mem`; ungated literals via i128 math.
Missing: extend S5 `const_fold` to `StdCall{MulHi64|UMulHi64,[Int,Int]}`
checker form (recompute hi64). Est. **2–3 h**.

### B6. Add reassociation in codegen prep — `ssa_opt.rs:3093` (`try_reassociate_acc_add`), called from `prep_stmts:3185` via `finalize_scalar_codegen_prep:2965`

`(acc+a)+b -> acc+(a+b)` flattening for in-place-add codegen; exact under
wrapping (2's-complement associativity). Ungated, uncounted.
Missing: pattern rule `add_reassociate_right` (kept-once per operand;
checker verifies the flattened shape + int-typed acc slot).
Adversarial: reassociation across a non-Add node or slot-aliasing
(acc written by a,b subexprs — checker requires a,b not reading/writing
acc slot: read-scan over a∪b). Est. **3 h**.

B-leftover total: **18–24 h** as slice S8.

## Class C items

### C1. LEA fusion family

Sites (`superopt.rs`, all ungated): `x+x -> Lea(base=x,index=x,1,0)` (1392);
Add-Lea fusions incl. disp folds (1438, 1447, 1463, 1483, 1495);
Sub-Lea cancels `(base+index)-index->base`, `-base->index` (1598, 1602);
Sub-Lea disp (1609); Mul small-const LEA `*2/*3/*4/*5/*8/*9` (1714–1759).
Egraph also synthesizes Lea nodes internally (`egraph.rs` saturate rules)
— covered under C6 extraction, not here.
Missing: a Lea-identity checker family. Semantics: `Lea{base,index,scale,
disp}` = wrapping `(base?0) + index*scale + disp`, `scale∈{1,2,4,8}`,
`disp:i32`. Every site is a wrapping-linear identity.
Design (recommended): one rule `lea_identity` whose checker normalizes
both sides into coefficient form over structural atoms (subexprs as
atoms, `expr_eq` identity): `(const, Σ coeff_i·atom_i)` with coeff in ℤ;
requires: equal normal forms mod 2^64 (coefficients compared as i64
wrapping values), after is exactly the site's Lea encoding (scale set,
disp fits i32 — re-derive the site's `i32::try_from` check), and every
atom whose evaluation count *decreases* (Sub-Lea cancels; Mul `*3` keeps
count 2=2, `*2` 1=1, fusions 1=1) is `droppable`. Atoms need int-typed
proof for coefficient arithmetic (frame, same `int_typed`).
Alternative considered: 8 per-shape pattern rules — more YAML, same
proofs; normalizer is less code and auditable in one place.
Adversarial: disp overflow past i32 (site checks Add-folds; checker
re-derives for all forms — a site bug there is exactly what the gate
catches); scale-3-shaped encodings that hardware can't do (checker
whitelists scale); duplicated trapping atom in `x+x` (count preserved —
safe by construction, pin it); non-int atom (float bits reinterpreted —
`int_typed` denies).
Est. **12–16 h** (normalizer + 8 site hooks + pins). Slice S9.

### C2. Magic division (signed const, unsigned const, runtime divisor)

Sites: superopt note-counters (`:1840` Div, `:1892` Rem — decision only);
synthesis `magic_signed_i64:2482`, `magic_unsigned_i64:2541` (superopt.rs);
const-template materialization `codegen_x86_64.rs:5586-5589` (unsigned),
`:5658` (signed); runtime path `ssa_opt.rs:1872 rewrite_div_to_runtime_magic`
(guard: divisor `Var(d_slot)`, `lhs_iv.lo>=0` — unsigned-only), preheader
computation LICM `ssa_opt.rs:1642-1685`, emission guards
`codegen_x86_64.rs:2326-2347`.
Missing: magic-triple verifier (F5). Correctness is a property of
`(d, M, l, add)` — a per-site expr witness comparing Div→magic-sequence
exprs can't exist: the lowered form is template/register-level, not SIR.
Design (recommended): move synthesis math into `trust.rs` as the single
source (`superopt`/`codegen` call it), and add `check_magic_triple(d, M,
l, add, signedness) -> bool` proving the Granlund–Montgomery sufficient
conditions inline (parameter ranges + correction-term conditions per
the standard algorithm — a finite arithmetic check, no search). Gate
points: (a) superopt note site becomes an admission (deny ⇒ no counter,
no template flag under Certified — requires threading an "admitted
magic" bit into codegen template choice: the one plumbing wrinkle);
(b) runtime-divisor rewrite site admits per (divisor slot interval ≥1,
dividend ≥0) frames; (c) codegen template asserts the verifier on its
constants in debug/test builds (checker-level pin over all d in a grid —
the existing `magic_division_property_tests` grid logic moves into the
checker test). Fallback simpler option: exhaustive-interval proof —
infeasible over i64 range; rejected.
Adversarial: off-by-one quotient for specific d (the classic failure —
caught by constraint proof, and today by property grid + Phase E
sampling at O3 only); signed path losing the `MIN/-1 → Overflow` trap
(template must preserve trap — verifier precondition includes the
overflow case analysis for signed division; runtime path is unsigned-
only by `lo>=1 ∧ lhs>=0` guards, checker re-derives both).
Est. **14–18 h** (verifier math 6–8, single-sourcing + plumbing 6–10).
Slice S10. Highest silent-corruption risk in class C; mitigations today:
property grid (tests) + Phase E at O3.

### C3. Kernighan popcnt loop collapse

Sites: dispatch `superopt.rs:539` (While arm), pattern
`try_collapse_kernighan_popcnt:619`, helpers `:676` (clear-lowest-bit),
`:718` (increment-by-one). Output is exactly
`[Assign{c, c+Popcnt(x)}, Assign{x, 0}]` (665-675).
Missing: loop-shape stmt checker. Design: `kernighan_popcnt` StmtRule;
before = `[While{cond, body}]`, after = the two assigns. Checker
re-derives: cond is `x != 0`/`0 != x` on Var slot; body is exactly two
Assigns (either order — site is order-insensitive, checker too): one
writes x with clear-lowest-bit form (`x & (x-1)` Binary or Lea disp −1
form — same two forms the helper accepts), one writes `c ≠ x` with
increment form (`c+1` Binary or Lea). Proof: popcnt semantics — loop
clears one set bit per iteration (x strictly decreases in popcount,
terminates), count increments equal bits set in initial x; final x=0.
All subexprs are Var/Int/arith (droppable by form). Frame obligations:
none beyond the window (While stmt is self-contained).
Adversarial: body with a third effect stmt (checker requires len==2);
count slot == x slot (site excludes; checker re-requires); clear-form
variants that clear a different bit (helper's exact forms only);
x aliased by c through memory (slots are SSA-ish locals, no aliasing —
checker requires both targets be plain Var slots in frame).
Est. **6–8 h**. Slice S11.

**Status (S19 implemented):** gated as designed, with one
correction established by probing the live site: the helper
accepts `Blsr(Var(x))` top-level and the `Add(x, -1)` sub1
spelling in addition to the two forms named above (the
gated blsr expr rewrite runs on the body before the collapse
attempt, so `Blsr` is the form a source `x & (x - 1)` loop
arrives in; probe-confirmed). The checker mirrors the
helper arm-for-arm, including both BitAnd operand orders.
See the S19 addenda in p7_ungated_inventory.md /
p7_whitelist_audit.md; tests in
tests/kernighan_popcnt_tests.rs (18, incl. the 72-combo
positive matrix and edge executions 0 / -1 / i64::MIN).

### C4. Closed-form loop collapses (Gauss / Faulhaber / XOR / ParReduce)

Sites: `try_collapse_for_range:742` dispatched at `:567` — linear
(Gauss-sum, counter :765), square (Faulhaber, :796), XOR mod-4 (:838);
ParReduce arm in `superopt_expr` — linear (:1184), square (:1209).
Output nodes `ClosedFormLinearSum/SquareSum/XorZeroToN` (semantics
defined in `trust::eval_expr:547-585`; codegen computes them — notes
claim 128-bit intermediates).
Missing: closed-form equivalence checker over ranges with overflow
semantics. Design (recommended): identity checker per form.
- Linear: `Σ_{i=s}^{e-1}(a·i+b) = a·(s+e-1)(e-s)/2 + b·(e-s)` as ℤ-polynomial
  identity (checker normalizes both sides as polynomials in s,e — small
  fixed forms, hardcode the identity and verify coefficient equality);
  parity lemma `(s+e-1)(e-s)` even in ℤ (case split on parity — finite);
  reduction mod 2^64 both sides (wrapping loop ≡ ℤ sum mod 2^64).
- Square: `Σi² = (e-1)e(2e-1)/6 − (s-1)s(2s-1)/6` (s∈{0,1} at site —
  simplify), divisibility by 6 in ℤ (finite mod-6 case split).
- XOR: `xor(0..e)` period-4 table (finite case split on e mod 4 +
  s∈{0,1}); checker verifies the ClosedForm node's own branch form
  matches the table.
- **Empty/negative ranges**: loop with `s>=e` sums 0; polynomial forms
  give 0 only if `(e-s)` term behaves — negative counts break it.
  Checker requires `s<=e` discharged from start/end intervals
  (annotation, F1) or literal bounds; site today does not prove this
  for ParReduce (s,e arbitrary exprs) — **latent gap the slice closes**.
Adversarial: 128-bit intermediate vs wrapping truncation mismatch
between codegen and `trust::eval_expr` definitions (freeze: checker
defines the node semantics; codegen must match — add a parity pin);
negative-range divergence (above); `a*i+b` extraction accepting
non-linear terms (checker re-derives `extract_linear_in_var` shape
independently — do not reuse the site's extractor as proof).
Est. **10–14 h**. Slice S12.

### C5. Density superoptimization

Sites: invocation `superopt.rs:22` (first pass in
`superoptimize_function`), engine `:2597-3318` (`DenseCtx`, `dv_dag`,
canonical forms, `binop_fold:2849`), segment gate `:3123` (≤`DENSE_MAX_SEGMENT`
straight-line Let/Assign stmts, single-def slots, `is_pure_int_arith_expr`
— ops {Add,Sub,Mul,BitAnd,BitOr,BitXor,Shl,Shr} + Neg/Not/BitNot, no
Div/Rem), body split `:3260/:3275`, temp locals appended at `:23`.
Missing: per-segment admission at the site. The internal canonical-form
model is sound-by-construction *if* the model mirrors SIR semantics
(shifts mask &63 both sides — verified consistent at `:2849` vs
reference eval); the gate's job is to catch model/codegen divergence.
Design (recommended): F3 expr/region capsule per replaced segment —
before = segment stmts, after = replacement stmts; live-ins from
`collect_free_slots` (exists, `:2788`), live-outs = segment defs;
capsule frame = func view extended with appended locals. Fallback if
capsule plumbing stalls: re-derive equivalence by evaluating the density
model's canonical forms in the checker (duplicate model — rejected:
two implementations, same divergence risk as trusting the site).
Adversarial: model shift-semantics drift; segment replacing a slot def
read by later stmts outside segment (live-out set must be exactly the
segment's defs — checker recomputes); appended-local slot collision with
frame (checker verifies fresh slots > frame len at admission point).
Est. **10–16 h** (incl. F3 dependency). Slice S13.

### C6. E-graph saturation + extraction (incl. FMA contraction)

Sites: `saturate_bounded:352-830` (rule library: const-fold/algebraic
identities, LEA synthesis rules, `0-x`, absorption, `x<<{1,2,3}->LEA`,
AndNot normalization…), extraction `extract_best:868`, application
`opt_expr:1180`, unconditional `*e = candidate` at `:1211`; FMA counted
`:1213-1215`; caller `tiers.rs:643`. Zero `admit_` refs in egraph.rs.
Missing: extraction-choice certification.
Design (recommended, two stages): (1) F3 sampled expr capsule per
applied extraction (before/after the whole expr; free slots = expr vars;
all tiers) + FMA precondition checker: contraction admitted only if
every FloatBin/Mul node in the contracted pattern carries
`fast_math=true` (field exists on `FloatBin`) — single-rounding
divergence is otherwise a silent ULP change. (2) Later hardening:
justification chains (each union records rule id; checker replays a
mini congruence proof) — est. 30 h+, deferred; sampled capsule shares
F3 with C5 so stage 1 is cheap once F3 exists.
Adversarial: unsound rule in the library (single bad union poisons any
extraction through its class — capsule catches on samples, incl. edge
values via existing case generation); FMA rounding divergence on
fast_math=false code (precondition denies); extraction replacing a
trap-bearing expr with a pure one (capsule compares trap outcomes —
eval-based, mirrors Phase E).
Est. stage 1: **9–13 h** (F3 shared). Slice S14.

### C7. Pure-call inlining

Sites: `superoptimize_function:20` → `inline_pure_calls:50`,
`inline_in_expr:121`, kernel gate `is_inlineable_kernel:36` (pure, ≤8
stmts, Lets then Return), slot remap `:238`; arg materialization into
hoisted Lets at `:141-155` (Var args aliased directly to caller slots).
Missing: inlining facility — eval-position proof. The transformation:
`stmt[Call(args)]` ⇒ `[Let t_i = arg_i]* [Let callee_loc = …]* stmt[Call→substituted]`.
Design: `inline_expansion` StmtRule over enclosing-stmt windows
(before = enclosing stmt with Call; after = hoisted prefix + substituted
stmt). Checker obligations: callee shape re-derived (pure frame, stmt
kinds, ≤8); each non-Var arg: evaluated exactly once (site materializes
— checker sees the Let) **and** at a position that dominates all uses —
hoisting above lazy contexts (Select arms, `&&`/`||` RHS, If bodies
inside exprs?) is the hazard: checker requires every arg `droppable`
unless the Call sits in a strict position (top-level operand of the
stmt's root expr / Assign / Return / Let init) — position analysis over
the enclosing stmt, small. Var-arg alias path: checker requires callee
Lets never target param slots (recomputed from prefix). Effectful args
(Call/Index-with-side-effect): droppable denies — today's site moves
them unconditionally (**latent**: spurious trap/effect reorder under
non-strict position; Verdict: real, narrow).
Est. **8–12 h**. Slice S15.

**Status (S15 implemented):** the superopt site above turned out
dead (tiers.rs passes prior_funcs=&[]); the live site is
whole_prog.rs (expr/block registries). Implemented per
coordinator decision A: superopt wiring kept as stage-1,
whole_prog gated via snapshot registries + events/rollback;
checker mirrors site registration filters exactly (purity not
checked); CfgGraph terms remain an ungated documented residual.
See the S15 addenda in p7_ungated_inventory.md /
p7_whitelist_audit.md.

### C8. GVN scalar steps (copy-alias 1b, available-expr 2)

Sites: `ssa_opt.rs:1508` (copy_alias → `Var(src)`), `:1524`
(gvn_available → `Var(avail_slot)`), version tables in `SsaMemState`
(`:44` gvn_available; ver/copy_alias), recorded at `:793/:826`.
Missing: dataflow-provenance facility (F4). Expr witnesses can't carry
versions/positions. Design: windowed stmt witness — window = stmts from
the avail def to the use stmt (site operates block-locally in
`run_gvn_memssa_block:717`); checker replays: def exists with
structurally equal expr, version of avail slot + every free slot of the
expr unchanged across the window (no writes; for load-bearing exprs —
value keys can include Index loads — no mem writes to the read bases:
IndexAssign/FieldAssign/Call kills, same interference scan as
load_forwarding), use is the recorded stmt. This is load_forwarding's
checker generalized from stores to scalar defs.
Adversarial: stale version after slot rewrite (checker replay denies);
dep-slot write hidden in nested If/While body inside window (walker
recurses with kill semantics — loop bodies = kills); version counter
wrap (u32 — checker uses position-based version simulation, immune).
Est. **12–18 h** (incl. F4 share). Slice S16.

**Status (S17 implemented):** both steps gated as
`copy_alias`/`gvn_available` windowed stmt rules over the
F4-lite `WindowFrame` (second consumer, after C14): window
[def, between..., use] with post-rewrite def provenance
recorded at the site; checker replays by position (stable-slot
writes between/in the use stmt deny; load-bearing keys also
deny on mem-base writes to read bases and Call kill-all in
the between window), re-derives the producible key shape
independently, locates the occurrence by exhaustive
single-substitution search, hard-deny at any policy via
`admit_gvn_window`. Cross-block defs and CfgGraph terms deny
fail-closed (no gate context). See the S17 addenda in
p7_ungated_inventory.md / p7_whitelist_audit.md; tests in
tests/gvn_scalar_tests.rs (33).

### C9. LICM family

Sites: `run_licm_and_runtime_hoist:1537`; (1) invariant Let hoist
(counter :1570), (2) invariant ArraySum hoist (`:1619-1637`, replaces
in-loop `ArraySum` StdCall rhs with preheader slot), (3) runtime
divider preheader (`:1642-1685`, counter :1677) feeding
`rewrite_div_to_runtime_magic:1872`.
Missing: loop-invariance/preheader provenance facility.
Design: While-window StmtRule (before = While stmt with hoisted init
inside; after = init stmt before While + While without it). Checker:
init reads ⊆ slots never written in body (recompute writes incl.
nested stmts, IndexAssign bases, call kills); init `droppable`
(zero-trip loop must not gain a trap — today the site relies on
`expr_is_loop_invariant:2557`; whether it also requires trap-freedom
must be verified in-slice, checker requires droppable regardless);
slot written exactly once in body (the hoisted Let) — for (2): the
ArraySum call is pure-read over a base slot never written in loop or
preheader-to-loop span. (3) couples to C2's verifier (preheader
mul/shift computation admitted only under magic-triple proof at the
divisor's interval; `lhs>=0` frames re-derived).
Adversarial: zero-trip trap introduction (droppable denies); invariant
misread through aliasing write (`arr[i]=…` where arr is the ArraySum
base — interference scan); loop-carried slot read as invariant
(write-set recomputation denies).
Est. (1)+(2) **8–12 h**; (3) rides C2 (+3–4 h). Slice S17.

### C10. Full-array reduction canonicalization

Site: `canonicalize_full_array_reduction:1734` (pattern: `for i in 0..len
{ acc += arr[i] }`, literal len, elem_size 8, single Assign body) →
reduction stmt.
Missing: reduction-pattern checker. Design: whole-loop StmtRule —
checker pattern-matches the loop exactly (start `Int(0)`, end `Int(len≥0)`,
iter slot only in index, body single `acc = acc + Index{base, Var(iter), 8}`,
acc slot ≠ base slot, base not written in body (trivially, single stmt)),
after == site's canonical form. Proof: sequential wrapping-add is
associative/commutative mod 2^64 so reduction order irrelevant; same
elements read in same bounds (literal len — no OOB delta).
Adversarial: acc aliasing base (checker distinctness); elem_size ≠ 8
form confusion; end literal changed by phi-like slot (literal required).
Est. **5–7 h**. Slice S18.

**Status (S20 implemented):** gated as designed. Two
corrections from the live site: the canonicalizer lives in
src/ssa_opt.rs (LICM ForRange arm), not superopt.rs; and
the site additionally requires the base slot's declared
array length (locals mirror, `Array(Int, len)` with
`len == range_len`) -- mirrored as an OperandType
obligation. The checker also requires acc != iter (the
site does not exclude that pathological shape; deny is the
safe direction). See the S20 addenda in
p7_ungated_inventory.md / p7_whitelist_audit.md; tests in
tests/full_array_reduction_tests.rs (22).

### C11. CFG branch-temp folding

Site: `fold_cfg_block_local_branch_temps:261` (owner step 3c; also
reached per-block from GVN walker `:978-981` region). Transformation:
block-local `… Let{tmp, expr}; Branch{cond: Var(tmp)}` ⇒
`Branch{cond: expr}` (eliminates scratch regs).
Missing: cross-block window facility — bounded variant: witness before =
whole `CfgGraph` stmt is honest but heavy; site scope is one block's
stmts + terminator. Design: `cfg_branch_temp_fold` StmtRule with
before/after = full CfgGraph; checker locates the changed block,
verifies: term is Branch with cond `Var(tmp)`, exactly one Let of tmp
in block, expr reads not written in block after the Let, tmp not read
elsewhere in block, after-graph identical except that block's term.
One-block-per-witness keeps checker O(graph) and simple.
Adversarial: tmp redefined after Let (count writes); expr reading tmp
itself (read-scan denies); multiple blocks folded in one pass iteration
(site loops — hook admits per block application; if site batches, hook
per fold).
Est. **6–9 h**. Slice S19 (shared F4-style interference scan, light).

**Status (S21 implemented):** gated per fold as designed
(whole-CfgGraph witness, one block per admission; the site
batches per tmp-candidate across all blocks/graphs, so the
mutation pass now admits per fold -- denied folds leave
their block untouched, neighbors unaffected). Two
corrections from the live site: the def is a trailing
**Assign** in the block, not a Let (the Let form is only
the top-level candidate init); and there is a single call
site (owner step 3c) -- the GVN-walker per-block call named
above no longer exists. The whole-function candidate scan
stays site-side ahead of the per-fold gate (recorded
residual). Reachability: CfgGraph bodies come from
futamura supercompilation; plain sources never reach the
fold (probe). See the S21 addenda in
p7_ungated_inventory.md / p7_whitelist_audit.md; tests in
tests/cfg_branch_temp_tests.rs (21).

### C12. Identical CFG block merging (ICF)

Site: `dedup_identical_cfg_blocks:1017` — groups by `(stmts.clone(),
term.clone())` hash (`:1026`), retargets jumps to a representative
(preferring fallthrough neighbor, `:1035`).
Missing: CFG equivalence checker. Design: `cfg_block_merge` StmtRule,
before/after = whole CfgGraph. Checker re-derives: partition of blocks
into merged groups where members are pairwise structurally equal
(stmts + term, exact — no renaming at this site); representative of
each group; every Jump/Branch target rewritten consistently; **entry
block id preserved** (or entry remapped to its representative with
checker coherence proof — site preference logic must be mirrored);
no block is its own fallthrough in a way that changes (`blocks[i+1]`
implicit fallthrough semantics — checker enumerates successor edges
explicitly from terms + order).
Adversarial: entry-point theft (merged entry); fallthrough-order
dependence (InstrCache aside, semantics of "next block" if any);
self-loop block merged into a distinct-but-equal block (equal terms ⇒
sound, checker verifies term equality includes self-target ids — careful:
two self-loop blocks have terms `Jump(self)` with *different* ids →
not equal → not merged by site; checker must compare ids literally,
which also keeps the proof trivial).
Est. **6–8 h**. Slice S20 (executed as S22).

**Status (S22 implemented):** gated exactly as designed.
Checker builds the expected after (site representative incl.
fallthrough preference, entry remap, edge remap, retain, dense
reindex) and string-compares; wiring admits per group (deny
keeps the group, no rollback of admitted neighbours -- batch
semantics change pinned by site tests). Attribution moved
(superopt/ssa_opt line drift) and the slice number above was
stale. Probe: site unreachable from plain sources at O1-O3
(no CfgGraph survives; gvn_elim fires without CfgGraph), so
site tests are hand-built SIR + oracle. 16 tests; pins zero;
A/B 17.70s -> 17.14s median (both inside warm spread; gate
fires only on CfgGraph bodies). Residual class C: 2 (C13,
C16), S15 CfgGraph inlining residual unchanged.

### C13. CFG branch-chain load hoisting

Sites: `hoist_cfg_branch_chain_loads:1226`, helper
`extract_pure_cfg_load_in_cmp:1113` (extracts a load from a decision
block's compare cond, hoists above the chain).
Missing: CFG load-motion with trap-exposure analysis.
Design: whole-CfgGraph StmtRule; checker verifies: the hoisted expr is
a pure load (`Index`/`SafeGetOr`/FieldLoad-form) whose base/index slots
are unwritten in all chain blocks; **trap exposure**: hoisting executes
the load on paths that previously branched away first — admitted only
if the load provably cannot trap (index in-bounds by interval proof —
reuse BCE-style interval discharge) or the load form is `SafeGetOr`
(total). Without in-bounds proof: deny. Open question for the slice:
which forms reach the site today (cmp-extracted loads are `Index` —
index bounds come from the compare's own interval context; checker
requires the discharge, site may need strengthening).
Adversarial: OOB index on a path that used to skip the load (spurious
trap — the exact failure the checker exists to prevent); base mutated
in an intermediate decision block (write-scan over chain denies).
Est. **8–12 h**. Slice S21 (executed as S23).

**Status (S23 implemented):** gated per design with form
totality verified against actual codegen (the helper accepts
`Index`/`StrByteAt`/`SliceGet` -- no `SafeGetOr` reaches it;
`Index` unchecked/never traps, `StrByteAt` -1 sentinel,
`SliceGet` VM panic 102 -> BCE discharge from dominating
guards required, oracle's OOB-0 divergence pre-existing).
Checker mirrors extract/root-skip/chain-walk arm-for-arm,
builds expected-after exactly, scans the hoist window
(chain stmts + conds, incl. expr-store forms the F4-lite
scan cannot see) and enforces shared-slot freshness (the
site reuses one `__cfg_ch` slot graph-wide -- latent hazard
now gated). Wiring admits per application; batch-semantics
change pinned. Probe: site unreachable from plain sources,
site tests hand-built SIR + oracle. 23 tests; pins zero;
A/B 16.98s -> 17.16s median (warm spread). Residual class
C: 0 (S24 closed C16), S15 CfgGraph inlining residual unchanged.

### C14. Single-use let forwarding

Site: `forward_single_use_lets:2485` — counts reads over `rest`
(`count_slot_reads_stmt`), finds single use, computes deps of init,
interference via `collect_mutations` over `between` stmts (`:2507-2520`),
substitutes via `subst_slot_in_stmt_nonloop:2423`, drops the Let.
Missing: generalized window facility (F4-lite): window =
`[Let{s,init}, …stmts…, use-stmt]`, use at arbitrary position.
Design: `single_use_forward` StmtRule; checker recomputes: s read
exactly once in window (recount incl. nested), written never in window
except the Let, init deps ∩ interference(window[1..use]) = ∅ where
interference = slot writes + mem writes to dep bases + Call (kill-all
when init contains loads), substituted stmt == site's (checker performs
the substitution itself and compares structural equality), after drops
the Let. This is the closest C item to B — F4's interference scan is the
only new machinery.
Adversarial: hidden write to a dep via IndexAssign through an alias
slot (base-write scan); intervening Call mutating heap read by init
(kill rule); use inside a loop in the window (nonloop subst — checker
requires use not under a loop latch: window stmts classify — if the use
stmt is/contains a While whose body reads s, single-read count still 1
but execution repeats the read — substitution still sound *iff* init is
loop-invariant over the window: deps/write conditions cover it; pin with
a nested-loop case either way).
Est. **6–9 h** (incl. F4-lite). Slice S22.

**Status (S16 implemented):** `single_use_forward` StmtRule in
trust.rs over the F4-lite WindowFrame; checker recounts,
interference (incl. use-stmt execution-order prefix) and
complete substitution; hard-deny any policy via
admit_single_use_forward; wired at forward_single_use_lets
(deny keeps the Let). Loop-nested use pinned as deny. See the
S16 addenda in p7_ungated_inventory.md / p7_whitelist_audit.md.

### C15. Codegen-prep annotation + reassociation (rescan find)

Sites: `finalize_scalar_codegen_prep:2965` (called from tier pipeline
before codegen): `stamp_nonneg_expr:2995` re-stamps `Interval{[0,MAX]}` on
Binary operands from ForRange induction vars; `try_reassociate_acc_add:3093`
(B6 above). Reassociation split out as B6. Stamping itself mutates
checker inputs (F1): soundness rests on `prep_stmts:3185` never marking
a mutated slot nonneg (collects written slots per block). Design: no
witness (annotation, not a rewrite) — instead a stamper audit in B3's
slice + a debug assertion path: in Certified builds, a
`verify_annotations` pass could check stamped intervals against
`trust`-side recomputation… deferred; record as F1 obligation, 0 h here,
audit folded into B3 (2 h).

### C16. `len(text)` rematerialization (rescan find) — CLOSED (S24)

LANDED: `len_rematerialization` stmt rule (src/trust.rs) +
per-candidate admission in owner step 3b (src/ssa_opt.rs).
Witness = body slice from the defining Let; frame snapshot
in callee (params.first() == (Str, p0), n != p0); checker
mirrors the site two passes (sentinel marking + subst incl.
CfgGraph terms; Let kept) into a self-built expected-after,
structural equality. Window: F4-lite (no writes to n/p0,
Call-kill mentions, all_mems, mem writes) + expr-store scan
(Q2) -- strictly stronger than the site guard
(count_slot_writes blind to Call mentions; site-admitted
Call-between shape checker-denied, pinned delta). Slice-only
judgment per Q1. StrLen total/pure. 21 tests
(tests/len_rematerialization_tests.rs: checker + site incl.
batch pin; plain sources reach step 3b per probe; pins
zero). A/B 19.67s -> 19.83s warm-noise. **Class C remainder
0** (C1-C16; C6 stage-2 deferred), S15 CfgGraph inlining
residual unchanged.

Site: owner step 3b (`ssa_opt.rs` ~181-210; substitution at `:204`
`replace_slot_with_expr_in_stmts`): reads of the slot holding
`StrLen(Var(p0))` for immutable str param 0 replaced by fresh
`StrLen(Var(p0))` calls (guarded by `count_slot_writes == 0`).
Missing: windowed substitution facility (F4 family) — dedicated small
rule feasible: window = whole body slice after the defining Let;
checker: slot defined once by `Let{s, StdCall{StrLen,[Var(p0)]}}`, s
never written in window (count writes), p0 is param slot 0 of Str type
(frame), substitution shape exact. `StrLen` is total/pure (no trap on a
valid str slot) → repeated evaluation sound.
Adversarial: slot rewritten between def and a use (write scan denies);
param 0 not actually the str source (frame check denies); s read before
def (position check).
Est. **4–6 h**. Slice S23 (rides F4-lite from C14 if ordered after).

## Negative scan results (no action)

- **scev.rs**: only IR-changing site is BCE (`:390-400`, gated in #179).
  Trip-count/env (`:289`) annotates intervals feeding BCE (F1 boundary,
  already the BCE checker's input). No new transforms.
- **codegen_x86_64.rs** (9428 lines): emission only — no peephole/IR
  rewriter found (grep `peephole|rewrite|fold|simplif` negative outside
  tests/comments). Magic *materialization* templates live here
  (C2 gate points), but they consume SIR decisions made upstream.
- **codegen_aarch64.rs / riscv64.rs**: emission only, no transform passes.
- **lir_x86_64.rs**: encoding/disassembly + `collect_loop_hoistable_imm64:20`
  (a scheduling *hint* collection; values unchanged, no IR mutation).
- **egraph locality counter** (`egraph_skipped_by_locality`) is accounting,
  not a transform (already known).

## Remainder table (all open gating work after phase 2)

| # | Item | Sites (a74a89f) | Missing facility | Est. h | Depends on |
|---|---|---|---|---|---|
| B1 | unary involutions + literal folds | superopt 1115-1131 | checker variants | 3–4 | — |
| B2 | select collapses | superopt 1154-1160 | checker variants | 3 | — |
| B3 | div/rem pow2 → shift/mask | superopt 1826, 1878 | interval rules (F1 audit) | 4–5 (+2 audit) | F1 discipline |
| B4 | BMI idioms andn/blsi/blsr | superopt 2066-2112 | pattern rules | 3–4 | — |
| B5 | MulHi64 literal folds | ssa_opt 1447, 1452 | const-fold extension | 2–3 | S5 form |
| B6 | add reassociation (prep) | ssa_opt 3093 | pattern rule | 3 | — |
| C1 | LEA family | superopt 1392-1759 (12 sites) | lea_identity normalizer | 12–16 | — |
| C2 | magic division (3 materializations) | superopt 1840/1892/2482/2541; ssa_opt 1872, 1642; codegen_x86_64 2326/5586/5658 | F5 magic-triple verifier | 14–18 | — |
| C3 | Kernighan popcnt collapse | superopt 539, 619-675 | loop-shape checker | 6–8 | — |
| C4 | closed-form collapses (Gauss/Faulhaber/XOR/ParReduce) | superopt 567/742-862, 1163-1215 | range-identity checker | 10–14 | F1 (empty-range) |
| C5 | density superoptimization | superopt 22, 2597-3318 | F3 capsule plumbing | 10–16 | F3 |
| C6 | egraph extraction + FMA | egraph 352-830, 868, 1180-1216 | F3 + FMA precondition | 9–13 | F3 |
| C7 | pure-call inlining | superopt 36-238 | eval-position facility | 8–12 | — |
| C8 | GVN scalar steps (1b/2) | ssa_opt 1508, 1524 | F4 provenance windows | 12–18 | F4 |
| C9 | LICM (invariant Let/ArraySum; divider) | ssa_opt 1537-1685, 1872 | invariance facility | 11–16 | divider: C2 |
| C10 | full-array reduction canonicalize | ssa_opt 1734 | reduction pattern | 5–7 | — |
| C11 | CFG branch-temp fold | ssa_opt 261 | whole-graph witness | 6–9 | F4-lite |
| C12 | CFG block merge (ICF) | ssa_opt 1017 | CFG equivalence | 6–8 | — |
| C13 | CFG branch-chain load hoist | ssa_opt 1113, 1226 | load-motion + trap exposure | 8–12 | BCE-style intervals |
| C14 | single-use let forwarding | ssa_opt 2485 | F4-lite window | 6–9 | F4-lite |
| C15 | prep interval stamping | ssa_opt 2965-3185 | audit only (F1) | 2 (in B3) | — |
| C16 | len rematerialization | ssa_opt ~181-210 | windowed subst | 4–6 | F4-lite |
| F2 | reference_eval coverage parity | reference_eval.rs | oracle arms | 6–8 | — |
| F3 | expr capsule facility | trust.rs (new) | sampled equivalence | 8–10 | — |
| F4 | windowed-stmt generalization | trust.rs (extract) | interference scan | 8–10 | load_forwarding precedent |

Totals: B-leftovers ≈ 20–26 h; class C proper ≈ 157–231 h; facilities
F2/F3/F4 ≈ 22–28 h (F4 partially inside C8/C14 estimates — avoid double
count by building F4 once in C14's slice).

## Recommended order

1. **S8 — B-leftovers (B1–B6)** (~22 h): cheap, closes every ungated
   counter in superopt/ssa_opt hot paths; retires the "inventory said
   done, code says not" drift. B3 carries the F1 stamp audit (C15).
2. **S9 — C2 magic verifier** (14–18 h): highest silent-corruption risk;
   unblocks C9-divider; single-sourcing synthesis into trust.rs pays
   down duplication hazard (superopt/codegen/ssa_opt currently each
   trust `magic_*` helpers).
3. **S10 — C1 LEA family** (12–16 h): highest-frequency ungated rewrites
   (every `x*3`, `x+x`, disp fold); pure identities, self-contained.
4. **S11 — F3 expr capsule + F2 oracle parity** (14–18 h combined):
   facilities for the two search-based engines.
5. **S12 — C6 egraph stage-1** (9–13 h): FMA precondition is the sharp
   edge (silent ULP divergence, today only O3-sampled).
6. **S13 — C5 density** (10–16 h): first-pass engine; per-segment
   capsules at all tiers.
7. **S14 — C4 closed forms** (10–14 h): closes the negative-range gap
   (latent today in ParReduce).
8. **S15 — C7 inlining** (8–12 h): closes latent trap-hoisting above
   lazy contexts.
9. **S16 — F4-lite + C14 single-use forwarding** (14–19 h): facility
   lands with its smallest consumer.
10. **S17 — C8 GVN steps** (12–18 h): rides F4.
11. **S18 — C9 LICM (1)(2)** (8–12 h); divider hoist closes with C2
    already landed in S9 (+3–4 h in S18 or S9).
12. **S19 — C3 popcnt** (6–8 h): anytime slot-filler, pattern-bounded.
13. **S20 — C10 canonicalize** (5–7 h), **S21 — C16 len remat** (4–6 h,
    rides F4), **S22 — C11 CFG temps** (6–9 h), **S23 — C12 block merge**
    (6–8 h): small CFG/window items.
14. **S24 — C13 load hoists** (8–12 h): deepest trap-exposure analysis,
    last.

Deferred explicitly: egraph justification-chain replay (C6 stage 2,
~30 h+) — revisit after stage-1 capsules have run a release cycle.
