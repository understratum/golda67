# Read-only coordinator audit

## Scope and evidence status

This is a static audit of the dirty checkout at `b9ded7371d59cc5377b379e54ff287142b5d2308`, branch `arena/cfe3839c-golda67`. This audit created only this report; it did not edit existing source files. No Rust compiler, test, native probe, or generated executable was run. Historical PR/CI/probe outcomes are not revalidated by this document.

The current check after writing this report has 204 `git status --porcelain` entries (129 tracked modifications and 75 untracked entries), including this report; the earlier inventory had 203 entries (129 modifications and 74 untracked). Line references below refer to the current working files, not necessarily HEAD.

`Legacy` and `Certified` are defined at `src/trust.rs:2261-2277`; `Experimental` behaves like Legacy for admission. A separate **owner decision** is requested for each policy. This report does not decide either policy.

Evidence labels are intentional:

- **Static implementation fact**: the cited code has the stated shape.
- **Source shape**: a frontend-reachable shape is identified, but no execution was performed.
- **Raw-SIR/checker shape**: the cited witness or node is considered without claiming that ordinary frontend source or the complete verifier pipeline reaches it.

## Findings requiring owner decisions

### 1. Sibling operand and call order is not uniform

**Evidence**

- The reference evaluator evaluates ordinary binary operands left-to-right, including the non-short-circuit path, at `src/reference_eval.rs:277-281`; user-call arguments are also left-to-right at `src/reference_eval.rs:414-416`. Trust does the same for binary operands at `src/trust.rs:616-635` and calls at `src/trust.rs:667-684`. The memory oracle evaluates call arguments forward at `src/memory_oracle.rs:251`.
- The VM's reversed task insertion must be read together with its LIFO pop loop (`src/oracle_vm.rs:119-127`). Its ordinary binary scheduling at `src/oracle_vm.rs:150-162` and call scheduling at `src/oracle_vm.rs:241-249` produce left-to-right operand/argument evaluation; `.rev()` alone is not evidence of right-to-left evaluation.
- The general x86-64 user-`Call` path evaluates arguments right-to-left at `src/codegen_x86_64.rs:6189-6200`. This is not a rule for every call path: the direct-scalar fast path is left-to-right but is restricted to literals and scalar `Var` nodes at `src/codegen_x86_64.rs:6160-6186`, the one-argument path is separate at `6146-6157`, and tail-self arguments are emitted forward at `2960-2967`. Intrinsic `StdCall` paths have their own schedules.
- AArch64 and RISC-V user calls emit arguments in source order at `src/codegen_aarch64.rs:118-130` and `src/codegen_riscv64.rs:187-199`.
- `tests/lazy_scalar_tests.rs:6168-6183` pins x86 output `4\n3\n9\n` for nested effectful direct-call arguments and comments that the general backend path is right-to-left. It was read, not run.

**Consequence**

The demonstrated x86 discrepancy concerns the general nested/effectful-argument path, not every user call or every intrinsic. Source-order sibling effects cannot be inferred from SIR order, and the direct-scalar fast path alone does not establish an effect-order counterexample.

**Legacy owner decision**

Decide whether backend-specific right-to-left general-call evaluation is acceptable compatibility behavior or a defect. If one order is required, identify the exact call and intrinsic families that are exceptions.

**Certified owner decision**

Decide whether Certified requires source-level left-to-right sibling effects and traps, rejects such programs at verification, or treats this order as unspecified. A test-only expectation is not sufficient to settle semantics.

### 2. `Select` and `SafeGetOr` have inconsistent lazy/eager contracts

**Evidence**

