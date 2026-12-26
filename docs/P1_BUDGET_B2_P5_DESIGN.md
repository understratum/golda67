# P1 budget hardening — B2/P5 design handoff

## Status and gates

This is a **design-only handoff** requested by the ingestion-budget coordination packet. It does not implement B2 or P5, approve numeric limits, or authorize changes to `src/tiers.rs`, `src/verified.rs`, `src/whole_prog.rs`, or `src/sir_verify.rs`.

B2 remains blocked by the coordination rule requiring PR #163 to merge first. P5 remains a later design slice and does not authorize transactional-delta implementation. The owner must approve the affected slices and any new budget figures.

## B2 — aggregate cache-byte accounting

The existing function cache has a 2,048-entry cap, but each entry retains input/output SIR, struct definitions, CPU strings, and reports. The design is to add an explicit retained-byte accountant alongside the entry count:

1. Define a stable logical-size function for every retained field, including strings, vectors, nested SIR bodies, struct/enum metadata, CPU/profile strings, report notes, and bucket/vector storage where applicable.
2. Charge the complete candidate entry before insertion. Use checked addition so an overflowing size is rejected rather than wrapped.
3. On byte-budget exhaustion, refuse only the new insertion. A refusal is a cache miss: the caller returns the freshly computed function and never changes compilation output.
4. Preserve the existing exact lookup checks (tier, CPU, structs, and input), cache schema, scoped-function bypass, and no-eviction behavior. Do not use a hash or entry count as a substitute for retained bytes.
5. Make the accountant injectable in unit tests with small limits. Test exact-fit insertion, one-byte overflow, aggregate growth across entries, oversized single entries, refusal without mutation, and cache-hit behavior after refusal.

No numeric byte cap is proposed here. The owner must decide whether the cap covers logical payload only or allocator/bucket overhead as well; the design must state that choice explicitly.

## P5 — transactional incremental deltas

`VerifiedRevision` and `EditTransaction` already provide an immutable baseline, isolated candidate, and checked commit. The current `optimize_revision_with_tier` adapter deliberately clones and rechecks the whole program. P5 should refine that model without weakening it:

1. Introduce revision-bound, owner-bound function/environment handles for proposed deltas. Foreign, stale, wrong-owner, and wrong-revision handles must fail closed.
2. Apply a delta to an isolated candidate only. Never expose a mutable baseline or trust caller-set dirty flags. Any arbitrary `&mut` escape retains the existing whole-environment invalidation behavior.
3. Revalidate the complete candidate and all affected target/environment invariants before commit. A failed or dropped transaction leaves the baseline unchanged and unpublished candidate state invisible.
4. Publish only a complete checked revision. Do not merge per-function results into a live baseline or claim preservation from a cache hit alone.
5. Retain the existing whole-program clone/reverify path as the conservative fallback. An incremental fast path is optional only after differential equality is established; it must not silently replace that fallback.
6. Define cache interaction: cached candidates are not proof receipts, and a cache hit cannot bypass candidate verification, stale-handle checks, or resource accounting.

## Acceptance corpus

- Exact-fit and over-budget cache entries, including large nested SIR/report payloads and aggregate growth across entries.
- Foreign, stale, duplicate, and wrong-owner delta handles; failed commit and dropped transaction baseline preservation.
- Incremental result versus full clone/reverify result on a representative corpus, including functions with strings, structs, loops, calls, and scoped operations.
- Cache hits followed by invalidation and byte-budget refusal, proving output remains identical to a fresh compilation.
- Resource-exhaustion cases return diagnostics without partial publication, panic, or unbounded retained state.

After owner approval, run the focused cache/revision tests, differential full-vs-incremental corpus, full `cargo test` suite, and CI. This document is not completion evidence.
