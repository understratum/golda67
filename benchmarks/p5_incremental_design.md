# P5 design: incremental == full on corpus (design only, no code)

Gate (from `docs/AGENT_COORDINATION.md`, wave P5): **"Incremental == full на corpus"**, owner A2
(transactional deltas, or a decision on fallback), dependency A3:P9, prerequisite "stable P2–P4".
Coordinator allows closing P5 with an accepted fallback (`docs/AGENT_COORDINATION.md`, sprint note).

Scope of this document: inventory of every path where a cached or incremental result can differ
from a full recomputation, two options, a recommendation with hour estimates, an adversarial corpus
plan, and explicit blockers. **No `src/` change.** Frozen files (`src/tiers.rs`, `src/sir_verify.rs`,
`src/sir_scope_confinement.rs`, `src/sir_layout.rs`, `docs/LINUX_FUTEX_V1_DESIGN.md`) are not touched.

Base: `main` at `d8d3767` (PR #198 merged). All line numbers below were read at this revision.
Cost numbers marked **measured** come from the code or from `benchmarks/o2_harness`; everything
marked **estimate** is not measured. No runtime probe of the cache divergences was run in this
package (see section 7, step 0).

## 1. Inventory: incremental and cached paths

"Full" means: the same input recomputed from scratch with no cache, no reuse, no shared state.

### 1.1 Per-function optimizer cache (`src/tiers.rs`)

| # | Item | file:line | Input | Key / invalidation | Divergence risk |
|---|---|---|---|---|---|
| I-1 | `INCREMENTAL_FUNC_CACHE`: process-global `Mutex<Option<FunctionCache>>` | `tiers.rs:364` | one `SirFunc` (pre-opt) | `fnv1a_hash_func` (`tiers.rs:366`) = FNV-1a 64 over `CACHE_SCHEMA`, `func`, `structs`, `tier`, `cpu`; bucket hit then **full compare** of `tier`, `cpu`, `structs`, `input` (`tiers.rs:314–319`) | **Low for input/tier/cpu/structs** (full compare, test `collisions_never_substitute_another_input`, `tiers.rs:846`). **Policy is not in the compare**: it is folded only into the hash (`tiers.rs:601`, `key ^ 0x9E37_79B9_7F4A_7C15` for Certified). Two policies share an entry for the same input whenever hashes coincide; the separation is probabilistic, not by equality. |
| I-2 | `pgo_weights` | `tiers.rs:406` (param of `optimize_program_with_tier_policy`) | PGO profile | Not in the key. Per-function path (`tiers.rs:581–675`) does not read it; it is used only in Phase D `pgo_branch::run_pgo_layout_and_switch_opt` (`tiers.rs:557`). | **None today** (by reading). Becomes a divergence the moment a per-function pass reads profile data. Needs an assertion, not only a comment. |
| I-3 | Phase C reassembly from cache (`cache_hit` → `incremental_cache_hits += 1`) | `tiers.rs:512–548` | `SirFunc` list after program-level phases | Program-level phases (futamura `tiers.rs:434–477`, supercompile `tiers.rs:479`, whole-program inline/ICF `tiers.rs:501`) run **before** the cache and are never cached. | **Low**: only per-function part is cached. But the cache sees functions after program phases, so cache hit rate depends on upstream phases (report differs cold/warm; output must not). |
| I-4 | Cache-hit report | `tiers.rs:604–606` (hit returns stored `SuperoptReport`), `tiers.rs:730` (`merge_report` sums `incremental_cache_hits`) | stored `rep` | Report is stored with the entry | **Medium**: the report is stored from the first compile. Fields that depend on policy (`p7_policy`) are not re-derived on hit; see I-1. Report differs cold vs warm by design (`incremental_cache_hits`). That difference must be declared, not hidden. |
| I-5 | Cache bounds and eviction | `tiers.rs:24–25` (`FUNCTION_CACHE_ENTRY_CAP 2048`, `FUNCTION_CACHE_BYTE_CAP 64 MiB`), `tiers.rs:321–343` (FIFO evict), `tiers.rs:344–362` (insert; refusal leaves cache unchanged) | — | Eviction is order-dependent (FIFO over process history) | **Medium for "exhaustion"**: under eviction, the same compile can be cold in one run and warm in another. Output must be independent of eviction; no test asserts this. Oversized entries are refused silently (`tiers.rs:345–346`); the function is still returned fresh (test `refused_entry_still_returns_fresh_compilation`, `tiers.rs:957`). |
| I-6 | Scoped-function bypass before cache | `tiers.rs:593–595` | `SirFunc` | `has_direct_capability` returns the function unchanged | **None**: cache is skipped entirely for that function. |

Notes on I-1: the cache is process-global. Two compilations in one process share it. The key
covers the function, so cross-program leakage is by design only if the key is exact. Required
invariant: `optimize(f, k) == optimize_without_cache(f, k)` for every `k = (policy, tier, cpu, structs)`.

### 1.2 STOKE rule cache (`src/stoke.rs`)

| # | Item | file:line | Key | Divergence risk |
|---|---|---|---|---|
| I-7 | `STOKE_CACHE: OnceLock<Mutex<HashMap<u64, CachedRule>>>` | `stoke.rs:14`, `:29` | `fingerprint_outputs(expr, vars)` (`stoke.rs:315`): FNV-style hash over **12 (1 var) or 36 (2 vars) sampled outputs** (`TEST_VECTORS`) | **Medium**: the key has no `cpu` and no `policy`. Hit path (`stoke.rs:380–391`) re-checks cost on the current `cpu` and `expressions_bv_equivalent` (`stoke.rs:264`, sampled, not a proof). So a hit is never *wrong* in the sampled sense, but it can be a *different* rule than the full search picks on this CPU: the full search returns the first candidate in fixed order that is cheaper on this CPU (`stoke.rs:394–412`), the cache returns the rule stored by an earlier compile (possibly on another CPU). **Hypothesis to verify in corpus.** |
| I-8 | Missing `notes.push` on hit | hit path `stoke.rs:380–391` vs miss path `stoke.rs:422–424` | — | **Confirmed by reading**: the miss path pushes `"STOKE superoptimizer + Alive2 validator: ..."` into `report.notes`; the hit path does not. Cold and warm reports differ in `notes` even with identical output. |
| I-9 | STOKE not gated by policy | `tiers.rs:648` calls `run_stoke_pass(&mut func, cpu, &mut rep)`; the signature has no `policy` (`stoke.rs:365`) | — | **Observation for P7 owner (not a cache bug)**: the STOKE rewrite is not admitted/refused by `Policy::Certified`, unlike the rules at `trust.rs:2515, 2530, 2559, 2850` (`if policy.is_certified() { false } …`). The cache inherits this. Decision needed: gate STOKE or document it as Legacy-only. |

### 1.3 Frontend Futamura projection cache (`src/frontend.rs`)

| # | Item | file:line | Key | Divergence risk |
|---|---|---|---|---|
| I-10 | `futamura_cache: HashMap<String, String>` (per frontend instance) | `frontend.rs:364`, init `:555` | `format!("{interp}:{mask:?}:{hash:016x}")` where `hash = StaticVal::fnv1a_hash_slice(static_vals)` (`frontend.rs:2245`, `futamura.rs:44`) | **HIGH (silent wrong code)**: the key is a 64-bit FNV-1a hash of the static values, and on lookup the cached target is returned **without comparing the static values** (`frontend.rs:2246–2248`). Two different static-value vectors with the same hash return the same specialization. FNV-1a is not collision-resistant, and the static values come from the source text, so an adversarial source can aim for it. The same hash also names the target (`__fut1_{interp}_{hash}`, `frontend.rs:2251`). No test forcing this collision was found in `src/` or `tests/`. |
| I-11 | Auto-projection key `auto:` | `frontend.rs:2272–2273`, insert `:2311` | `auto:{interp}:{mask}:{hash}` | **HIGH**, same as I-10 |
| I-12 | Lazy reuse without projecting | `frontend.rs:5883–5885` (skip scan), `frontend.rs:8142–8143` (lazy caller) | same key | **Medium**: whether a call is eager or lazy depends on whether an earlier call already created the target (history-dependent). Comments say this does not change declaration order or `@has_fn`. Needs a corpus check that eager and lazy produce identical binaries. |

### 1.4 Verified revisions and edit transactions (`src/verified.rs`)

| # | Item | file:line | Behaviour | Divergence risk |
|---|---|---|---|---|
| I-13 | `VerifiedRevision` = `Arc<RevisionData>` | `verified.rs:79–81` | immutable snapshot; `same_revision` = `Arc::ptr_eq` (`verified.rs:84`) | **Low**: identity only. |
| I-14 | `EditTransaction::program_mut` clones the whole baseline | `verified.rs:122–125` | any `&mut` invalidates the whole environment (documented, `verified.rs:121–122`) | **None for correctness**, but there is **no delta**: every commit is a full re-verify. Option A starts from zero deltas. |
| I-15 | `commit` re-verifies the full candidate | `verified.rs:128–133` (`VerifiedRevision::new` → `sir_verify::verify_program_with_stats`, `verified.rs:79–81`) | full | None (full is the reference). Cost, not divergence. |
| I-16 | `into_program` copy-on-write | `verified.rs:112–117` | `Arc::try_unwrap` or clone | **Low**: a shared snapshot is cloned, never aliased. |
| I-17 | Build path `compile → optimize → VerifiedRevision::new → for_target → emit` | `lib.rs:284–297` (and `lib.rs:973`) | single pass; `verification_stats` from the same revision | **None** (no reuse). |

### 1.5 Trust capsule and oracle reuse (`src/trust.rs`, `src/oracle_vm.rs`)

| # | Item | file:line | Behaviour | Divergence risk |
|---|---|---|---|---|
| I-18 | `vm_cache` built lazily on first case | `trust.rs:3873–3878` | `PreparedProgram::with_region` for baseline and candidate; reused across all cases | **Low**: region is constant for the capsule. A build error returns `CaseInconclusive` (`trust.rs:3876`), not Agree. |
| I-19 | Region capsule: inconclusive is not Agree | `trust.rs:3868–3869` (tree outcomes), `trust.rs:3882–3889` (VM outcomes; only `(Ok, Ok)` with all equal counts as agreed) | `Accept { agreed }` only when every case agrees | **Low** for exhaustion on the **capsule** path: fuel exhaustion is an `Err`, so it is Inconclusive, not Agree (`oracle_vm.rs:853–855`, `:863–866`). |
| I-20 | `PreparedProgram` (bytecode) | `oracle_vm.rs:77` (struct), `:447` (`new`), `:461` (`with_region`), `:503` (`execute`), `:518` (`replay_record`), `:530` (`execute_region`) | compiled once per program, executed per case with fresh `Scratch::default()` (`oracle_vm.rs:850–851`, `:861–862`) | **Low**: `Scratch` is fresh per execution (`oracle_vm.rs:850–851`, `:861–862`). |
| I-21 | Thread-local CALL_DEPTH without RAII | `trust.rs:100–103`, increment `:106–110`, early exit `:111–115` (sets depth back), **single** decrement `trust.rs:149` | depth counter per thread | **Medium (state leak)**: if `eval_func` unwinds (panic) before `trust.rs:149`, depth stays elevated. Later calls then return 0 immediately at `trust.rs:112–114` (`*steps = 0`), and the heap is never cleared again (`trust.rs:104`, clear only at depth 0). No `catch_unwind` exists in `src/` (checked), so only a host that catches panics can observe it. Fix: RAII guard. |
| I-22 | Thread-local interpreter heap | `trust.rs:1341–1346` (`INTERP_STR_HEAP`, `INTERP_SLICE_HEAP`), clear `trust.rs:1348–1351`, called only from `trust.rs:104` | handles are indices into the per-thread heap | Same as I-21: correct only while depth returns to 0. Handles from an old run must not survive a clear. |
| I-23 | Fuel exhaustion inside the tree interpreter returns a value | `trust.rs:119–121` (`if *steps == 0 { break 0; }`), `:162`, `:345`, `:362`, `:379`, `:1042` | Exhaustion is a `0` return; detection is by `steps == 0` at the top level (`trust.rs:72` `halted_by_fuel: steps == 0`, `trust.rs:85` `None`) | **Medium**: exhaustion is not a typed error inside the interpreter. Top-level callers check `steps == 0`, which also fires when a run ends with exactly 0 steps left (conservative, but it conflates "finished exactly" and "exhausted"). Corpus must cover the boundary `k-1, k, k+1` steps. |

### 1.6 Other process-global state (scan result)

`grep` for `static … Mutex|OnceLock|RwLock|Atomic|thread_local` in `src/` found, besides the
caches above: ID counters (`checked_arena.rs:7`, `dependent.rs:5`, `typed_ids.rs:35`,
`codegen_x86_64.rs:9209`, `frontend_v10_intrinsics.rs:588`, `lib.rs:1056`, `input_budgets.rs:776`),
CTFE depth counters (`frontend.rs:18`, `:244–247`), `trust.rs:100–103`, `trust.rs:1341`, and
`main.rs:38` (colour mode). ID counters are monotonic and must not reach any output
(`typed_ids.rs` owner stamps: a P3 concern). They are not cache entries and do not change results
unless some output depends on the numeric value; that dependency is not checked here.

### 1.7 Summary of risks

- **Silent wrong output possible**: I-10, I-11 (futamura hash without full compare).
- **Output may differ cold vs warm**: I-7 (cpu-blind STOKE key, unpredictable rule choice), I-12 (lazy vs eager reuse), I-5 (eviction order).
- **Report differs cold vs warm (declared, but not checked)**: I-4, I-8.
- **Policy separation only by hash**: I-1 (correct today by luck of hashing, not by equality).
- **State leak on unwind**: I-21, I-22.
- **Exhaustion is implicit**: I-23 (trust interpreter), safe on the capsule path (I-19).

## 2. Option A: transactional deltas with provable invariance

Idea: `EditTransaction` records the touched functions (`verified.rs:122`); commit re-optimizes and
re-verifies **only the dirty functions**, reusing the baseline `Arc` for the rest. Correctness
argument: the output of each function depends only on its input and on a declared, exact set of
inputs (structs, tier, cpu, policy). If that set is exact, the delta result equals the full result.

What it requires:
1. Per-function immutable storage: `CompiledProgram.funcs: Vec<Arc<SirFunc>>` (see P2 plan §4). **Blocked**: changes the type used by frontend, codegen and the oracle.
2. Program-level phases (futamura, supercompile, whole-program inline/ICF, PGO layout) are whole-program. They cannot be made incremental without a proof per phase. Today they are rerun in full, so the delta covers only Phase C (per-function).
3. A verifier delta (re-verify dirty functions + cross-function checks). **Blocked** by frozen `src/sir_verify.rs`.
4. The exact key of I-1 and I-7 (policy, cpu, pgo non-dependence), and the full-compare fixes of I-10/I-11.
5. The invariance proof, checked by the corpus in section 3 (not by proof alone).

Cost (estimate): 60–90 h of slices, of which most are blocked (sections 4–5). Benefit: fewer re-optimized functions on edit. Not measured.

## 3. Option B: accepted fallback (full recompute on any doubt) with a price metric

Contract: **a cache may only return a result that is byte-identical to the full recomputation of the
same input under the same `(policy, tier, cpu, structs)`.** Any doubt (key not exact, hash-only
match, unknown state, unwind, exhaustion in an uncertain place) makes the build recompute from
scratch. The price is the extra time and the lost cache hits, and that price is measured.

Concretely:
- B1. Make every key exact by **equality**, not by hash: add `policy` to `FunctionCache::lookup` compare (I-1); assert `pgo` is not read per function (I-2).
- B2. Remove the frontend hash-only reuse: store the static values in the map entry and compare them (I-10, I-11); keep the name, but the name is no longer trusted.
- B3. STOKE: add `cpu` to the fingerprint key, and emit the `notes` entry on hit too (I-7, I-8). If a per-CPU rule still differs from the full search, disable the cache.
- B4. RAII guards for `CALL_DEPTH` and the interpreter heap (I-21, I-22).
- B5. A typed exhaustion result inside the tree interpreter (I-23). Top-level callers still check it.
- B6. A **switch** `CachePolicy::{Use, Off}` (or a test-only override) so the corpus can run "full" and "incremental" in one process, and so a build can fall back to full on demand.
- B7. Price metric: per build, the count of cache hits, the count of fallbacks taken, and wall-clock ratio cold/warm/full, reported with `benchmarks/safety_pipeline_report.py` (it already reads `incremental_cache_hits`).

Why B is recommended:
- The coordinator explicitly allows closing P5 with an accepted fallback.
- B does not depend on P2 Arc storage or on P4 validity proofs. It needs only exact keys and a switch.
- The caches are performance features. Turning them off costs time, not correctness. Fallback is therefore safe to accept.
- A can be added later, when P2 and the P5 corpus show that the delta is worth it.

Cost (estimate, one owner, with the full gate per slice: full `cargo test --release --no-fail-fast`
≈ 70 min on 2 cores as measured in S5):

| slice | scope | hours (estimate) | frozen files touched |
|---|---|---:|---|
| P5-B1 | exact keys: policy in lookup, pgo assertion, unit tests for policy flip | 6 | `tiers.rs` (**frozen**) |
| P5-B2 | futamura: store and compare static values; forced-collision test | 8 | none (`frontend.rs` is S5/P3 zone: coordinate) |
| P5-B3 | STOKE: cpu in key, notes on hit, forced-collision test | 4 | none (`stoke.rs` not frozen) |
| P5-B4 | RAII for depth and heap; unwind test (test-only `catch_unwind`) | 3 | none (`trust.rs`: check ownership) |
| P5-B5 | typed exhaustion in tree interpreter; boundary tests | 5 | `trust.rs` |
| P5-B6 | `CachePolicy` switch; "full vs incremental" test entry point | 4 | `tiers.rs` (**frozen**) |
| P5-B7 | corpus runner and price report (section 4) | 14 | none (`benchmarks/`) |
| **total** | | **≈ 44 h** (range 30–60) | `tiers.rs` (frozen) is needed in B1 and B6 |

## 4. Adversarial corpus plan (incremental == full, byte-identical)

Definition of equality per build: (a) emitted bytes equal for every target; (b) `SuperoptReport`
equal except `incremental_cache_hits` (declared); (c) `sir_verify` stats equal; (d) `notes` equal
after B3; (e) verdicts of capsules equal.

### 4.1 Valid corpus (must be byte-identical)

Sources: `tests/*.rs` embedded programs, `examples/`, `benchmarks/o2_harness/tasks/{fib,sort,search,arx}`
(already byte-compared in S5 and O2), `benchmarks/golda_0*`. Count the programs in step 0 (not counted here).

Runs per program, same tier and target:
1. full (cache `Off`) vs cold (`Use`, empty cache) vs warm (`Use`, second compile in same process).
2. warm after **unrelated** compiles (cache filled by other programs; eviction forced with `FUNCTION_CACHE_ENTRY_CAP` lowered in a test build).
3. policy order: Legacy then Certified, and Certified then Legacy (catches I-1).
4. CPU: baseline vs native feature set (catches I-7).
5. tier: O0, O1, O2, O3 (O0 must not touch the cache).
6. PGO weights present vs absent (catches I-2).
7. eager vs lazy projection order (catches I-12): programs where the lazy caller comes before and after the eager one.

### 4.2 Stale-revision and target cases

- Commit after edit: `EditTransaction::commit` result vs fresh compile of the candidate (byte-equal). Baseline revision unchanged (`same_revision` true, bytes equal).
- Same function name, different body (I-10 by name): the target must differ. Required: names are not identities.
- Same body, different struct layout: the key must miss (I-1 structs compare).
- `for_target` on a second target after commit: bytes equal to a fresh compile for that target.
- Scoped (direct-capability) function: never cached (I-6), bytes equal.

### 4.3 Forced collisions (adversarial, test-only injection)

- Futamura: force `fnv1a_hash_slice` equal for two different static-value vectors (test seam); the frontend must not reuse the first target (I-10, I-11). Expected: two targets, distinct names, bytes equal to full.
- STOKE: force the fingerprint equal for two expressions with different rules; the hit must be re-validated and must not change output (I-7).
- FunctionCache: already covered (`tiers.rs:846`); add a policy-only collision (same input, different policy, same hash) (I-1).

### 4.4 Exhaustion and inconclusive: never Agree

- Boundary fuel for each engine: `k-1`, `k`, `k+1` where `k` = steps to finish (tree `reference_eval::evaluate_region`, bytecode `oracle_vm::execute_region`, trust `eval_sir_program`). Expected: exhausted → Inconclusive/Deny; finished → same value everywhere.
- Fuel exhausted on **one side only** (baseline or candidate) in a region capsule: must be `CaseInconclusive`, never `Accept` (I-19).
- `ResourceLimit` in `PreparedProgram` builder (`oracle_vm.rs` builder `label`/`emit`): capsule must deny, not accept.
- Exhaustion in trust `eval_func` (`trust.rs:119`): top-level result must report `halted_by_fuel`, and `eval_pure_sir_func` must return `None` (I-23).
- Exhaustion must not turn into a cache entry: an exhausted compile is not stored (check in B1 tests).
- Depth limit `> 96` (`trust.rs:111`): result must not be cached and must not Agree.

### 4.5 Unwind and state

- Panic inside `eval_func` (test-only, via `catch_unwind` in the test, not in `src/`), then a normal evaluation in the same thread: result must equal a fresh-thread evaluation (I-21, I-22). Expected to **fail today** (documented, to be fixed by B4).
- Two evaluations in one thread vs two threads: equal results.

### 4.6 Pass/fail rule

- Any byte difference for a valid program, any Agree on an exhausted/inconclusive case, any cache-induced `notes` or verdict difference: **FAIL**, no waiver.
- A declared difference (`incremental_cache_hits`) is recorded in the report, not used as a pass criterion.
- Report: counts of cache hits, fallbacks, Agree, Inconclusive, Deny, per program. Exhaustion counts are reported separately (they must never be folded into Agree).

## 5. Explicit blockers (must close before implementation)

1. **Frozen files.** `src/tiers.rs` (B1, B6, and any delta in Option A) and `src/sir_verify.rs` (verifier delta in Option A) are on the futex-gate list. An unfreeze decision is required first. Option B needs only `tiers.rs` (B1, B6); the other slices are outside the frozen set.
2. **P2 (sealed boundaries).** `EditTransaction::program_mut` still invalidates the whole environment (`verified.rs:122–125`), and the per-function `Arc` storage decision (`benchmarks/p2_sealed_boundaries_plan.md` §4) is open. Option A needs it. Option B does not, but B's "delta" language must not be used until P2 decides it.
3. **P4 (validity).** Cached outputs are trusted as valid SIR only if the corrupt-IR corpus is closed. Any hole in P4 becomes a hole in the cache.
4. **P3 (typed IDs).** `FuncId`/`SlotId` in cache keys and in the futamura key would remove the string-hash keys (I-10, I-11). Full typed keys belong to P3 consumers, so B2 should use the P3 handle when it exists; until then, B2 stores the full static values.
5. **P7 (policy).** STOKE is not policy-gated (I-9). The owner of P7 must decide gate or document before B3 claims parity between Legacy and Certified.
6. **Coordinator decisions.** Accept Option B as the P5 closure (allowed by the coordination doc) or require Option A. Approve the price metric as the sign-off value.
7. **Measurement not yet done.** The divergence hypotheses I-7 and I-12 are hypotheses. Step 0 of section 6 must confirm or reject them before B3 and B2 are scheduled.

## 6. Next steps (after acceptance of this design)

0. Probe, outside `src/` (e.g. a scratch crate in `/tmp` against the repo, or a test file): cold vs warm compile in one process for 6–8 programs at O2/O3; record bytes and the report fields. This confirms or rejects I-7 (notes, rule choice) and I-12 (eager/lazy).
1. B1 + B6 (needs unfreeze of `tiers.rs`).
2. B2 with forced-collision test.
3. B3, B4, B5.
4. B7: corpus runner and price report; run the corpus; attach the table to the PR.
5. Gate: full `cargo test --release --no-fail-fast`, byte-compare of the O2 harness binaries, frozen files byte-equal to `main`.

## 7. Status

- P5 implementation: **not started**. This document is the design only.
- Recommendation: **Option B (accepted fallback with price metric)**, after acceptance by the coordinator.
- Highest-priority findings: I-10/I-11 (silent wrong specialization possible on hash collision), I-21/I-22 (state after unwind).

## 8. Decision packet before B1/B6 (doc-only; addendum requested by coordinator after PR #199)

Status: **decision needed from the coordinator. No code in `src/`, no frozen file touched.**
Base: `main` at `ef69aed`. Receipts (run on this branch after merging `ef69aed`):

```
git diff --quiet origin/main -- src/tiers.rs src/sir_verify.rs src/sir_scope_confinement.rs src/sir_layout.rs docs/LINUX_FUTEX_V1_DESIGN.md && echo "frozen == origin/main"
  -> frozen == origin/main
git diff --quiet origin/main -- src/futamura.rs src/trust.rs src/frontend.rs src/stoke.rs && echo "futamura/trust/frontend/stoke == origin/main"
  -> futamura/trust/frontend/stoke == origin/main
```

### 8.1 Frozen status (what the freeze list covers)

No machine-readable frozen list exists in the repository (grep of `docs/`, `.github/`, `selfhost/`,
`benchmarks/` for "frozen"/"заморож" finds only unrelated prose). The freeze set used for this
decision is the futex-gate list from the task: `src/sir_verify.rs`, `src/sir_scope_confinement.rs`,
`src/tiers.rs`, `src/sir_layout.rs`, `docs/LINUX_FUTEX_V1_DESIGN.md`. Coordinator should confirm this list.

| file | frozen? | relevance to B1/B2/B3/B4/B5 |
|---|---|---|
| `src/tiers.rs` | **yes** | cache struct, lookup, key, insert: I-1, I-2, I-4, I-5 (see 8.2) |
| `src/futamura.rs` | no | hash function `StaticVal::fnv1a_hash_slice` at `futamura.rs:44` (I-10 key source). Changing the hash alone does not remove the defect (no equality compare at the use site). |
| `src/trust.rs` | no | CALL_DEPTH `trust.rs:100–115, :149`; heap `:1341–1351`; exhaustion `:119–121`; region capsule `:3873–3889`; `check_function_capsule` `:1116`; `admit_capsule` `:1117`. B4 and B5 need no seam. |
| `src/frontend.rs` | no (hot file per coordination doc) | I-10 key and reuse `:2245–2248`, target name `:2251`; I-11 `:2272–2273`, name `:2294`, insert `:2311`; lazy reuse `:5883–5885`, `:8142–8143`. Fix needs no seam. Ownership: S5/P3 zone, so B1 must notify that owner. |
| `src/stoke.rs` | no | I-7/I-8: cache `:14`, `:29`; key `:315`; hit `:380–391`; miss notes `:422–424`. Fix needs no seam. |

**Conclusion:** freezing changes B1 in exactly one place: the per-function cache in `src/tiers.rs`
(I-1 policy compare, and the B6 switch if it is kept). I-10/I-11 (frontend), I-7/I-8 (STOKE), I-21/I-23
(trust) and the forced-collision seams for futamura and STOKE can all proceed in non-frozen files.

### 8.2 Options for the `tiers.rs` seam

Cache structure as read at `main`: `struct CacheEntry` `tiers.rs:27–34` (no policy field);
`FunctionCache::lookup` `tiers.rs:314–319` compares `tier`, `cpu`, `structs`, `input` only;
`static INCREMENTAL_FUNC_CACHE` `tiers.rs:364`; `fnv1a_hash_func` `tiers.rs:366–379`;
call site `tiers.rs:596` (hash), `:601` (Certified XOR), `:604` (lookup); insert `tiers.rs:674–675`;
test helper `entry()` `tiers.rs:769–772`; collision test `tiers.rs:846–858`.

**(a) Pure hash function for cache-policy outside the frozen module.**
- What moves: only `fnv1a_hash_func` (`tiers.rs:366–379`) into a new non-frozen module (e.g. `src/cache_key.rs`), and the call at `tiers.rs:596` is changed to call it. The call site is inside `tiers.rs`, so the diff still touches the frozen file (1 line + removing 14 lines).
- What it fixes: the hash *derivation* only.
- What it does NOT fix: I-1. `lookup` still does not compare policy, so policy separation stays probabilistic. The seam is therefore not sufficient on its own.
- Risk: low. Output bytes unchanged (same hash for same inputs if the function is moved verbatim).
- Byte change against `main`: `tiers.rs` loses 14 lines and gains 1; new file `src/cache_key.rs` (about 15 lines).
- Verdict: **insufficient alone**; can be added on top of (b) if we want the hash in a separate module. Not recommended as the only step.

**(b) Unfreeze only the seam (hunk-limited relaxation).**
Allowed hunks, all in `src/tiers.rs` on `main` line numbers (no other line may change):

| hunk | lines on main | change | why it is safe |
|---|---|---|---|
| H0 | `tiers.rs:7` (imports) | add `use crate::trust::Policy;` | type only |
| H1 | `tiers.rs:27–34` | add field `policy: Policy` to `CacheEntry` | `Policy` is `Copy, Eq` (`trust.rs:2268`); no heap, so `RetainedHeapSize` (`tiers.rs:271–277`) unchanged |
| H2 | `tiers.rs:314–319` | `lookup(...)` gets `policy: Policy`; add `slot.entry.policy==policy` to the closure | removes the probabilistic separation (I-1) |
| H3 | `tiers.rs:604` | pass `policy` to `lookup` | 1 line |
| H4 | `tiers.rs:674–675` | `CacheEntry { ..., policy, ... }` | 1 line |
| H5 | `tiers.rs:769–772` | test helper `entry()` gets `policy: Policy::Legacy` | test only |
| H6 | `tiers.rs:846–858` (tests block, after the existing collision test) | new test: same input, different policy, forced equal hash → lookup misses | test only |

- Keep the Certified XOR at `tiers.rs:601` unchanged: it only partitions buckets, and H2 makes it no longer load-bearing for correctness. Keeping it avoids an extra hunk.
- Byte-level effect against `main`: about 25 added or changed lines in 7 hunks. The compiled output of any program is unchanged, because for non-colliding hashes the new compare is always true (same policy goes to the same bucket). This is what the B2 corpus must confirm by bytes, not by argument.
- Mechanical gate for the relaxation (receipt in the PR body):
  `git diff -U0 origin/main -- src/tiers.rs | grep '^@@'` must show only hunks inside H0–H6 ranges, and `git diff --stat origin/main -- src/tiers.rs` must match the number of changed lines in the table above. Any other frozen file: zero diff.
- Verdict: **recommended** if the coordinator accepts a hunk-limited relaxation for `tiers.rs` only.

**(c) Temporary bypass without touching frozen files.**
- Copy the uncached pipeline into a new non-frozen module and route `lib.rs` compilation through it. The per-function body is `tiers.rs:581–677` (about 95 lines), and Phase C is inside `optimize_program_with_tier_policy` (`tiers.rs:402–`, about 150 lines of phases A–D), so the copy is about 250 lines.
- Covers only the `lib.rs` path. Direct callers of `tiers::optimize_program_with_tier_policy` (tests, examples) still use the cache.
- Risk: **drift**. Two pipelines must stay identical; the gate would need a byte-compare of both paths on every change.
- Byte change against `main`: `lib.rs` changes (routing), `tiers.rs` 0 lines, new module about 250 lines.
- Verdict: **not recommended**. It is larger than (b) and leaves the defect in the code that other callers use.

### 8.3 B6 switch (`CachePolicy::{Use, Off}`)

Not needed for B2. The "full" reference in the B2 corpus is a **fresh child process** (cold cache by
construction), which requires no seam. If the coordinator still wants a switch, it needs one more
`tiers.rs` hunk (a static flag checked at `tiers.rs:596`). **Recommendation: defer B6**; cold-child reference
is enough for the byte gate. This removes H7 from the relaxation.

### 8.4 Forced collisions: which need seams

- FunctionCache policy collision: needs H6 (test in `tiers.rs`, under (b)).
- FunctionCache input collision: already covered (`tiers.rs:846–858`, existing test, no seam).
- futamura static-value hash (I-10/I-11): needs a `#[cfg(test)]` override of `fnv1a_hash_slice` in
  non-frozen `src/futamura.rs:44`, or a constructed collision. Constructed FNV-1a 64 collisions are not
  feasible in test time for this key (no short construction found). **Seam in non-frozen `futamura.rs`**.
- STOKE fingerprint collision (I-7): needs a `#[cfg(test)]` override of `fingerprint_outputs` (`stoke.rs:315`). **Seam in non-frozen `stoke.rs`**.

### 8.5 Recommendation and what is needed from the coordinator

1. Accept **(b)**: unfreeze of `src/tiers.rs` limited to hunks H0–H6 with the mechanical gate in 8.2.
2. Accept **defer B6** (cold child process is the full reference).
3. Accept that I-10/I-11, I-7/I-8, I-21/I-23 and their forced-collision seams are in non-frozen files and proceed without freeze relaxation (I-10/I-11 need a notice to the frontend owner, since `frontend.rs` is a hot file).
4. Confirm the freeze list (8.1), because no machine-readable list exists.

Estimated effort (estimate, not measured): (b) relaxation and B1 `tiers.rs` hunks, about 6 h (already in the B1 slice).

## 9. Corrections after sync to `main` 78bb04d and B2 measurements (doc-only)

Found while preparing the B2 corpus. Sections 1–8 are kept as written for traceability; the items below supersede them.

### 9.1 Line references that moved on `main` 78bb04d

| item | was (sections 1–8, at `ef69aed`) | now (at `78bb04d`) | note |
|---|---|---|---|
| `tiers.rs` cache block (`CacheEntry`, `lookup`, `INCREMENTAL_FUNC_CACHE`, `fnv1a_hash_func`, key/lookup/insert, `entry()`, collision test) | `:27`, `:314–319`, `:364`, `:366–379`, `:596/601/604`, `:674`, `:769–772`, `:846–858` | same lines up to 735; after 735 shifted by +1: `entry()` `:770`, collision test `:847` | `tiers.rs` gained one line at 735 (`merge_report`). H0–H5 unchanged; H6 moves to the test block at `:847`. |
| `trust.rs` `vm_cache` / region capsule | `:3873–3889` | `:4631–4650` | moved with the new capsule code |
| `trust.rs` `check_function_capsule` | cited as `:1116` (that was the **call** site) | definition `:3985`; call site `:1116` | corrected |
| `trust.rs` `admit_capsule` | `:1117` (call site) | definition `:2315`; call site `:1117` | corrected |
| `trust.rs` `clear_interp_slice_heap()` call sites | `:104` only | `:104` and **`:2554`** (expression capsule `run` closure) | new call site on `main`; B4 must keep it consistent with the depth guard |
| `frontend.rs` futamura cache key | `:2245–2248` | `:2244–2248` | +1 at the top of the function |

### 9.2 New defect sites found on `main` 78bb04d (same class as I-10 / I-11)

Name-based reuse, no value comparison. The name carries a 64-bit FNV-1a hash of the static values,
and an existing function with that name is reused without comparing its static values:

| id | file:line | mechanism |
|---|---|---|
| I-13 | `src/frontend.rs:5931–5933` | `__fut2_{sig}_{hash}` (`fnv1a_hash_slice(&[static_value])`): `if !self.fn_sigs.contains_key(&target) { return false; }` then reuse. Lazy/skip path. |
| I-14 | `src/frontend.rs:17304–17306` | `__fut2_{orig_sig}_{hash}`: `if !self.fn_sigs.contains_key(&target_fn)` → skip compilation and reuse existing name. |
| I-15 | `src/frontend.rs:17389–17391` | `__fut3_{interp}_{hash}`: same pattern as I-14. |

Consequence: a hash collision between two different static-value vectors makes the second projection
silently reuse the first one. This is the same silent-wrong-specialization class as I-10/I-11.
**B1 scope must include I-13..I-15**, not only I-10/I-11. The fix is the same: compare the static values
stored with the name, or key by the full value, not by hash.

### 9.3 Corrected reading of I-23 (measured in B2)

Section 1.5 (I-23) claimed that `halted_by_fuel` (`steps == 0`) also fires when a run ends with exactly
0 steps left. **The B2 measurement does not reproduce this** on the probe program (`while` loop, 20
iterations): `eval_sir_program` with `max_steps = k-1` reports `halted_by_fuel = true`, and with
`max_steps = k` (exact finish) reports `false`, return value correct. The conflation remains a
**latent** risk (the flag is a plain `steps == 0` test), but it is **unverified**, so I-23 is downgraded
to low. The corpus test `p5_fuel_boundary_never_agrees_when_exhausted` records the measured values.

### 9.4 Facts from the B2 corpus (see `benchmarks/p5_b2_corpus_report.md`)

- Certified at O3 returns E0904 ("bounded capsule translation inconclusive under certified policy") for
  5 of the 8 corpus programs in every configuration tested (20 of 256 configurations). This is recorded as
  a fact about current behaviour; it is not an incremental-cache defect (cold and warm agree).
- Golda requires callees to be declared before use (E0012). The "declaration order" program in the corpus
  therefore exercises a diagnostic, not the eager/lazy projection path. **Eager/lazy coverage is still a gap**;
  a valid lazy-template source is needed (not found in this package).
- I-21 (CALL_DEPTH after unwind) is confirmed as an executable FAIL: after a panic at depth ~90, a clean
  depth-20 evaluation returns `None` instead of `Some(19)` (test `p5_unwind_in_interpreter_does_not_poison_thread`, ignored).

## 10. B1 closed: seams and exact identities (doc addendum after the B1 PR)

Implements the approved option (b) from section 8 and the fixes for I-1, I-7, I-8, I-10/I-11, I-13..I-15.
Gate receipts (B2 corpus on the B1 head, full suite, compile-time N=5) are in the PR body, not repeated here.

### 10.1 What changed

- **I-1 (policy in the per-function cache), `src/tiers.rs`.** Hunks H0–H6 only, as listed in 8.2:
  `use crate::trust::Policy`, field `policy` in `CacheEntry`, `lookup_with_policy` compares it, the call site
  and the insert pass the real policy. The Certified XOR at the key is unchanged. The `lookup` shorthand
  with Legacy is `#[cfg(test)]`, so ~20 existing test call sites do not change. Test H6
  `forced_collision_across_policies_never_substitutes` forces equal bucket hashes.
- **I-10/I-11 and I-13..I-15 (Futamura cache), `src/frontend.rs`.** Every reuse is keyed by
  `kind:name:static_mask:static_values` (kinds `fut1`, `auto`, `fut2`, `fut3`). The 64-bit FNV hash no longer
  decides reuse; it only seeds the readable target name. A name already owned by a different static tuple gets
  a numeric suffix (`fresh_futamura_target_name`). Lazy predicates build the same key. The `__fut2_` predicate
  derives its mask as `[true, false, ...]`, which is exactly the `static_param_indices == [0]` it checks.
- **I-7 (STOKE key), `src/stoke.rs`.** The key is `StokeKey { fingerprint, cpu }`. A hit still re-checks cost
  and bitvector equivalence on the current expression.
- **I-8 (STOKE notes on hit), `src/stoke.rs`.** A hit pushes the same `STOKE_NOTE` as a miss.

### 10.2 Test-only seams (compiled out of production)

- `futamura::test_seams::ForcedStaticHash`: forces `StaticVal::fnv1a_hash_slice` on the current thread.
- `stoke::test_seams::ForcedFingerprint`: forces `fingerprint_outputs` on the current thread.
- Both are RAII guards that restore the previous value. Production bodies are unchanged.

### 10.3 Negative controls (the tests must fail on the old behaviour)

- Forced collision, first/second/third projection (`__fut1_`, `__fut2_`, `__fut3_`): with the `origin/main`
  frontend, all three fail with `left: 1212, right: 1213`. With the fix they pass.
- STOKE notes on hit: removing the hit note makes `cache_hit_reports_the_same_notes_as_the_miss` fail
  (`left: []`).

### 10.4 Open items after B1 (not closed here)

- **I-7, policy part.** `run_stoke_pass` receives no policy (call site `tiers.rs`, outside the approved hunks),
  and `stoke.rs` never reads one. The STOKE output is therefore policy-independent today, and the key omits
  policy. Adding it needs a change to the call site, which is a decision for the coordinator.
- **Auto-projection (`__autofut_`).** The key is exact by construction. No forced-collision test was added,
  because it needs a while-loop interpreter fixture that was not in scope. This is a gap, stated here.
- **I-21 (unwind, `CALL_DEPTH`)** stays a known FAIL under `#[ignore]`; the fix belongs to B4.
- **I-23** stays low, per section 9.3.
- **B6** stays deferred (section 8.3). **Eager/lazy coverage** stays a gap (section 9.4).
