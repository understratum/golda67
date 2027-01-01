# R2 Phase B — P8 contour vs real core APIs (zone A4)

Differential runs of identical handle sequences: Rust reference model
(`tests/support/r2_p8_model.rs`, ex-#279) vs real Golda core
(`selfhost/core/`: storage/vector/byte_builder/arena #283, interner
#280, arith #278). Legs: native O0/O2 (full traces, pinned in
`tests/r2_p8_real_driver_tests.rs`), reference_eval, oracle_vm +
replay. `src/` and `selfhost/core` are untouched by this slice;
divergences below are findings for a separate fix slice.

Engine legs for storage/interner containers are **not runnable**
(measured `Err(Unsupported)` in reference_eval and oracle_vm; replay
bytes decode but execute Unsupported). First unsupported forms,
bisect-pinned: OwnedBuf lifecycle StdCalls (`empty_buf`/`buf_len`/
`free_buf`), `&mut [int]` slice parameters, struct literal/field
values. Arith receipts (`chk_*`) are likewise Unsupported at direct
engine entry (struct-return gap, measured in Phase A); scalar
`@wrap_*` kernels are spec in both engines.

## REQ-C1..C11 mapping

| REQ | Requirement (audit #279) | Core API | Verdict (measured) |
|---|---|---|---|
| C1 | resize mints new identity; no ABA | vec/builder growth bumps revision; reinit after free bumps again | **agree** (vec/builder). Interner: `init` resets revision to 0 with no tombstone — old `Id` resolves the *new* string after reinit. **DIVERGE (interner)** |
| C2 | free retires; later access explicit error | `r2_free` life=FREED; accesses → `-61` | **agree** on rejection; class conflated with stale (see C9). Interner has no free op (see C1) |
| C3 | remove is structural (contract) | no remove op in any container | **not covered** (contract only, as in fixtures RM rows) |
| C4 | reset bumps revision, views stale | arena `clear` bumps; vec/builder reset only via free+reinit | **agree** (arena). Interner `init` resets without bump (**diverge**, see C1) |
| C5 | views are scope capabilities; no public constructor from raw parts | handles are plain structs with public fields; interner `StringView.data` is a raw borrowed slice | **DIVERGE**: forged correct-revision handles accepted (vec/arena/interner measured); raw view observes later storage mutation (measured `122`). Behavior matches the model (both accept) — the *requirement* is unmet by the API shape |
| C6 | range/disjointness facts or provenance flag | arena `range_valid`: alignment + `end<=used` enforced; no disjointness tracking | **partial**: alignment fact agree; forged overlapping arena handle reads the other allocation — **DIVERGE** |
| C7 | owner token linear, consume-once; leak/double diagnostics | Golda frontend on OwnedBuf | **agree** (compile-level): double-free/use-after-free `E0201`, leak `E0202`, measured |
| C8 | unproven → explicit error class, never UB/fabrication | state[5] codes everywhere; short-state rejected at compile (`E0102`) | **agree** |
| C9 | stable class mapping (model → codes) | `-61` stale+retired conflated; `-22` bounds; `-75` overflow; interner `-18` foreign, `-116` stale; compile `E0201/E0202` | **partial**: mapping measured and pinned per container; model `RetiredOwner`/`StaleRevision` collapse to one core code in storage containers |
| C10 | checked counters; overflow explicit, state unchanged | `r2_checked_*`; interner `-75` with count unchanged | **mostly agree**; vec/builder revision-overflow also retires lifecycle (state[6]=FREED) and later accesses go stale — **DIVERGE** vs model "state unchanged" |
| C11 | growth/structural mutation bumps revision fail-closed | vec growth, builder cross-capacity growth, interner new entry bump | **agree** on growth. In-capacity push does not bump — **DIVERGE vs model** (model bumps on any push; core/index semantics match the REQ wording: no reallocation, indices stable) |

Maps (#284) not yet merged: maps contour remains stub-only, per
Phase B instruction.

## Test target

`tests/r2_p8_real_driver_tests.rs` (5 tests): native traces
(vec/builder/arena/interner/arith receipts, O0+O2), model
cross-check rows, compile-diagnostic legs (E0201/E0202/E0102),
engine not-runnable pins with bisect forms. The slice-1 model
tests (`tests/r2_p8_model_tests.rs`) keep pinning the model itself
(negative matrix + seeded random walks); the StubDriver placeholder
was removed there in favor of this real-driver contour.
