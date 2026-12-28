# P1 — budget-accounting audit (slice A, revalidated)

## Scope and method

Audited source revision: `f10f041b8a226a2152d1d4b17dce12cdf5cbca8c` (`f10f041`), the HEAD immediately before this documentation commit. All line references below are to that revision.

This file replaces the untracked historical report, which was scoped to `faf5845` and a dirty working tree. It is a static source audit of the five requested slice-A areas: length-driven allocation/emission, external inputs, parser/macro recursion, whole-program/cache amplification, and recursive helpers. Only this Markdown file is changed; no `src/` or test file is included. No tests or stress runs were performed for this documentation pass, and no runtime safety claim is made.

### Classification labels

- **counted** — a shared counter or a fixed finite iteration space covers the named operation. The label is deliberately narrow and does not imply that the whole compiler invocation is bounded.
- **bounded-иначе** — explicit local, per-call, or per-pass limits exist, or the input has an indirect finite bound, but there is no single shared budget across the full named scope.
- **unbounded-risk** — no inspected explicit cap covers total bytes, work, or allocation for the named accepted input, or a dangerous allocation occurs before the check. This is a resource-accounting finding, not a claim that an exploit or infinite loop was demonstrated.

## Final classification matrix

The matrix covers only the revalidated rows in this slice. The historical 52-row inventory and its old 5/22/25 counts are not carried forward.

| Area | counted | bounded-иначе | unbounded-risk | Total |
|---|---:|---:|---:|---:|
| External inputs (R01–R07, R30, R31) | 0 | 1 | 8 | 9 |
| Frontend / parser / CTFE (R08–R16) | 0 | 3 | 6 | 9 |
| Verification and recursive helpers (R17–R23) | 2 | 0 | 5 | 7 |
| Optimization / codegen / oracles / output (R24–R29) | 0 | 1 | 5 | 6 |
| **Total** | **2** | **5** | **24** | **31** |

## Revalidated inventory

