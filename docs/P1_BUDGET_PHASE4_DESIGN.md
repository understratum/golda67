# P1 budget hardening — Phase 4 design proposal

## Status and scope

This is a **design-only proposal**, not an implementation or an approval of numeric limits. It covers the remaining whole-program, optimization/cache, code-generation/oracle, and recursive-helper findings R17–R29 in `benchmarks/p1_budget_audit.md`.

The main SIR verifier traversal (R22) and VM instruction-emission traversal (R23) already have narrow counted budgets; those labels do not bound the separate helper passes. Phase 2’s input and process changes do not close these rows. This document does not edit `src/sir_verify.rs`, `src/tiers.rs`, `src/whole_prog.rs`, `src/async_safety.rs`, `src/hw_safety.rs`, `src/stoke.rs`, or the code generators/oracles. The related design-only B2/P5 handoff is in `docs/P1_BUDGET_B2_P5_DESIGN.md`.

## Accounting contract

Use a program/compile-invocation budget with explicit byte, node, work, depth, allocation, and emitted-output counters. Charge each pass against the shared remaining budget before cloning, allocating, recursively walking, or emitting. A pass must not reset the budget merely because it starts a new snapshot, worker, cache lookup, or verification round.

The design must distinguish:

- per-call local limits from aggregate invocation limits;
- input size from amplified output and retained cache bytes;
- checked arithmetic/overflow failures from ordinary optimization rejection;
- fail-closed resource diagnostics from `Unknown`-as-valid verification behavior, which remains forbidden.

## Required design changes (not yet implemented)

1. **Whole-program rewriting and inlining.** Add shared work/depth/output accounting to tail-call rewriting, ICF fingerprint construction, inlining, and repeated reachability scans. Check the next operation before cloning a function or growing the output program. Callee cost guards remain secondary local checks.
2. **Optimization pipeline and cache.** Account for snapshots, phase clones, repeated verification, and worker results in one invocation budget. Retain the existing cache entry-count cap only as a local rule; add an aggregate retained-byte budget covering input functions, output functions, structs, CPU data, and reports. Define invalidation and insertion behavior on budget exhaustion without silently recomputing into an unbounded path.
3. **Recursive verification and safety helpers.** Give shared-address worklists, async/await collection, IRQ-safe walkers/cycle searches, `@max_stack_bytes` DFS, and STOKE evaluation/probes a common node/work/depth budget. STOKE’s static fingerprint cache also needs an entry/byte bound; repeated per-await rescans must be charged rather than hidden.
4. **Repeat allocation and emission.** Charge repeat elements and bytes before `ArrayRepeat` construction in the frontend, memory oracle, legacy interpreter, and related paths. Add output/work accounting to verified code generation, especially per-element AArch64/RISC-V emission loops. Do not treat x86’s constant-size `rep stos` as evidence that other targets are bounded.
5. **Verification receipts.** A verified revision must not bypass the resource budget. Receipt validation may check structural invariants, but it must not reset work/output counters or authorize an unbounded repeat emission.

## Adversarial acceptance corpus

The eventual implementation must include tests for:

- deep call graphs and recursive SIR worklists at exact and over-limit boundaries;
- many awaits and repeated IRQ-safe cycle searches;
- whole-program inlining/rewriting that amplifies functions or emitted bytes;
- cache growth with large per-entry inputs/outputs/reports, including insertion and invalidation on exhaustion;
- huge repeat lengths in the memory oracle and legacy interpreter;
- non-x86 repeat emission and verified-codegen output beyond the budget;
- differential full-vs-incremental results on a valid corpus, with no `Unknown`-as-valid fallback.

Every over-limit case must produce a stable resource diagnostic and must not panic, OOM, stack exhaustion, or silently skip verification. Use small injected limits for fast tests and reserve owner-value boundary tests for explicitly approved figures.

## Owner decisions and validation gate

No new numeric defaults are proposed by this document. The owner must approve the budget defaults and the affected file slices. In particular, `src/sir_verify.rs` remains gated on the agent-1 schema work and the requested owner signal; B2/cache implementation also remains blocked by the coordination rules and PR #163.

After approval, run focused adversarial and differential tests, the full `cargo test` suite, and CI. This design alone is not evidence that Phase 4 is complete.

## Phase 4a implementation addendum

### Scope and accounting contract

Phase 4a closes the frontend/import half of the invocation-accounting work.  It
uses one outer `InvocationBudget` for a source or file compilation.  Clones of
that value continue to share the same `Arc<BudgetState>` and mutex-protected
counters; importing a module does not construct another budget.

