# P3 — typed-ID inventory

Track B deliverable. Scope: every place where a compiler entity is identified
by a raw `usize` (or `usize` alias), where an owner/revision-bound handle
already exists, and the slice boundaries for migrating the raw sites.

Counts are `grep` counts on `origin/main` (88eba4c, merged into the track
branch). They are approximate: a line can match more than one pattern, and
`bb`/`block` matches include non-ID words. Treat them as sizing, not as an
exact site list. Each slice re-derives its own exact list before editing.

## 1. Already typed (owner / revision bound)

| Type | File | Binding | Consumers outside its file |
|---|---|---|---|
| `verified::VerifiedRevision` | `src/verified.rs` | `Arc` identity (`same_revision` = `ptr_eq`) | `lib.rs`, `codegen_*`, `tiers`, tests |
| `verified::FuncId { revision, index }` | `src/verified.rs` | revision (Arc identity) | `tests/revision_tests.rs` only (10 sites); no `src/` consumer |
| `verified::LocalId { function: FuncId, index }` | `src/verified.rs` | function owner + revision | `tests/revision_tests.rs` only |
| `checked_arena::Handle<T> { arena, index, generation }` | `src/checked_arena.rs` | arena owner + generation | `frontend.rs`, `frontend_dependent.rs`, `tests/dependent_type_tests.rs`, `tests/safety_tests.rs` |
| `dependent::Id { owner, index: usize }` | `src/dependent.rs` | owner only (no revision) | dependent-type frontend |
| `slot` handles (**new, P3 slice 1**) `typed_ids::SlotId` / `SlotScope` | `src/typed_ids.rs` | owner token + revision, checked `remap` | `frontend.rs` (`alloc_local_id`, `resolve_local_id`) |

Observation: the verified layer already has the right shape for functions and
locals, but nothing in `src/` consumes it. The SIR that codegen and passes read
is still raw, so the typed layer is currently a proof-of-shape, not a boundary.

## 2. Raw `usize` identities in the SIR (`src/ast.rs`)

| Entity | Declaration | Meaning | Status |
|---|---|---|---|
| Local slot | `SirExpr::Var(usize)`, `*_slot: usize` (~30 variants/fields, e.g. `FieldLoad.base_slot`, `ParReduce.iter_slot`, `DynAddI64.len_slot`, `BitOp.dst_slot`) | index into `SirFunc.locals` | raw; `remap_slot` takes `Fn(&usize)->usize` |
| Param local | `SirFunc.params: Vec<(String, Type, usize)>` | local slot index | raw |
| String pool | `SirExpr::StrId(usize)` | index into program rodata string pool | raw; `frontend::intern_string -> usize` |
| CFG block | `SirCfgBlock.id: usize`, `CfgGraph.entry: usize`, `SirCfgTerm::Jump(usize)`, `Branch { then_bb, else_bb }` | block index | raw |
| Function reference | `SirStmt/SirExpr::Call { func_name: String }` | **by name**, resolved by scan (`funcs.iter().find`: 16 sites / 12 files) | not an index, but a repeated name lookup with no owner check |
| Dyn-length slot | `dyn_len_slot: Option<usize>` | local slot | raw |

Typed-ID candidates: local slot, string pool, CFG block, function reference.
Note that `Call` by name is the most fragile: it is resolved again at every
consumer and cannot be checked for staleness.

## 3. Raw indices in the frontend (`src/frontend.rs`, 147 `usize` matches)

| Site | Count (approx.) | Notes |
|---|---|---|
| `alloc_local -> usize` | 50 call sites | slot allocation; now also mints `SlotId` via `alloc_local_id` (slice 1) |
| `locals` table swaps/truncation | 11 | `take`/restore in sub-parse, test blocks, `pop` x2, function finalization |
| `intern_string -> usize` | 23 call sites | string pool index; dedup via `string_dedup: HashMap<String, usize>` |
| `slot: usize` struct fields | 9 | linear-ownership tracking (`consume_linear_slot`, `check_linear_alive`, `tainted_slots`) |
| CFG block indices | 16 | `SirCfgBlock` construction |
| `current_sret_slot: Option<usize>` | 1 | raw slot held across statements |

## 4. Consumers by file (raw-ID sites, approximate)

| File | slot-ish | block-ish | `funcs[` / func idx | Frozen? |
|---|---|---|---|---|
| `src/frontend.rs` | 9 fields + 50 allocs | 16 | 0 / 12 | no |
| `src/ast.rs` | ~30 fields | 6 | 0 | no (public SIR shape) |
| `src/codegen_x86_64.rs` | 19 | 32 | 6 / 8 | no |
| `src/ssa_opt.rs` | 33 | 19 | 0 | no |
| `src/futamura.rs` | 15 | 110 | 0 | no |
| `src/supercompile.rs` | 17 | 4 | 0 | no |
| `src/regalloc.rs` | 6 | 56 | 0 | no |
| `src/sroa_escape.rs` | 9 | 9 | 0 | no |
| `src/vectorizer.rs` | 16 | 0 | 0 | no |
| `src/whole_prog.rs` | 4 | 4 | **16** | no |
| `src/sir_lifetime.rs` | 0 | 1 | **10** | no |
| `src/sir_memory_contracts.rs` | 42 total | — | **14** | no |
| `src/sir_scope_confinement.rs` | 60 | — | **75** | **yes (futex gate)** |
| `src/sir_verify.rs` | 75 | 1 | 2 | **yes (futex gate)** |
| `src/sir_layout.rs` | 6 | 0 | 6 | **yes (futex gate)** |
| `src/tiers.rs` | 1 | 0 | 5 | **yes (futex gate)** |
| `src/sir_init.rs` | 1 | 3 | 2 | no |
| `src/sir_ranges.rs` | 1 | 1 | 2 | no |

