# R2 slice 1 (A4): P8 D1–D7 audit → core API requirements; property/random/negative contour design

Status: **slice 1 (audit + reference model + skeleton).** No `src/` change in this slice.
Runs against the real A6 storage / A3 handle interfaces are **slice 2**, after those
interfaces merge; nothing in this slice claims or simulates such parity, and no existing
gate is weakened. Journal decisions: `90878ef` (branch `arena/2b627d7a-golda67`, read-only):
core lands in transitional `selfhost/core` with receipts; **handles are bound to
owner+revision**; **growth invalidates views fail-closed**; resource exhaustion is
diagnosed, not proof.

Normative source: `docs/SPEC.md` §3.1b (D1–D7). Acceptance matrix:
`benchmarks/p8_invalidation_fixtures.md` (30 violation rows + 7 controls; per-row pin
binding is still `TBD/agent` except CT-DJ-S/CT-DJ-L — SPEC §3.1b states this openly).

## 1. Existing pin layers (what is already pinned where)

| Layer | PR | File | What it pins |
|---|---|---|---|
| A3 source | #258 | `tests/slice_call_alias_tests.rs` | `p8_resize_consumes_old_owner_and_invalidates_its_slice`, `p8_valid_resize_can_be_resliced_at_all_tiers`, `p8_free_invalidates_a_nested_subslice`, `p8_buffer_slice_cannot_escape_through_struct_or_helper`, `p8_cleanup_early_return_must_not_skip_free`, pool disjoint/partial-overlap + wrapper replay facts (CT-DJ-S) |
| A2 lifetime | #259 | `tests/lifetime_tests.rs` | use-after-free & double-free, consume-once (`loop_cannot_consume_one_owner_twice`, `consume_on_one_branch_forbids_later_use`), alias outliving free, CFG/join invalidation, disjoint `&mut` split limitation (CT-DJ-L), owner transfer without leak |
| A4 oracles | #260 | `tests/evaluator_semantics_tests.rs`, `tests/memory_oracle_tests.rs` | raw-SIR defense-in-depth: every deref/subslice/free-kind/resize shape explicit in all four engines; retired-generation texts |
| A6 native | #262 | `tests/allocator_runtime_tests.rs` | `resize_does_not_resurrect_consumed_owners_or_borrows`, `try_resize_preserves_slice_written_data_across_reborrow`, repeated alloc/free hygiene |

Gaps this contour addresses (R2): the matrix rows are pinned per-layer ad hoc, with no
shared executable model of collections+revisions, no randomized sequences (all pins are
hand-written minimal shapes — fixtures doc §"Глубина фикстур": nested combinations are
out of the matrix), and no remove/reset/counter-overflow shapes at all (RM rows are
contract-only until a remove operation exists).

## 2. Rule → core API requirement table

Handles in the future core are **not bare indices**: a view/handle carries
`(collection identity, revision, range)` and every access revalidates all three
(journal 90878ef). Requirements REQ-C* are the contract A6 (storage) and A3 (handles)
must satisfy for the model contour in `tests/r2_p8_model_tests.rs` to bind in slice 2.

| P8 rule | Requirement on collections/handles | Model operation(s) | Verdict class (model → SPEC/oracle) |
|---|---|---|---|
| D1 resize consumes owner | REQ-C1: resize/grow consumes the presented owner token and mints a **new identity** (no ABA reuse); every pre-resize view's revision mismatches thereafter. | `Resize`, `View`, `Read` | stale view → `StaleRevision` (E0901-class; oracle `Invalid("retired…")`/`Type`) |
| D2 free invalidates | REQ-C2: free retires the owner (live=false + revision bump); any later access through its views is an explicit retired-owner error, never a fallback read. | `Free`, `Read/Write` after | `RetiredOwner` (E0901-class) |
| D2 remove (future op) | REQ-C3: remove is structural — it bumps revision like resize (index-based views cannot survive shifting); contract exists before the operation does (RM rows). | `Remove`, `Read` after | `StaleRevision` (E0901-class) |
| D2 reset (future op) | REQ-C4: reset (clear to empty, keep allocation) is structural: bumps revision, views stale; owner identity may survive, views may not. | `Reset`, `Read` after | `StaleRevision` |
| D3 escape | REQ-C5: views are scope capabilities, not storable values: return/store-into-aggregate/global/heap-cell are rejected by construction (no public constructor from raw parts; states machine forbids the transitions). Forwarding the identical view without storing is allowed. | `EscapeReturn`, `StoreAggregate`, `Forward` | `EscapeForbidden` (E0901); aggregate store → `UnsupportedAggregate` (E0114/D6) |
| D4 alias | REQ-C6: shared views coexist; overlapping mutable views are rejected **when overlap is known**; overlap that cannot be decided (runtime ranges) fails closed. Storage must expose range/disjointness facts sufficient for the checker, or the handle layer must carry a provenance flag. | `ViewMut` over live mut/runtime view | `OverlapMutable` / `OverlapUnknown` / `NotMutable` (E0901, D6 fail-closed) |
| D5 cleanup once | REQ-C7: owner token is linear/consumable-once: consume (free/resize/remove-owner) exactly once per path; scope exit with a live unconsumed owner is a leak error; second consume is double-consume. | `Consume`, `EndScope` | `DoubleConsume` (E0201-class), `LeakedOwner` (E0202-class) |
| D6 unknown/aggregate | REQ-C8: anything unproven/unimplemented is an explicit error class, never UB or a fabricated value; aggregate/resource references stay `UnsupportedAggregate` until implemented. | any op on unknown owner/range | `UnknownOwner`/`OverlapUnknown`/`UnsupportedAggregate` |
| D7 diagnostics | REQ-C9: every invalidation path maps to exactly one stable class (table above); codes E0901/E0114 (invalidation/escape/aggregate) vs E0201/E0202 (linear owner misuse) are not reassigned. | — | class naming in the model is the slice-2 binding key |
| journal: counters | REQ-C10: revision counters and index/range arithmetic are checked (`checked_add`): overflow is an explicit `RevisionOverflow`/`IndexOverflow` verdict with state unchanged — never wrapping (wrapping would resurrect stale views: ABA via counter wrap). | bump at `u64::MAX`, range-end overflow | `RevisionOverflow`/`IndexOverflow` (resource-exhaustion diagnosed, not proof) |
| journal: growth | REQ-C11: any growth/structural mutation (resize, push-past-capacity, remove, reset) bumps revision **fail-closed**, even if storage physically could keep old pointers valid; element writes through a *current* mut view are not structural and do not bump. | `Grow`, `Push`, `WriteVia` | prior views → `StaleRevision` |