Local imports retain the existing depth-first bundling and `visited` behavior.
The entry module and each newly visited imported module are charged once in
`ImportState::register_module`.  A repeated import or an import back-edge is
skipped before registration, so it cannot amplify source, token, AST/type, or
CTFE accounting.  The bundled buffer is then lexed through the existing
`Lexer::new_shared_with_budget` path: its bytes were already charged as raw
module input, while token charging remains in the lexer.  Std-module and macro
nested lexers likewise retain the compiler's budget clone.  Frontend AST/node
checks, budget-aware type layout traversal, and the CTFE `tick_fuel` path all
use that same compiler budget.  The legacy per-evaluation fuel remains only a
compatibility guard; it never resets the invocation CTFE counter.

The file APIs now have budget-aware counterparts for compilation, output-path
compilation, disassembly, and test-runner compilation.  Their unsuffixed forms
create one `InvocationBudget::new_for_imports()` per file invocation and delegate
to those counterparts.  Direct source entry points retain their existing
single-buffer source accounting.

### Constants and limit rationale

- New alias: `INVOCATION_IMPORT_SOURCE_MAX_BYTES` in
  `src/input_budgets.rs`, defined as `IMPORT_AGGREGATE_MAX_BYTES` (64 MiB).
  This is not a new numeric allowance.  Raw module input and the bundled lexer
  buffer are different quantities; charging both would double-count a valid
  program.  The alias keeps the raw-module ceiling exactly equal to the existing
  aggregate import ceiling, not above it.
- Existing Phase 3 ceilings remain unchanged: `INVOCATION_MAX_TOKENS` (8,000,000),
  `INVOCATION_MAX_AST_NODES` (4,000,000, shared with type traversal),
  `INVOCATION_SOURCE_MAX_BYTES` (16 MiB for a direct source buffer),
  `CTFE_MAX_WORK_UNITS` (20,000,000), and the existing macro/allocation limits.
- `new_for_imports` selects the alias for the raw-module source counter.  The
  existing per-file, aggregate-source, bundled-output, module-count, and depth
  checks remain in the import bundler.  Length additions and conversions use
  checked arithmetic; resource failures remain sticky `E0905` diagnostics.

### Aggregation points

Line numbers below identify the implementation sites in this addendum's
revision; the PR body repeats the final values.

| Concern | Site |
|---|---|
| Raw import-source alias and import invocation constructor | `src/input_budgets.rs:31`, `:227-230`; charge helpers at `:366`, `:429`, `:453`, `:472` |
| One budget cloned into import state, not one per module | `src/lib.rs:487-560`, `:604-650` (`ImportState::budget`, `bundle_local_imports_with_budget`) |
| Unique module source charge and repeated/cyclic suppression | `src/lib.rs:517-545`, `:662-734` (`ImportState::register_module`, `bundle_local_imports_inner`) |
| Precharged bundled-buffer lexer selection | `src/frontend.rs:454-510` (`with_cpu_and_tier_and_precharged_budget`, lexer construction) |
| Shared token charging and nested shared lexers | `src/lexer.rs:158-180`, `:423`; `src/frontend.rs:621-635`, `:12388-12390` |
| Shared AST/type traversal | `src/frontend.rs:12538-12546`; `src/ast.rs:398-435`, `:525-568`, `:817-884` |
| Shared CTFE work | `src/frontend.rs:20844-20853`, `:20927-20965` (`eval_std_comptime`, `eval_sir_fn`, `tick_fuel`) |
| Budget-aware file entry points | `src/lib.rs:771-810`, `:850-880`, `:912-930`, `:1011-1032` |

### Foreign-site inventory (future accounting only)

The following sites are inventory for later optimizer, verifier-helper,
cache, oracle, and code-generation work.  **No file in this table is edited by
Phase 4a.**  Each future implementation must charge before the corresponding
allocation, clone, recursive walk, cache insertion, or emission and must preserve
fail-closed `E0905` behavior rather than treating an optional fallback as proof.