- Reference evaluation is lazy for `Select` (`src/reference_eval.rs:413`) and evaluates `SafeGetOr` index, hit, then fallback only on a miss (`src/reference_eval.rs:438-444`). The memory oracle is likewise lazy at `src/memory_oracle.rs:245,249`; the VM schedules lazy `Select` and `SafeGetOr` at `src/oracle_vm.rs:231-240,263-272`.
- Trust eagerly evaluates `cond`, `then_val`, and `else_val` before choosing at `src/trust.rs:537-545`. Its `SafeGetOr` fallback is evaluated before the hit test at `src/trust.rs:440-455`.
- AArch64 emits `then`, then `else`, then `condition`, followed by `CSEL`, at `src/codegen_aarch64.rs:841-855`. RISC-V evaluates the condition and branches to only the selected arm at `src/codegen_riscv64.rs:693-705`.
- x86 has both eager and branched forms. The eager register/cmov path is selected only under its side-effect-free/no-asymmetric-mul-div conditions at `src/codegen_x86_64.rs:4052-4070`, with both-arm evaluation at `4134-4238`; the branched form is at `4240-4250`. The side-effect-free predicate itself admits some trapping forms such as `Div` and `Index` (`src/superopt.rs:2985-3026`), so the eager path is not a trap-freedom proof.
- A no-prelude frontend expression-if can form scalar `Select` at `src/frontend.rs:15192-15200`. Expression-if with pending preludes instead forms guarded `If` at `15184-15190`; these paths must not be conflated.
- The scalar non-x86 capability verifier includes `Call` and `Select` in its allowed forms at `src/sir_verify.rs:578-586`, but it separately rejects division/remainder/safe-division and short-circuit boolean forms at `595`, and applies type/operation restrictions elsewhere. This is a static reachability lead, not a proof that every such source program is accepted.
- The comment at `src/reference_eval.rs:446-449` says the reference and capsule oracle mirror one another, including totalizations. The inspected `Select`, `SafeGetOr`, and arithmetic arms do not establish that claim.

**Legacy owner decision**

Choose the authoritative `Select`/`SafeGetOr` evaluation and trap contract. Decide whether trust's eager behavior or the other evaluators' lazy behavior is authoritative, and whether AArch64 and the eager x86 forms must be changed.

**Certified owner decision**

Decide whether eager fallback/arm evaluation is admissible under Certified. If not, require lazy lowering/evaluation before certifying affected rewrites or targets.

### 3. LEA operand order differs, and special forms need separate treatment

**Evidence**

- Reference, trust, and memory evaluate base before index: `src/reference_eval.rs:463-466`, `src/trust.rs:524-535`, and `src/memory_oracle.rs:253`.
- AArch64 and RISC-V evaluate index first and base afterward: `src/codegen_aarch64.rs:863-880` and `src/codegen_riscv64.rs:708-727`.
- x86 is mixed. Register-only LEA can encode already allocated registers without evaluating either expression (`src/codegen_x86_64.rs:5337-5409`). In the general emitter, a trivial base evaluates index first (`4299-4303`), while a non-trivial base evaluates base then index (`4304-4307`); the no-base forms are at `4318-4338`.
- The inspected oracle VM expression dispatcher has no LEA arm and falls to `Unsupported` at `src/oracle_vm.rs:273`; it does not define LEA semantics.

**Legacy owner decision**

Specify whether LEA operand order is semantically significant for effectful operands and which backend/evaluator order is authoritative. Identify whether effectful LEA operands should be rejected or materialized beforehand, and separate register-only/trivial forms from general forms.

**Certified owner decision**

Decide whether effectful LEA operands are in scope for certification. If order is unspecified, state that explicitly rather than certifying an arbitrary chosen order.

### 4. Loop/reduction bounds, fallback evaluation, and pending preludes are inconsistent

**Evidence**