| ID | Input / allocation scope and current evidence | Class | Accounting result |
|---|---|---|---|
| R01 | Recursive local imports and source copying — `src/lib.rs:238-286`, `src/lib.rs:289-301` | **unbounded-risk** | `visited` suppresses import cycles, but recursive `fs::read_to_string`, recursive expansion, and `out.push_str` have no aggregate file-count, byte, or depth cap. The entry source is also cloned at line 300. |
| R02 | CLI source ingestion — `src/main.rs:645-651`, `src/main.rs:692-701`, `src/lib.rs:296-300` | **unbounded-risk** | Source files are read wholesale with `read_to_string`; diagnostic `SourceFile` construction clones the source. No source-byte cap was found. |
| R03 | PGO profile ingestion — `src/main.rs:270-284`, `src/pgo_branch.rs:91-105` | **unbounded-risk** | The profile is read wholesale and every valid line is inserted into a `HashMap`; there is no profile-byte, entry-count, or function-name-byte limit. |
| R04 | Differential-fuzzer repetition — `src/main.rs:195`, `src/main.rs:321-324`, `src/main.rs:610-615`, `src/trust.rs:1191-1200` | **unbounded-risk** | A caller-supplied `usize` becomes `num_programs` and controls the `0..num_programs` fuzz loop without a cap. |
| R05 | Host CPU metadata ingestion — `src/cpu.rs:67-74`, `src/cpu.rs:132-175` | **unbounded-risk** | `/proc/cpuinfo` is read wholesale before parsing, and the `PROCESSOR_IDENTIFIER` fallback has no inspected byte bound. |
| R06 | `@embed_str` file input — `src/frontend.rs:15616-15643` | **unbounded-risk** | The workspace-relative path check does not bound file size. `read_to_string`, string interning, and `ComptimeVal` construction clone the complete input without a byte limit. |
| R07 | `@embed_bytes` file input — `src/frontend_v10_intrinsics.rs:165-174` | **unbounded-risk** | `fs::read` occurs before the empty-file and 1 MiB checks. The subsequent byte, integer-value, and SIR vectors make the post-read check insufficient to bound peak allocation. |
| R08 | Lexer and recursive-descent parser — `src/lexer.rs:134-139`, `src/frontend.rs:11671-11673`, `src/frontend.rs:12409-12426`, `src/frontend.rs:14009-14012`, `src/frontend.rs:2902-3005` | **unbounded-risk** | `Lexer::new` copies the source into an `Arc` without a token/byte/nesting budget. Unary, parenthesized, and type parsing recurse without a general depth guard in these paths. |
| R09 | Recursive type size/layout calculation — `src/ast.rs:390-450`, `src/frontend.rs:3095-3118` | **unbounded-risk** | `byte_size` and `bit_size` recursively traverse arrays, futures, and struct fields, with length multiplication and struct lookup but no visited set or work cap. `alloc_local` calls `byte_size` during frontend construction, before SIR verification. This finding does not assume that a cyclic type was accepted. |
| R10 | Frontend `[value; N]` allocation and clone — `src/frontend.rs:14059-14090` | **unbounded-risk** | A positive compile-time length is used for local array layout and `ComptimeVal::Array(vec![cv.clone(); len])`; this path has no element/byte cap before the clone. |
| R11 | `@splat` length and clone — `src/frontend.rs:15580-15605` | **bounded-иначе** | An explicit `1..=65536` element cap exists, but the implementation still clones `n` values and computes array layout. The cap is local to this intrinsic and is not a total compiler byte budget. |
| R12 | CTFE evaluator fuel and call depth — `src/frontend.rs:15-29`, `src/frontend.rs:19875-19939`, `src/frontend.rs:20127-20135`, `src/frontend_v10.rs:149-166` | **bounded-иначе** | A call-depth limit of 32 and per-evaluation fuel limits (500,000 or 1,000,000) exist. Async arguments and typed `@fn` instantiation create fresh fuel, so these are not one whole-compile budget; aggregate repeat allocation is separate in R13. |
| R13 | CTFE `ArrayRepeat` allocation — `src/frontend.rs:20359-20361` | **unbounded-risk** | After one expression fuel charge, the evaluator constructs `vec![v; *len]`; there is no per-element or byte charge before that clone. |
| R14 | Ordinary macro tokenization, expansion, and reparse — `src/frontend.rs:2780-2832`, `src/frontend.rs:2835-2876`, `src/frontend.rs:11314-11328`, `src/frontend.rs:17121-17126` | **unbounded-risk** | Macro bodies are tokenized wholesale into `raw_tokens`, arguments are captured and joined, and expanded source is spliced and reparsed. No shared macro token, expansion, or output-byte budget was found. |
| R15 | `@fn` expansion depth and fresh evaluation fuel — `src/frontend_v10.rs:121-137`, `src/frontend_v10.rs:149-166` | **bounded-иначе** | `user_at_depth` is capped at 16, but expanded source is reparsed/cloned and each typed evaluation receives fresh 1M fuel. The depth guard is not a total expansion or token budget. |
| R16 | Perfect-hash duplicate prepass — `src/comptime_mega.rs:571-582`, `src/comptime_mega.rs:583-614` | **unbounded-risk** | The duplicate-key scan traverses the entire caller-provided slice before the `n > 64` check. Later synthesis attempts and table capacities are bounded, but key count and key bytes are not bounded before the prepass. |
| R17 | Shared-address worklists and repeated inliner scans — `src/sir_verify.rs:61-81`, `src/whole_prog.rs:151-157` | **unbounded-risk** | Statement/expression worklists have no explicit fuel or depth cap, and the inliner calls `has_shared_addresses` for each candidate function. This is separate from the main verifier's counted traversal in R22. |
| R18 | Async/await recursive collection and repeated body scans — `src/async_safety.rs:31-156`, `src/async_safety.rs:293-351` | **unbounded-risk** | Recursive collectors have no explicit depth/fuel cap. For every awaited slot, `collect_used_slots` rescans the whole body. The public single-function/program entry points accept arbitrary SIR; the normal verifier invokes this pass separately at `src/sir_verify.rs:493-494`. |
| R19 | IRQ-safe recursive walkers and repeated cycle searches — `src/hw_safety.rs:1133-1247`, `src/hw_safety.rs:1249-1329`, `src/hw_safety.rs:1477-1516` | **unbounded-risk** | Expression and statement walkers recurse without a shared work/depth budget, and cycle detection runs for every `irq_safe` start. The cycle finder itself is iterative, but its repeated invocations are not covered by one budget. |
| R20 | `@max_stack_bytes` call-graph DFS — `src/hw_safety.rs:1580-1664`, `src/frontend.rs:16045-16053` | **unbounded-risk** | The public recursive DFS has memoization and cycle rejection but no explicit work or depth cap for an arbitrary function directory. The frontend materializes the target and transitive calls before invoking it. |
| R21 | STOKE recursive evaluation, probes, and static cache — `src/stoke.rs:14-30`, `src/stoke.rs:35-138`, `src/stoke.rs:218-313`, `src/stoke.rs:365-429` | **unbounded-risk** | Recursive evaluators and probe collectors have no depth/node cap. The static fingerprint cache has no entry/byte cap. The cost and free-variable checks are local guards, not a bound on input traversal or cache growth. |
| R22 | Main structural SIR verifier traversal — `src/sir_verify.rs:145-150`, `src/sir_verify.rs:187-202`, `src/sir_verify.rs:223-253`, `src/sir_verify.rs:403-405`, `src/sir_verify.rs:476-478` | **counted** | For this traversal only, defaults are 1M nodes and depth 256, `remaining` is shared across the function loop, and pending-work/depth checks are present. Layout and subsequent helper passes are separate scopes, not hidden by this label. |
| R23 | VM oracle shared instruction-emission budget — `src/oracle_vm.rs:12-30`, `src/oracle_vm.rs:75-105`, `src/oracle_vm.rs:237-254` | **counted** | Defaults include a 1M instruction budget and other local limits. `Builder::emit` decrements a shared `remaining` counter across functions; this counts instruction emission only, not every preparation or execution operation. |
| R24 | Whole-program rewriting, inlining, and reachability — `src/whole_prog.rs:14-57`, `src/whole_prog.rs:108-146`, `src/whole_prog.rs:143-279`, `src/whole_prog.rs:936-965` | **unbounded-risk** | Recursive tail-call rewriting, ICF fingerprint construction, inlining, and repeated reachability/callee scans have no program-wide output-byte or work cap. Callee cost guards and the two SRET rounds are local limits, not a bound on amplified output. |
| R25 | Optimization pipeline clones, snapshots, and reverification — `src/tiers.rs:75-103`, `src/tiers.rs:122-177`, `src/tiers.rs:179-249` | **bounded-иначе** | O3 takes a whole-program snapshot, phases clone structs/functions, and verification is repeated. Workers are capped at four with fixed 16 MiB stacks, but there is no single pipeline work/byte budget. |
| R26 | Incremental function cache — `src/tiers.rs:20-43`, `src/tiers.rs:46-63`, `src/tiers.rs:266-276`, `src/tiers.rs:336-340` | **unbounded-risk** | The cache has a 2,048-entry cap, but each entry stores input functions, structs, output functions, CPU data, and reports; lookup/insertion clones them. The process-local cache has no aggregate byte budget. |
| R27 | Verified codegen repeat emission — `src/codegen_x86_64.rs:3747-3765`, `src/codegen_aarch64.rs:757-762`, `src/codegen_riscv64.rs:612-617`, `src/verified.rs:23-31` | **unbounded-risk** | A verified receipt checks SIR/target invariants but does not set an output-byte or work cap. AArch64 and RISC-V emit repeat operations in per-element loops. x86 instead uses constant-size `rep stos`; no per-element compile-time emission claim is made for x86. |
| R28 | Memory-oracle repeat value construction — `src/memory_oracle.rs:13-14`, `src/memory_oracle.rs:52-67`, `src/memory_oracle.rs:206-217` | **unbounded-risk** | `ArrayRepeat` constructs `vec![value; *len]` after one expression tick, before `bind`/`write` and object-byte accounting. Local frame allocation has byte checks, but they do not charge this temporary value vector element-by-element before construction. |
| R29 | Legacy interpreter repeat allocation — `src/trust.rs:124-134`, `src/trust.rs:153-178` | **unbounded-risk** | Local arrays are allocated from `qword_count`, and `ArrayRepeat` constructs `vec![v; *len]` after only the surrounding statement/expression fuel charges. Caller fuel and the call-depth guard do not provide a per-element byte bound. |
| R30 | Compiled test/run process execution — `src/main.rs:1071-1076`, `src/main.rs:1112-1117` | **unbounded-risk** | `Command::status` launches the compiled binary without an inspected timeout or output-byte budget. This is a process-level resource risk, distinct from source parsing. |
| R31 | Stdlib comptime input guard — `src/stdlib.rs:1105-1109`, `src/stdlib.rs:1658-1694` | **bounded-иначе** | `bounded_comptime_inputs` applies 100,000 nodes, 1 MiB, and depth 64 per intrinsic call. Its own comment limits the claim to that call, not total compiler allocations; repeated calls can multiply work. |