| Audit area | Foreign sites and future accounting need |
|---|---|
| R17 shared-address/repeated scans | `src/sir_verify.rs` shared-address worklists; `src/whole_prog.rs:143-280` inliner and `:936-958` reachability scans. Charge worklist growth and each repeated scan. |
| R18 async/await collectors | `src/async_safety.rs:32-156` await collection, `:159-292` slot collection, `:294-370` public entry points. Share node/depth accounting across per-await rescans. |
| R19 IRQ-safe walkers/cycles | `src/hw_safety.rs` expression/statement walkers and `find_call_cycle` (`:1332-1577`). Charge recursive walkers and every cycle search. |
| R20 max-stack DFS | `src/hw_safety.rs:1580-1664` `compute_max_stack_bytes` and `dfs_stack`. Charge DFS nodes and depth before recursive descent. |
| R21 STOKE evaluation/probes/cache | `src/stoke.rs:29-138` evaluator/cache, `:218-313` probes/equivalence, `:365-429` synthesis/pass. Bound recursive work and static cache entries/bytes. |
| R22 verifier traversal/receipts | `src/sir_verify.rs:148-253` counted main traversal and `:181-253`, `:518-641` entry/target checks. Keep helper passes and receipt validation from resetting invocation work. |
| R23 VM instruction emission | `src/oracle_vm.rs:12-30`, `:75-105`, `:237-254`. The existing local instruction budget must not become a fresh per-program allowance when integrated with invocation accounting. |
| R24 whole-program rewriting/inlining | `src/whole_prog.rs:14-57` pipeline, `:60-107` tail-call rewrite, `:108-142` ICF, `:143-754` inlining/substitution. Charge clones, amplified output, and reachability work before mutation/allocation. |
| R25 optimization snapshots/workers | `src/tiers.rs:402-580` snapshots, phase clones, repeated verification, and worker results; `src/ssa_opt.rs` and `src/superopt.rs` pass drivers need the same future shared-work treatment. |
| R26 incremental cache | `src/tiers.rs:281-365` retained-size/lookup/insert and `:581-675` cached function path. Account for retained input/output/struct/CPU/report bytes and define exhaustion behavior without silent recomputation. |
| R27 verified emission | `src/codegen_x86_64.rs:140`, `:3747-3765`, `:4517-4520`; `src/codegen_aarch64.rs:27-32`, `:757-762`; `src/codegen_riscv64.rs:28-33`, `:612-617`; `src/verified.rs:23-31`, `:79-135`. Charge output/work before repeat emission and do not let receipts bypass it. |
| R28 memory-oracle repeats | `src/memory_oracle.rs:48`, `:203`, `:247`. Charge repeat elements/bytes before `vec![value; len]` and binding. |
| R29 legacy interpreter repeats | `src/trust.rs:49-92`, `:153-178`, `:416` and related expression evaluation. Charge repeat construction before allocation; caller fuel is not a substitute. |

### Validation record

The required gates completed successfully with Rust/Cargo 1.88.0:

- `cargo test --test phase3_budget_tests -- --nocapture`: **40 passed, 0 failed**.
- `cargo test --lib phase3 -- --nocapture`: **19 passed, 0 failed**.
- `cargo test --lib phase4 -- --nocapture`: **1 passed, 0 failed**.
- `cargo test --test compiler_tests -- --nocapture`: **146 passed, 0 failed**.
- `cargo test --lib -- --nocapture`: **204 passed, 0 failed**.

The valid-program differential used an archived copy of the exact pre-Phase-4a
revision `c7bbb9505f430c6fecca83b99abc7b76b6c505c5`, compiled the same fixtures
through both libraries, and compared the complete artifact byte vectors (not
only lengths or hashes).  Its verbatim result was:

```text
direct source: 880 bytes identical
multi-module: 928 bytes identical
repeated/cyclic imports: 976 bytes identical
```

The complete command logs are retained in `/tmp/golda-phase4a-gate-*.log` and
`/tmp/golda-phase4a-differential-verbatim.log`; the PR body includes the
verbatim test-output sections.  Existing unrelated compiler warnings were not
changed by this phase.

## Phase 4b implementation addendum

### Scope and accounting contract

Phase 4b hardens the frontend, owned-value, diagnostic, and compile-time
regex/allocation paths which were identified after Phase 4a.  It does **not**
implement or close the R17–R29 optimizer, verifier-helper, cache, memory-oracle,
legacy-interpreter, or code-generation findings in the inventory above; those
files remain foreign to this change.  The implementation does not introduce a
new numeric default or authorize a new phase of whole-program optimization.

The same `InvocationBudget` is shared by nested lexers, speculative parser
scans, CTFE evaluation, regex compilation/matching/generation, perfect-hash
construction, and import compilation.  Charges are made before the corresponding
owned allocation, clone, recursive traversal, or emission.  Resource failures
are sticky and become the stable `E0905` diagnostic; an ordinary syntax error or
an optional speculative fallback cannot hide a resource failure.

### Implemented hardening

- `src/ast.rs`: comptime struct field-tuple slots and payload strings are
  included in checked graph measurement.  Recursive owned cloning and repeat
  construction use fallible reservations and charge the complete aggregate
  before cloning, including zero-sized and nested values.
- `src/lexer.rs`: decoded strings, owned identifiers/intrinsics, normalized
  floating-point literals, saved cursors, lexer clones, budget-aware token/kind
  clone APIs, and pending diagnostic clones have pre-allocation accounting.
  The legacy infallible cursor and token/kind `Clone` APIs remain available;
  on exhaustion the lexer/cursor compatibility paths poison the shared budget
  so the next lexer/compiler boundary fails closed.