- Reference and trust `ParReduce` evaluate `start`, `end`, then `init` (`src/reference_eval.rs:497-500`; `src/trust.rs:1034-1036`). Their ordinary `ForRange` implementations evaluate `start` once and re-evaluate `end` on every iteration (`src/reference_eval.rs:564-572`; `src/trust.rs:342-358`). AArch64 also emits `end` inside the loop header at `src/codegen_aarch64.rs:625-648`.
- The inspected generic x86 ordinary-`for` path evaluates `start` once and caches a non-literal/non-register `end` once before the loop (`src/codegen_x86_64.rs:2619-2621,2843-2847`). Literal and eligible register-end cases use those cached forms at `2623-2639`; they do not re-evaluate the source expression on each iteration.
- `src/sir_init.rs:187-196,287-293` builds definite-initialization graphs by reverse-pushing work. The popped order encodes `start → end → init` for `ParReduce` and `start`, iterator initialization, then `end` at each loop-header visit for `ForRange`. This is static CFG evidence, not a native runtime evaluation proof.
- The general x86 serial reduction evaluates `init`, `start`, `end` at `src/codegen_x86_64.rs:6711-6717`. Linux fork setup evaluates `end` and `start` before `init` at `6461-6495`. On mmap failure, the initial `init` emission is skipped and the serial helper is called at `6471-6482,6643-6656`; `end`/`start` can therefore be re-evaluated by that helper. The initial `init` is not duplicated on that branch. Specialized array-sum reduction paths at `6694-6707,6866-6901` have separate emission and require their own order review.
- `par_for` fork setup evaluates `end` then `start` at `src/codegen_x86_64.rs:6277-6315`. The inspected fork body has parent/child branches at `6347-6354` but no serial fallback arm; fork-failure behavior was not established by this audit.
- `parse_for_stmt` and `parse_par_reduce_expr` do not drain `pending_stmts` between their bounds/fields (`src/frontend.rs:11940-12030,15220-15374`). The nearby `while` path does drain condition preludes at `11922-11935`. Later `let` and `return` parsing drains pending statements at `10316-10319,10545-10548`; consequently, bound preludes can be captured into a loop body or drained after the loop, depending on the following statement. Struct-return field spilling can create such preludes at `10078-10097,14252-14265,14465-14489`. This is a static lowering lead, not a reproduced reorder.
- Existing tests `tests/compiler_tests.rs:6274-6457` exercise reduction values and parallel restrictions, not bound-effect order or mmap-fallback exactly-once behavior. `tests/lazy_scalar_tests.rs:7058-7080` pins only initial ordinary-`for` bound order (including expected native output `3\n5\n`) and was not run; it does not cover per-iteration mutation or pending preludes.

**Legacy owner decision**

Specify whether an ordinary range's `end` is evaluated once or on every iteration, the source order for `start`, `end`, and `init`, and whether fallback paths must evaluate each exactly once. Decide how pending aggregate/SRET effects must be drained relative to loop headers.

**Certified owner decision**

Decide whether Certified permits fallback re-evaluation, cached-versus-recomputed bounds, or backend-dependent bound order. Require an exactly-once/effect-preservation proof or reject the affected lowering.

### 5. `DivOr`/`ModOr`, numeric intrinsic lowering, and arithmetic trap authority

**Evidence: runtime `DivOr`/`ModOr`**

- Explicit `std.math.div_or`/`mod_or` calls resolve to `parse_std_call` at `src/frontend.rs:17697-17700` (unqualified resolution at `18188-18189`). Arguments are parsed at `19253-19275`; compile-time folding requires every argument to have a comptime value at `20112-20120` (using `12503-12521`); otherwise the frontend emits a runtime `StdCall` at `20243-20249`.
- CTFE returns the fallback for both `b == 0` and `a == i64::MIN && b == -1` at `src/stdlib.rs:1225-1239`. Raw-SIR CTFE evaluates all arguments before calling the intrinsic at `src/frontend.rs:21511-21523`, so its fallback is not the native lazy branch.
- The x86 native emitter evaluates `a` and `b`, tests only `b == 0`, and then executes `idiv`; it has no `MIN_I64/-1` guard. The fallback argument is emitted only on the zero-divisor branch at `src/codegen_x86_64.rs:7224-7255` (`ModOr` is analogous). A parameterized source shape such as `fn f(a: int, b: int, fb: int) -> int { return std.math.div_or(a, b, fb) }` reaches native emission statically; an all-constant call folds. No executable probe was run.
- The range pass visits all `StdCall` arguments at `src/sir_ranges.rs:199-214`, including the fallback. That is abstract compile-time range analysis, not runtime execution. Scalar-fragment coverage at `286-327` is a receipt, not a proof of runtime order or fallback semantics.
- The reference evaluator has no `DivOr`/`ModOr` arm and returns `Unsupported` at `src/reference_eval.rs:405-409`; the VM's unhandled-intrinsic arm does the same at `src/oracle_vm.rs:222-228`; memory evaluates all arguments and then returns `Unsupported` at `src/memory_oracle.rs:279-311`. Trust is different: its generic fallback delegates to CTFE at `src/trust.rs:1014-1022` after eagerly evaluating all arguments at `744-747`. Thus trust can produce the CTFE total result, but not native lazy fallback behavior. If CTFE returns `None`, that arm currently fabricates `0` rather than propagating `Unsupported`.

