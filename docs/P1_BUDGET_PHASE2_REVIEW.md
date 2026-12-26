# P1 budget hardening — Phase 2 implementation review

## Status

Phase 2 remains uncommitted on `arena/d8e8f505-golda67`. The numeric values in `src/input_budgets.rs` are the coordinator's **proposed, owner-approval-pending** figures. This review does not approve them, merge the branch, or authorize B2/cache/Phase 3/Phase 4 implementation.

## Implemented and reviewed

- Entry source, imported source, `@embed_str`, PGO file ingestion, host metadata, and CLI arguments use centralized bounded readers/accounting. B1's `@embed_bytes` metadata-before-open and `take(limit + 1)` behavior is preserved.
- Import bundling now uses one depth-first output buffer with separate per-file, aggregate-source, bundled-output, module-count, and depth checks. The cyclic/diamond regression compares against an independent copy of the pre-Phase-2 traversal.
- CLI collection checks both aggregate bytes and argument count before retaining an argument; the collected slice is validated again before parsing. Fuzzer counts have a hard cap, and a nonzero fuzz invocation detects host CPU metadata once instead of once per generated program.
- Compiled `run` and `test` children use actual combined stdout+stderr byte accounting, a timeout, concurrent pipe readers, and exit-status forwarding. Native CLI regressions cover both streams and a nonzero return.
- `@embed_str` remains CWD-relative, as before; this review does not change that path policy.

## Remaining explicit limitation

The PGO **file read** is bounded, but `parse_pgo_profile` still builds a `HashMap` from every valid line. Parsed entry-count and function-name-byte limits were left owner-pending in B1 and are not invented here. Therefore R03's parsed-map amplification is not claimed closed. It needs an owner-approved entry/name policy or a design that avoids map amplification before that claim is made.

The process wrapper bounds the direct compiled child and its captured output. Descendant process-tree cleanup is not covered by this Phase 2 wrapper and remains a separate policy/design item.

## Validation evidence

Focused commands completed successfully with the repository linker environment:

- `cargo test --lib input_budgets -- --nocapture`: 5 passed.
- `cargo test --lib process_budget -- --nocapture`: 5 passed.
- `cargo test --lib import_budget_tests -- --nocapture`: 5 passed.
- `cargo test --test input_budget_tests -- --nocapture`: 6 passed.
- `cargo test --test compiler_tests test_v03_multitarget_aarch64_and_riscv64_elf64_and_trust_suite -- --nocapture`: 1 passed, including the 25-program differential fuzzer.
- `git diff --check`: clean.

The full `cargo test --no-fail-fast` gate completed with output in `/tmp/golda-phase2-full-gate.log`: **109 test-result suites, 2,303 passed tests, 0 failed, 0 ignored**, including **4 passed doc-tests**. The initial bash wait reached the 30-minute tool limit while cargo remained active; the same cargo process was then monitored to completion. No failure markers appear in the final log.