- `src/frontend.rs`, `src/frontend_v10.rs`, and
  `src/frontend_v10_intrinsics.rs`: identified vector growth, SIR argument/load
  construction, comptime clone/repeat operations,
  and diagnostic suggestion callers use the checked helpers.  `mega_args`
  retains the real source span for resource diagnostics.
- `src/lib.rs`: source/path diagnostic clones and bundled-import output growth
  are charged before allocation.  File preflight accepts `&Path` and avoids a
  path clone on an already-rejected invocation.
- `src/diag.rs`: typo-suggestion DP work and its character/vector allocations
  are charged before the legacy solver runs.  The unsuffixed suggestion API is
  retained for compatibility.
- `src/comptime_mega.rs`: regex shape errors retain their legacy precedence;
  budgeted compilation charges parser work and owned parser storage.  NFA
  bounds, lowering, temporary arrays, and dynamic matcher scan batches are
  charged with checked arithmetic.  Perfect-hash key validation, duplicate
  comparison, table initialization, and slot/hash work use the shared budget.
  Dynamic regex helper generation uses a measuring writer which charges each
  output-string growth before reservation and precharges NFA lowering.

Two older repeat-boundary tests now measure the complete invocation allocation
boundary rather than assuming that only the repeat payload is charged; lexer
owned token payloads are part of that invocation total.  No limit was relaxed
to make those tests pass.

### Compatibility and validation

The legacy regex, suggestion, cursor, and compilation entry points remain
available.  Valid-program output is unchanged; compatibility is checked by
byte comparisons rather than only artifact lengths or hashes.

The final focused gates passed with Rust/Cargo 1.88.0:

- `cargo test --test phase3_budget_tests -- --nocapture`: **53 passed, 0 failed**.
- `cargo test --lib -- --nocapture`: **204 passed, 0 failed**.
- `cargo test --test compiler_tests -- --nocapture`: **146 passed, 0 failed**.
- `cargo test --test lexer_tests -- --nocapture`: **3 passed, 0 failed**.
- `git diff --check`: passed.

The Phase 4b differential used an archived copy of exact baseline
`d8d3767203bb20751f493912064902a324480c07` (tree
`308f71399aed82d5d7f9cf370ec0de805fef995a`), with distinct package/library
names to avoid Cargo package collisions.  It compared complete artifact byte
vectors and legacy, current, and budgeted regex helper source.  Its verbatim
result was:

```text
direct source: 832 bytes identical
dynamic regex: 4144 bytes identical
character class: 2760 bytes identical
comptime regex: 864 bytes identical
perfect hash: 848 bytes identical
multi-module: 928 bytes identical
repeated/cyclic imports: 976 bytes identical
canonical imports: 976 bytes identical
repeated equals canonical (baseline): 976 bytes identical
repeated equals canonical (current): 976 bytes identical
regex source ^(ab|a)+b$ (baseline/current): 2311 bytes identical
regex source ^(ab|a)+b$ (legacy/budgeted): 2311 bytes identical
regex source ^(ab|a)+b$ (baseline/budgeted): 2311 bytes identical
regex source ^[a-zA-Z_][a-zA-Z_0-9]*$ (baseline/current): 1396 bytes identical
regex source ^[a-zA-Z_][a-zA-Z_0-9]*$ (legacy/budgeted): 1396 bytes identical
regex source ^[a-zA-Z_][a-zA-Z_0-9]*$ (baseline/budgeted): 1396 bytes identical
regex source ^(a?)+$ (baseline/current): 1679 bytes identical
regex source ^(a?)+$ (legacy/budgeted): 1679 bytes identical
regex source ^(a?)+$ (baseline/budgeted): 1679 bytes identical
```

The differential wrapper and fixtures are under
`/tmp/golda-phase4b-differential-new/wrapper` and
`/tmp/golda-phase4b-differential-new/fixtures`; the successful run is recorded
in `/tmp/golda-phase4b-differential-new/differential.log`.  Final gate logs are
`/tmp/golda-phase4b-sync-budget.log`,
`/tmp/golda-phase4b-sync-lib.log`,
`/tmp/golda-phase4b-sync-compiler.log`, and
`/tmp/golda-phase4b-sync-lexer.log`.  Existing unrelated compiler warnings
were not changed by this phase.

A full workspace `cargo test` was also attempted, but it did not complete: the
1800-second command timeout was reached while `linux_alloc_time_stage10_tests`
had several tests still running; it **упёрся в linux_alloc_time_stage10_tests**.
That process was terminated; the partial log is
`/tmp/golda-phase4b-full-workspace.log`.  No full-suite pass is claimed, and CI
remains a separate release gate.
