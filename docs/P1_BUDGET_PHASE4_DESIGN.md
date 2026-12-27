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