## Historical findings disposition

The previous 52-row report was not a valid inventory for this revision. The following historical rows are explicitly **unconfirmed at `f10f041` and removed**, because their complete claims and line ranges were not revalidated against this source:

- `B07`, `B08`, `B10`, `B11`, `B12`.
- `C01`, `C02`, `C05`–`C10`, `C16`, `C17`.
- `D03`, `D05`–`D07`, `D09`, `D10`, `D12`–`D14`, `D16`.

The other historical rows were either replaced by the R rows above or narrowed to the confirmed aspect: `C15` is retained only as R29's repeat-allocation finding; its other claims are not revalidated. No removed or unconfirmed historical row contributes to the matrix, counts, or top-five ranking. This disposition does not assert that an omitted finding is false; it asserts that it is not established by this audit.

## Final top five risks

All five requested candidate groups were rechecked at `f10f041`. The ranking below uses only the confirmed R rows; “unbounded-risk” has the narrow accounting meaning defined above.

1. **Length-driven allocation, cloning, and emission — unbounded-risk.** Frontend repeat arrays clone by compile-time length (`src/frontend.rs:14077-14082`), CTFE constructs `vec![v; *len]` (`src/frontend.rs:20359-20361`), the legacy interpreter does the same (`src/trust.rs:176-178`), the memory oracle constructs its temporary repeat vector before byte accounting (`src/memory_oracle.rs:206-217`), and non-x86 emitters iterate over the length (`src/codegen_aarch64.rs:757-762`, `src/codegen_riscv64.rs:612-617`). `@splat` has only a local 65,536-element cap (`src/frontend.rs:15592-15605`), and x86's constant-size `rep stos` is not a per-element emission finding (`src/codegen_x86_64.rs:3747-3765`).
2. **External input ingestion — unbounded-risk.** Recursive imports and whole-source copies (`src/lib.rs:238-300`), source/PGO reads (`src/main.rs:270-284`, `src/main.rs:647-651`, `src/main.rs:694-701`), arbitrary fuzz repetition (`src/main.rs:321-324`, `src/trust.rs:1191-1200`), host metadata (`src/cpu.rs:67-74`), and embedded files (`src/frontend.rs:15634-15643`, `src/frontend_v10_intrinsics.rs:165-174`) lack a complete byte/entry/repetition budget. In particular, `@embed_bytes` reads before checking its 1 MiB limit.
3. **Parser, type-size, and macro/hash recursion — unbounded-risk.** Unary and parenthesized expressions recurse (`src/frontend.rs:12409-12426`, `src/frontend.rs:14009-14012`), type parsing and sizing recurse (`src/frontend.rs:2902-3005`, `src/ast.rs:390-450`), macro bodies are tokenized and reparsed (`src/frontend.rs:2780-2832`, `src/frontend.rs:11323-11328`), and the perfect-hash duplicate scan precedes its 64-key check (`src/comptime_mega.rs:571-582`). The `@fn` depth cap is only a local bound (`src/frontend_v10.rs:121-126`).
4. **Whole-program optimization and cache amplification — unbounded-risk.** Whole-program rewriting/inlining and repeated reachability have no program-wide output/work cap (`src/whole_prog.rs:108-146`, `src/whole_prog.rs:143-279`, `src/whole_prog.rs:936-965`). The optimization pipeline clones/reverifies whole snapshots (`src/tiers.rs:75-249`), while the 2,048-entry cache limits entry count but not the bytes retained by each input/output/struct/report entry (`src/tiers.rs:20-43`, `src/tiers.rs:336-340`).
5. **Recursive verification and synthesis helpers — unbounded-risk.** Shared-address worklists are uncharged (`src/sir_verify.rs:61-81`), async safety recursively collects and rescans once per await (`src/async_safety.rs:31-156`, `src/async_safety.rs:293-351`), IRQ checks recurse and repeat cycle searches (`src/hw_safety.rs:1133-1247`, `src/hw_safety.rs:1477-1516`), `@max_stack_bytes` performs an uncapped recursive DFS (`src/hw_safety.rs:1580-1664`), and STOKE combines recursive evaluation with an uncapped static cache (`src/stoke.rs:35-138`, `src/stoke.rs:365-429`). The main verifier's own limits are counted only for its separate traversal (`src/sir_verify.rs:145-150`, `src/sir_verify.rs:187-202`).

## Recommended follow-up (not implemented in slice A)

- Introduce a compile-invocation budget object for bytes, tokens, nodes, work, and allocations, shared across imports, macro expansion, CTFE, verification helpers, optimization, cache entries, process execution, and output emission.
- Charge work before allocation: cap file reads and aggregate lengths, move the `@embed_bytes` size check before reading, validate perfect-hash key count/bytes before its duplicate scan, and bound fuzz counts, PGO entries, import depth, and generated output.
- Add adversarial fixtures for deep nesting, huge repeat lengths, large/cyclic import graphs, many awaits, cache byte growth, and oversized outputs. B tests must require limit diagnostics rather than OOM or stack exhaustion.
- B input-limit implementation awaits coordinator acceptance of this audit. `src/sir_verify.rs` edits remain gated on agent-1 schema approval; C remains a later design-only slice and does not authorize P5 implementation.

## Limitations

This is a source audit of the listed mechanisms, not a proof that unlisted paths are safe or that this revision builds or passes tests. No dynamic resource measurements, test-suite results, commits to `src/`, or P5 implementation are claimed. The audit commit contains only `benchmarks/p1_budget_audit.md`.