"Frozen" = byte-equal to `origin/main` by standing instruction (futex-gate
files). They are consumers of `SirExpr::Var(usize)`, `*_slot: usize`, and
`funcs[i]`. Any change to the public SIR types in `ast.rs` forces edits in
those files, so **the SIR-type migration cannot start before the freeze is
lifted by the user**. This is the main blocker for track C beyond slice 1.

## 5. Slice boundaries

| Slice | Scope | Raw types changed | Blocked by |
|---|---|---|---|
| **S1 (this track, C1)** | `typed_ids.rs` (new), frontend `SlotScope` + `alloc_local_id` / `resolve_local_id`, revision bumps at every table swap/truncation; compile-fail + refusal tests | none (public SIR unchanged) | — |
| S2 | frontend: `alloc_local` callers move to `SlotId`; boundary remap at `SirFunc` construction (`locals` / `params`) | none in `ast.rs` | — |
| S3 | string pool: `StrRef` minted by a frontend owner; checked remap into `StrId(usize)` at SIR emission | none in `ast.rs` (adapter at boundary) | — |
| S4 | CFG block ids: owner/revision-bound `BlockId`, checked remap in `SirCfgBlock` builders | `SirCfgBlock.id`, `CfgGraph.entry`, `Jump`, `Branch` (ast.rs + codegen + sir_verify) | **sir_verify.rs frozen** |
| S5 | function references: `Call { func_name }` → `verified::FuncId` from the same revision; removes name re-resolution | `ast.rs` Call; whole_prog, sir_lifetime, sir_memory_contracts, sir_scope_confinement, tiers | **sir_scope_confinement.rs, tiers.rs frozen** |
| S6 | SIR-wide raw local slots (`Var`, `*_slot`) → `LocalId`; passes (ssa_opt, futamura, supercompile, regalloc, sroa_escape, vectorizer) move to typed handles | ast.rs variants, all passes | **sir_verify.rs, sir_scope_confinement.rs frozen**, needs user decision |

Order rationale: S1–S3 stay inside non-frozen files and do not change the SIR
shape, so they can each land as a PR with the full suite green. S4 onward needs
either the freeze lifted or an adapter layer in the frozen files' call path.

## 6. Determinism link

The P0 nondeterminism came from `HashMap` iteration in
`regalloc.rs` (sort tie-break). The typed-ID work does not change that code,
but it does touch the same allocation order (`alloc_local` / slot numbering).
The determinism CI gate (`.github/workflows/build-determinism.yml`) runs after
every slice to catch any order change that the typed layer might introduce.

## 7. Status after S2–S3 (track branch, slice commits)

Scope kept to non-frozen code. The futex-gate files (`sir_scope_confinement.rs`,
`sir_verify.rs`, `tiers.rs`, `sir_layout.rs`) are byte-equal to `origin/main`.
They receive no typed handle: the frontend converts at SIR construction, which
is the adapter boundary. Conversion is `typed → usize` only through
`Scope::remap` (owner, revision, bounds).

**S2 — slots (done).** `alloc_local_typed` is the typed core (mints `SlotId`).
`alloc_local` keeps its `usize` return type as a wrapper: it calls
`alloc_local_typed` and then `local_index`, which runs the checked remap.
Every `alloc_local(` call site goes through this path. The SIR fields
(`Var(usize)`, `*_slot: usize`) are unchanged, because they belong to the frozen
consumers. Revision bumps at the pop/swap/take sites are unchanged. A handle
held across such a site is refused (`E0921`), tested in
`src/frontend_typed_ids_tests.rs`.

**S3 — string pool, frontend intern path (done).** `intern_string_ref` is the
typed core (mints `StrRef` from `StrScope`). `intern_string` keeps the `usize`
return as a wrapper through `str_index` (checked remap). The pool is
append-only, so it has no revision bumps. Dedup returns the same handle.

**S3b — remaining string writers (not migrated).** Three paths still write raw
indices into the pool:
- `src/futamura.rs` (`flush`, `peval_expr`, `StrInterner`) appends to
  `&mut Vec<String>`. It is reached from the frontend through 7
  `&mut self.strings` call sites (`frontend.rs`, Futamura specialization).
- `src/codegen_x86_64.rs:9271` pushes the `"worker"` symbol after the frontend.
- `lir_x86_64` / codegen read `program.strings` by index (read-only, after the
  pool is sealed).

These need a `StrScope` passed through `futamura.rs` (not frozen; allowed). They
are the next slice, S3b. They are not in this PR.

**Site-level tests.**
- `src/frontend_typed_ids_tests.rs` (9): slot route and qword preservation;
  stale after pop+bump (`E0921`); foreign compiler (`E0920`); index beyond the
  table (`E0922`); string dedup and checked index; foreign pool; out of range;
  independent owners.
- `tests/typed_ids_tests.rs` (+3 golda-level): string literals and locals
  through the typed boundary verify as one revision (`VerifiedRevision`); test
  blocks; 40+ locals keep checked indices in range.
- Compile-fail doctests: forged `SlotId` (E0451 class), cross-kind `StrRef` to
  `SlotKind` remap, private owner field.