**Evidence: floor intrinsics**

- The constant numeric-intrinsic path implements floor correction for `@div_floor` and `@mod_floor` at `src/frontend.rs:15787-15803`. The nonconstant path instead selects plain `DivOr` for the division names and `ModOr` for `mod_floor` at `15812-15825`, omitting that correction.
- The catalog implementations of `std.math.div_floor` and `std.math.mod_floor` perform the correction using `div_or`/`mod_or` at `src/std_catalog.rs:1430-1442`. Therefore nonconstant `@div_floor(a,b)` and `@mod_floor(a,b)` are not equivalent to their constant-folded or catalog counterparts. For example, the static native shape for `-7 / 3` is truncating `-2` rather than floor `-3`, and the corresponding remainder is `-1` rather than `2`. No runtime probe was run.

**Evidence: runtime overflow intrinsics**

- `@overflow_mul` constructs `DivOr` at `src/frontend.rs:15650-15656`; all three runtime overflow-intrinsic forms reuse operand expressions in the wrapping and comparison/saturated sides at `15630-15668`. Effectful operands can consequently be evaluated more than once; no operand snapshot is introduced by this lowering.
- For a pure nonzero `a` and `b == 0`, the emitted `@overflow_mul(a,b)` shape reduces to `DivOr(a * 0, 0, 0) != a`, i.e. `0 != a`, which is true. The all-constant path instead uses `overflowing_mul` and is false. For `a == MIN_I64` and `b == -1`, the native `DivOr` can execute the unguarded `idiv` overflow instead of returning the CTFE fallback result. These are static counterexamples, not executed results.
- Existing tests at `tests/compiler_tests.rs:2279-2281` use compile-time numeric intrinsics. The lazy-scalar tests inspected around `tests/lazy_scalar_tests.rs:1132-1155,8391-8418,9511-9524` check folding, structure, verification, or target compilation, not these runtime values/effect counts. No native zero/overflow fallback pin was found in the searched files.

**Evidence: related arithmetic authority**

- Reference and VM return errors for `Div`/`Rem` on zero or signed overflow, while making `SafeDiv` total (`src/reference_eval.rs:286-290`; `src/oracle_vm.rs:812-817`). Raw-SIR CTFE likewise errors for `Div`/`Rem` and totals `SafeDiv` at `src/frontend.rs:21271-21276`.
- Trust instead returns zero for `Div`/`SafeDiv` on zero or `MIN_I64/-1`, and zero for `Rem` on zero with wrapping remainder otherwise (`src/trust.rs:639-651`). x86 `SafeDiv` has an explicit zero/overflow guard at `src/codegen_x86_64.rs:6034-6056`. AArch64/RISC-V emit raw `SDIV`/`DIV` for both `Div` and `SafeDiv` without an explicit fallback at `src/codegen_aarch64.rs:816` and `src/codegen_riscv64.rs:660-663`; their hardware edge behavior was not established here.

**Legacy owner decision**

Choose whether `DivOr`/`ModOr` are total operations with fallback on both zero and `MIN_I64/-1`, as CTFE implements, or whether native overflow is an accepted different contract. Choose whether fallback arguments are lazy at runtime and whether reference/VM/memory/trust must support them. Also decide whether the floor and overflow-intrinsic lowering discrepancies are compatibility behavior or defects to correct.

