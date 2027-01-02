# R2 Phase B — P8 contour vs real core APIs (zone A4)

Differential runs of identical handle sequences: Rust reference model
(`tests/support/r2_p8_model.rs`, ex-#279) vs real Golda core
(`selfhost/core/`: storage/vector/byte_builder/arena #283, interner
#287 (result-struct API over the byte builder), arith #278). Legs: native O0/O2 (full traces, pinned in
`tests/r2_p8_real_driver_tests.rs`), reference_eval, oracle_vm +
replay. `src/` and `selfhost/core` are untouched by this slice;
divergences below are findings for a separate fix slice.

Engine legs for storage/interner containers are **not runnable**
(measured `Err(Unsupported)` in reference_eval and oracle_vm; replay
bytes decode but execute Unsupported). First unsupported forms,
bisect-pinned: OwnedBuf lifecycle StdCalls (`empty_buf`/`buf_len`/
`free_buf`) and `&mut [int]` slice parameters. Struct values are
supported since the struct-return slice (SRET backing materialization
in both engines; replay v4 adds ops 34-36 and `Ty::Struct`/`Ty::Sret`):
arith receipts (`chk_*`) are exact at direct engine entry over the
full boundary grid (`tests/r2_arith_u64_tests.rs`
`engine_receipt_pins`: 20 fields x 256 tuples x ref/vm/replay);
scalar `@wrap_*` kernels remain spec in both engines.

Struct-return bisect (probe forms; outcomes identical on
reference_eval / oracle_vm / replay before and after):

| form | before | after | failure site before |
|---|---|---|---|
| return `{bool,int}`, field read | Unsupported x3 | exact x3 | ref `value_type` Struct fallthrough; missing StructLit/Sret arms. vm `Ty::from_sir` Struct/Sret -> `Ty::Unsupported` |
| return `{int,int}` | Unsupported x3 | exact x3 | same |
| return `{int,u64}` | Unsupported x3 | exact x3 | same |
| return `{bool,int,u64}` | Unsupported x3 | exact x3 | same |
| return `{u64,u64}` | Unsupported x3 | exact x3 | same |
| struct parameter | Unsupported x3 | exact x3 | same (`value_type`/`Ty::check` vs Struct type) |
| local struct literal + field | Unsupported x3 | exact x3 | missing StructLit arm (ref) / Builder arm (vm) |
| entry returns struct directly | Arity x3 | Arity x3 | hidden `__sret` param in entry signature (pinned, by-design ABI) |

Replay shared the oracle_vm execute path (decode ok, execute
Unsupported); it is covered by the same ops.

## REQ-C1..C11 mapping

| REQ | Requirement (audit #279) | Core API | Verdict (measured) |
|---|---|---|---|
| C1 | resize mints new identity; no ABA | vec/builder growth bumps revision; reinit after free bumps again | **agree** (vec/builder growth + free/reinit). Interner (#287): `free_interner` retains the revision and `init_with_capacity` bumps it, so old root/`StringHandle` go stale (`-116`, measured) — **agree for handles**. Interner `Id` (#295): `Id{owner_id, epoch, index}` (`selfhost/core/interner.gld:16`, epoch `:18`) carries the lifetime epoch (state word 16; fallback `-1` at `:67`); `handle_for_id` (`:124`) checks owner (`-18` at `:126`) → bounds (`-22` at `:127`) → epoch (`-116` at `:129`); reinit advances the persistent epoch (`:143`, `:158`). B2A pin (`tests/r2_p8_real_driver_tests.rs:626` `INTERNER_MAIN_B2A`, trace `:987`, assert `:998`): intern `ab` (len 2) → free+reinit → intern `xy` (len 3) at index 0 → old `Id` resolves `-116` with fallback view length `-1` (formerly the new record, descriptor length 3 vs old 2) — **agree (interner Id; ABA closed)**. Embedded assert pin: `interner.gld:651` |
| C2 | free retires; later access explicit error | `r2_free` life=FREED; accesses → `-61`; interner `free_interner` (#287) | **agree** on rejection; storage class conflated with stale (see C9). Interner: post-reinit old root → `-116` (measured); resolve against freed metadata is rejected (`-22` invalid-state path) |
| C3 | remove is structural (contract) | no remove op in any container | **not covered** (contract only, as in fixtures RM rows) |
| C4 | reset bumps revision, views stale | arena `clear` bumps; vec/builder reset only via free+reinit; interner free+reinit bumps (#287) | **agree** (arena; interner handles/views stale after reinit, measured). Init on a LIVE interner state: runtime `-22` when the refusal is encapsulated in a helper (measured), compile-time `E0901` generation retirement when called directly while the owner is live (measured) |
| C5 | views are scope capabilities; no public constructor from raw parts | handles/descriptors are plain structs with public fields | **DIVERGE (API shape)**: forged correct-revision handles accepted (vec/arena/interner measured; hand-built interner `StringHandle` at current revision resolves and reads `97`). Interner raw-slice part **agree since #287**: `StringView` is a descriptor, not a borrowed slice; `view_byte` revalidates revision/index/offset against a full scan, so a pre-mutation descriptor after a new entry fails `-116` instead of returning a mutated byte (measured; former raw-view divergence closed by #287). Behavior matches the model (both accept forged handles) — the *requirement* is unmet by the API shape |
| C6 | range/disjointness facts or provenance flag | arena `range_valid`: alignment + `end<=used` enforced; no disjointness tracking | **partial**: alignment fact agree; forged overlapping arena handle reads the other allocation — **DIVERGE** |
| C7 | owner token linear, consume-once; leak/double diagnostics | Golda frontend on OwnedBuf | **agree** (compile-level): double-free/use-after-free `E0201`, leak `E0202`, measured |
| C8 | unproven → explicit error class, never UB/fabrication | state[5] codes everywhere; short-state rejected at compile (`E0102`) | **agree** |
| C9 | stable class mapping (model → codes) | `-61` stale+retired conflated; `-22` bounds; `-75` overflow; interner `-18` foreign, `-116` stale, `-22` invalid/oob, `-75` overflow (#287 result structs); compile `E0201/E0202` | **partial**: interner mapping measured and stable on the #287 API; model `RetiredOwner`/`StaleRevision` still collapse to one core code (`-61`) in storage containers |
| C10 | checked counters; overflow explicit, state unchanged | `r2_checked_*`; interner `-75` with count/used/revision unchanged (#287, measured), owner still freeable | **agree (interner)**; vec/builder revision-overflow also retires lifecycle (state[6]=FREED) and later accesses go stale — **DIVERGE (vec/builder)** vs model "state unchanged" |
| C11 | growth/structural mutation bumps revision fail-closed | vec growth, builder cross-capacity growth, interner new entry bump (dedup does not bump; measured #287) | **agree** on growth. In-capacity push does not bump — **DIVERGE vs model** (model bumps on any push; core/index semantics match the REQ wording: no reallocation, indices stable) |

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