Error-class mapping (slice-2 binding key): `StaleRevision`/`RetiredOwner`/`EscapeForbidden`/
`OverlapMutable`/`OverlapUnknown`/`NotMutable` → E0901 family (oracle: memory `Invalid`, ref/vm `Type`);
`UnsupportedAggregate` → E0114; `DoubleConsume` → E0201; `LeakedOwner` → E0202;
`RevisionOverflow`/`IndexOverflow` → explicit resource error (oracle `ResourceLimit` family
per R1 A2 map), never a value.

## 3. Reference model: choice and justification

**Rust model inside the tests** (`tests/r2_p8_model_tests.rs`), not a Golda program.

- **Independence:** the model must be able to disagree with every implementation under
  test, including the future Golda core. A Golda-written model would run on the very
  compiler/runtime/collection APIs whose semantics are being pinned — a defect there
  could corrupt model and implementation identically (circular oracle).
- **Availability:** A6 storage and A3 handles are not merged yet; a Rust model compiles
  and runs today, and its op-sequence alphabet becomes the slice-2 differential driver
  unchanged (same sequences fed to model and real interfaces).
- **Determinism/auditability:** seeded PRNG (splitmix64, in-file) + exhaustive small
  sequences; failures reproduce from the seed alone. No new dependencies.
- **Cost:** a later Golda-side executable spec remains valuable as an integration
  contour (compiler+runtime together) — that is slice 2+, layered on top of this model,
  not instead of it.

Model sketch: collections keyed by monotonically minted owner ids (never reused);
each collection `{ data: Vec<i64>, revision: u64, live: bool }`; views
`(owner, revision, start, len, mutable, opaque_provenance)`; owner tokens consumable
once. The model is total: every operation returns a verdict, nothing panics
(checked arithmetic everywhere; data allocation happens only on `Create/Grow` with
small test sizes).

## 4. Negative matrix (model contour, slice 1)

Beyond the fixtures matrix (GR/FR/RM/ES/AL/DC × N/R/A/C/J + controls), the contour adds
the shapes the hand-written pins cannot reach:

- **alias via growth**: view minted, collection grows (resize/push/remove/reset), view
  access must be `StaleRevision` (REQ-C11) — including the J-context form (mutate in a
  "branch" = op subsequence, access after the branch point in sequence order).
- **stale revision**: handle/view carrying an old revision presented after bump;
  forged handle (raw id+revision parts) — must be `UnknownOwner`/`StaleRevision`, never Ok.
- **counter overflow**: revision seeded at `u64::MAX`, bump → `RevisionOverflow`, state
  unchanged (subsequent accesses still verdict by the pre-overflow revision rules);
  range arithmetic `start+len` overflow → `IndexOverflow` before any bounds verdict.
- **access after free/reset**: `RetiredOwner` (free) / `StaleRevision` (reset) on
  read **and** write paths; no OOB-fallback value is ever produced (D2/oracle parity).
- **consume discipline**: double-free, free-after-resize-consume, resize-after-free →
  `DoubleConsume`; scope end with live owner → `LeakedOwner`; exactly-once cleanup on
  every path (early-return shape = sequence ending in cleanup after a mid-sequence
  "return" marker the model treats as scope exit).
- **controls (must stay accepted)**: CT-GR fresh view after resize reads/writes succeed;
  CT-SH two shared views read together; disjoint mut views (proven ranges) coexist;
  CT-ES forwarding; CT-FR free with no later use; CT-DC single cleanup all paths.
- **random walks**: seeded sequences over the full alphabet asserting invariants:
  (i) totality — every op yields a verdict, never panic; (ii) monotonic invalidation —
  once stale/retired, a view never becomes Ok again; (iii) freshness — a view minted
  from the current handle right after any structural op works until the next bump;
  (iv) determinism — same seed, same verdict trace.

## 5. Stub interfaces (skeleton, slice 1 only)

Two traits in the test file mirror the future surfaces without depending on them:

- `StorageDriver` (A6-facing): `create/resize/remove/reset/free/grow/push/len/read/write`
  over opaque owner tokens.
- `HandleDriver` (A3-facing): `mint_view/access/forward/consume/end_scope` verdict logic.

`ModelDriver` implements both from the reference model (the executable spec).
`StubDriver` is a **shape placeholder**: it records the invoked op sequence and returns
placeholder Ok verdicts. It exists so slice 2 can swap the impl body without touching a
single test sequence. Stub behavior is asserted only as "sequence recorded verbatim,
labelled placeholder" — it is **not** an oracle and no parity is claimed from it.

Slice-2 wiring (after A6/A3 merge): implement both traits for the real interfaces
(owned by their merges), replay the identical generated sequences model-vs-real, and
promote the differential runs to gates. Until then the contour's gates are exactly:
model verdicts on the enumerated matrix + random-walk invariants (this file), plus all
pre-existing layer pins (§1) untouched.