**Certified owner decision**

Require one documented total semantics and a common differential contract across CTFE, native backends, and every supported evaluator before certification. Do not certify the current native overflow/fallback, floor-lowering, or runtime-overflow discrepancies from the existing constant-folded or SafeDiv/SafeGetOr tests.

### 6. C14 single-use forwarding lacks error/trap preservation in both policies

**Evidence**

- The site's forwardable scalar shapes include arbitrary `Binary`, `FloatBin`, and `Select` spines at `src/ssa_opt.rs:2329-2368`; the checker mirrors this at `src/trust.rs:5604-5632`. The pass substitutes the single use and removes the original `Let` at `src/ssa_opt.rs:2593-2655`.
- The C14 checker checks shape, read counts, interference, and substitution but has no `droppable(init)` obligation at `src/trust.rs:5903-5974`. `admit_single_use_forward` has no policy parameter and rejects a checker denial in both modes at `5983-6003`. By contrast, `droppable` rejects `Div`, `Rem`, and `SafeDiv` at `src/trust.rs:1624-1646`.
- A raw-SIR/checker shape `Let s = 1/d; Expr(Call("effect", [])); Return s` is accepted by the shown checker logic: the `Div` is forwardable, the call does not write its dependency, and there is no load-carrying init requiring a call kill. With `d == 0`, the original traps before `effect`; forwarding produces `effect; return 1/d`, so the effect runs first. This is a checker counterexample shape, not an executed frontend counterexample. Frontend `/` and `%` have separate zero/overflow diagnostics at `src/frontend.rs:13124-13157`, and complete verifier reachability was not established.
- A source-level float shape also exists statically: in a retained function, `let t = a / b; if early { return 1.0 }; return t` with runtime float parameters. `FloatBin` is forwardable (`src/ssa_opt.rs:2340-2348`; `src/trust.rs:5613-5621`), and frontend float division has no zero/NaN check at `src/frontend.rs:13028-13105`. The early-return `If` has no read of `t`; the final `Return t` is its only read, and the inspected between-window has no write to `a` or `b`. Thus the site window/substitution path admits this shape (`src/ssa_opt.rs:2531-2580,2610-2655`), and the checker mirrors both `FloatBin` and `If` substitution (`src/trust.rs:5657-5718,5809-5888,5903-5974`). The reference evaluator applies `fp_result`, which rejects NaN (`src/reference_eval.rs:299-303,594-595`), so the original can fail on `0.0 / 0.0` before the early return while the forwarded form skips the division. x86 emits floating division without a NaN-error check at `src/codegen_x86_64.rs:4663-4701`. The C14 pass runs at O1 and later (`src/tiers.rs:630-634`). This is a static source-level counterexample for reference-evaluator preservation and static C14 admission; native NaN authority and complete end-to-end frontend reachability are separate questions. It was not executed.
- Existing C14 tests at `tests/single_use_forward_tests.rs:90-333` cover clean forwarding and interference, not a trapping/erroring initializer. The LICM pipeline test at `tests/p7_integration_tests.rs:1737-1757` uses `d: int[2..100]`, so its comments about a trapping division are not a zero-divisor witness. None of these tests was run.

**Legacy owner decision**

Decide whether trapping, NaN-erroring, or non-terminating initializers may be moved across intervening effects or early returns. If not, add a `droppable` plus termination/control-flow obligation to C14. If yes, document the changed trap/error contract explicitly.

**Certified owner decision**

Decide whether C14 must reject such initializers under Certified. The C14 admission function has no policy parameter, so its shown logic does not reject either the matching raw-SIR `Div` witness or the static float shape by policy; this needs correction or an explicit semantic exception before certification. Complete frontend/verifier reachability remains unproven as noted above.

### 7. DCE/DSE/LICM trap handling is policy-dependent and needs a termination contract

**Evidence**

