# P1 budget hardening — Phase 3 design proposal

## Status and scope

This is a **design-only proposal**, not an implementation or an approval of numeric limits. It covers the remaining parser, recursive type/layout, macro-expansion, compile-time repeat-allocation, and perfect-hash findings R08–R16 in `benchmarks/p1_budget_audit.md`.

Phase 2 addresses the external-input and compiled-process rows separately. This document does not edit `src/frontend.rs`, `src/lexer.rs`, `src/ast.rs`, `src/comptime_mega.rs`, `src/sir_verify.rs`, or `src/tiers.rs`, and it does not authorize B2/cache work.

## Accounting contract

Introduce one compile-invocation budget object and thread it through the relevant frontend entry points. It must account for, at minimum:

- source and expanded-source bytes;
- tokens and macro-expansion output;
- parser/type/AST nodes and recursion depth;
- evaluator work and call depth;
- allocation elements and bytes, charged **before** allocation or cloning;
- aggregate work across nested calls, rather than resetting fuel for each nested operation.

A local guard may remain as an additional compatibility check, but it must not be mistaken for a whole-invocation bound. Arithmetic on lengths, byte counts, and depths must use checked/saturating operations with an explicit overflow diagnostic. Exhaustion must fail closed with a stable diagnostic; it must not silently fall back to an unbounded path.

## Required design changes (not yet implemented)

1. **Lexer and recursive descent.** Add shared token/byte/work and nesting-depth accounting to lexer construction, unary/parenthesized expression parsing, and type parsing. Check the next nesting level and token cost before descending or allocating. Preserve existing diagnostics for ordinary syntax errors and define a distinct resource-exhaustion diagnostic.
2. **Recursive type size/layout.** Add visited-set/cycle handling, checked size arithmetic, and shared node/depth/byte budgets to `byte_size` and `bit_size`. Charge array and struct traversal before materializing layouts. A cyclic or excessively large type must be rejected rather than recursed indefinitely or overflowed.
3. **Repeat arrays and CTFE.** Move element/byte charging ahead of `[value; N]` layout, `vec![value; N]`, CTFE `ArrayRepeat`, and equivalent clones. Retain the existing local `@splat` limit as a compatibility rule, not as the aggregate budget.
4. **Macro expansion.** Share token, expansion-output, and nesting budgets across nested macro expansion and reparsing. Bound captured argument/joined-source growth before tokenization. Do not create fresh unlimited fuel for each expansion.
5. **Perfect hash.** Validate key count and aggregate key bytes before the duplicate-key prepass and before table synthesis. The existing later caps are insufficient if the prepass still walks an arbitrary caller-provided slice.

## Adversarial acceptance corpus

The eventual implementation must include tests for:

- deep unary, parenthesized, and nested-type inputs at exact and over-limit boundaries;
- cyclic type descriptions and checked length multiplication overflow;
- huge repeat lengths and repeat values whose cloned byte size exceeds the budget;
- nested macros with large captured arguments and expansion output;
- more than the existing hash-key cap and long aggregate keys, proving rejection before the duplicate prepass;
- valid deep-but-within-budget programs, with results identical to the pre-change compiler where no limit is exceeded.

Every over-limit case must return a diagnostic rather than panic, OOM, stack exhaustion, or an unbounded allocation. Tests must use small injected limits for fast unit coverage and a small set of owner-value boundary tests without allocating enormous fixtures.

## Owner decisions and validation gate

No new numeric defaults are proposed by this document. The owner must approve the budget defaults, diagnostic policy, and any changes to the frozen frontend/verifier files before implementation. After approval, run focused adversarial tests, the full `cargo test` suite, and CI; do not claim Phase 3 complete from design review alone.