- DCE pruning uses `is_side_effect_free` plus the `dead_unread_store` witness at `src/ssa_opt.rs:2048-2107,2261-2289`; DSE guards use the same predicate at `530-679`. The predicate admits trapping forms such as `Div`/`Rem` and `Index` at `src/superopt.rs:2985-3026`.
- `dead_unread_store` requires `droppable(val)` and function-wide unreadness at `src/trust.rs:5462-5477`; `dead_local_store` also requires `droppable(init)` at `5570-5592`. `droppable` rejects `Div`/`Rem`/`SafeDiv`, `Index`, and `SafeGetOr` at `1624-1646`.
- `admit_stmt_witness` applies a denied rewrite under Legacy/Experimental but rejects it under Certified at `src/trust.rs:2609-2634`.
- LICM invariant-`Let` hoisting calls `admit_licm_let_hoist` at `src/ssa_opt.rs:1582-1627`. Its checker requires `droppable(init)` at `src/trust.rs:3179-3190`, and its wrapper applies denials according to policy at `3196-3206`. Divider hoisting/rewriting has separate gates at `src/ssa_opt.rs:1707-1718,1980-1990`.
- `src/sir_init.rs:239-255` stops initialization/CFG construction at `Return`, while several optimizer collectors scan subsequent statements (`src/ssa_opt.rs:2261-2326,3000-3088`). This strengthens the need for a termination-aware obligation but does not itself prove a source counterexample.
- These are static leads. No executed trap-preservation counterexample or complete optimizer reachability proof was produced. The existing LICM test's nonzero divisor range is not such a witness.

**Legacy owner decision**

Decide which denied trapping/erroring rewrites Legacy intentionally applies, and whether early `Return` and nontermination are part of the observable contract.

**Certified owner decision**

Decide whether Certified must preserve traps, NaN errors, and nontermination across DCE, DSE, forwarding, and LICM. If so, close the C14 gap and audit all scans that cross `Return` before relying on the policy gate.

### 8. Whole-program SRET/`CfgGraph` inlining lacks a common policy gate

**Evidence**

- O2/O3 invoke whole-program optimization at `src/tiers.rs:501-504`.
- The SRET inliner is called at `src/whole_prog.rs:43-45` and defined at `1552-1599`; it has no policy argument or corresponding witness gate in the inspected path. It emits ordinary arguments source-order at `1814-1829`. Its normalizer rejects `CfgGraph` at `1680-1692`.
- Normal callgraph events use `admit_inline_expansion` at `src/whole_prog.rs:444-459`. That function is witness-gated but hard-denies on every policy rather than applying Legacy admit-with-record (`src/trust.rs:5312-5325`).
- `CfgGraph` terminators append preludes without the same gate at `src/whole_prog.rs:748-824`; the events are counted and discarded. O3 translation validation is a separate stage at `src/tiers.rs:562-573`.

**Legacy owner decision**

Decide whether ungated SRET/`CfgGraph` inlining is an intentional Legacy optimization and which evaluation/order guarantees it must preserve.

**Certified owner decision**

Decide whether Certified requires the same witness/policy admission for SRET and `CfgGraph` inlining. If not explicitly exempted, route these paths through equivalent fail-closed checks.

## Bounds/load oracle findings needing a semantic owner decision

These are additional static discrepancies, not validated runtime results. The table distinguishes source-level array proof from raw SIR and from slice intrinsics.

### Direct array `Index`

- Frontend array indexing first requires a compile-time bounds proof and then forms `SirExpr::Index` at `src/frontend.rs:13579-13642`. Thus an ordinary source array access is not evidence that an unchecked raw-SIR out-of-bounds access is reachable.
- For raw SIR, x86 direct `Index` emission has no explicit out-of-bounds exit at `src/codegen_x86_64.rs:4448-4472`; AArch64 likewise emits an unchecked load at `src/codegen_aarch64.rs:777-782`. RISC-V direct-`Index` behavior was not established in this audit.
- Reference returns `EvalError::Bounds` at `src/reference_eval.rs:428-433`; VM returns bounds error at `src/oracle_vm.rs:615-618,822-823`; memory reports invalid at `src/memory_oracle.rs:248`; trust returns `0` at `src/trust.rs:433-438`. CTFE reports `E0903` at `src/frontend.rs:21467-21474`; this is CTFE behavior, not a general frontend `E0903` rule.

### `SliceGet` (slice source)

| Implementation | Static out-of-bounds behavior | Evidence |
|---|---|---|
| x86-64 | emits `exit(102)` | `src/codegen_x86_64.rs:7424-7428` |
| AArch64 / RISC-V | returns `-22` on the supported 64-bit path | `src/codegen_aarch64.rs:149-156`; `src/codegen_riscv64.rs:218-226` |
| reference | returns integer/float zero | `src/reference_eval.rs:359-369` |
| VM | returns integer/float zero | `src/oracle_vm.rs:732-742` |
| memory | returns word zero | `src/memory_oracle.rs:302` |
| trust | returns scalar zero | `src/trust.rs:761-771` |

Argument order is also form-dependent. For a `Var` base, x86 evaluates the index before reloading the base pointer/length; for a non-`Var` base it evaluates base then index (`src/codegen_x86_64.rs:7409-7422`). AArch64/RISC-V evaluate base then index (`src/codegen_aarch64.rs:142-145`; `src/codegen_riscv64.rs:211-214`). Reference, memory, trust, and VM evaluate their arguments before the bounds result (`src/reference_eval.rs:362-365`; `src/memory_oracle.rs:279-302`; `src/trust.rs:744-771`; `src/oracle_vm.rs:202-205,732-742`).

### `SliceSet`

- x86 evaluates all three arguments and then emits `exit(102)` on an out-of-bounds index at `src/codegen_x86_64.rs:7430-7452`.
- Reference, memory, VM, and trust evaluate all arguments and then perform no write on an out-of-bounds index (`src/reference_eval.rs:371-385`; `src/memory_oracle.rs:279-303`; `src/oracle_vm.rs:744-756`; `src/trust.rs:773-789`). “Out-of-bounds no-op” therefore means no write, not necessarily no argument effects.
- No AArch64/RISC-V `SliceSet` arm was established in this audit. Missing arms are not evidence of a no-op; the non-x86 capability verifier can reject unsupported forms at `src/sir_verify.rs:560-595`.

### `StrByteAt`

- x86 returns `-1` out of bounds at `src/codegen_x86_64.rs:7171-7223`; CTFE/stdlib returns `-1` at `src/stdlib.rs:1503-1510`; trust returns `-1` at `src/trust.rs:902-912`.
- Memory returns `0` at `src/memory_oracle.rs:289`. The inspected reference and VM paths return `Unsupported` for this intrinsic at `src/reference_eval.rs:405-409` and `src/oracle_vm.rs:222-228`.

**Legacy owner decision**

Choose the authoritative evaluator/native behavior for direct `Index`, `SliceGet`, `SliceSet`, and `StrByteAt`, including which errors, exit codes, zero values, and argument effects are observable. Keep source-proven array accesses distinct from raw-SIR and slice cases.

**Certified owner decision**

Decide whether these forms are certifiable only when the selected evaluator and native backend agree, or whether they must be excluded/rewritten to a common checked form. Require runtime differential cases for the table rather than inferring behavior from missing arms.

## Documentation constraint relevant to all decisions

`docs/P4_VERIFICATION_STATUS.md:381-384` says side-effectful calls are not allowed as sibling operands in its supported plans and that different backend evaluation orders are not certified by selecting an arbitrary order. `docs/GUARDED_PAYLOAD_RELATIONS.md:95-131` documents specific pending-prelude guards but leaves general normalization and arbitrary sibling commutation unfinished. These documents support requiring an explicit owner decision; they do not resolve the discrepancies above.

## Requested next step

Obtain separate Legacy and Certified owner decisions for findings 1-8 and the bounds/load table. Implementation, test changes, and fixes require separate approval; this audit made no such changes.
