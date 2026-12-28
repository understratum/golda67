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

## 8. S3b and S4 (package 2): status and residue

### S3b: string-pool writers, migrated (done)
One owner: `StringPool` in `src/typed_ids.rs`. It holds the entries, the `StrScope`,
the dedup map, and the published/pending visibility. Methods: `intern`,
`push_pending`, `publish`, `resolve`, `index_of`, `adopt`, `resolve_index`,
`into_vec`, `snapshot`, `from_published`, `owner`.

- `src/frontend.rs`: field `strings: StringPool` replaces `Vec<String>` +
  `string_dedup` + `str_scope`. `intern_string_ref` → `pool.intern`;
  `str_index` → checked `index_of`; the seal `CompiledProgram.strings` →
  `into_vec()`; comptime `StrId` read → `resolve_index`. The 7 call sites that
  pass `&mut self.strings` into futamura are unchanged in text (now typed).
- `src/frontend_v10_intrinsics.rs`: `CompiledProgram` snapshot → `snapshot()`
  (the pool is deliberately not `Clone`: a copy would share the owner token).
- `src/futamura.rs`: all `prog_strings` parameters are `&mut StringPool`;
  `peval_expr` takes `&StringPool` (read-only). `StrInterner` writes pending
  entries through the pool, with no offset and no flush; `publish()` runs at the
  old flush point. `MixEnv.strs` holds `StrRef`. SIR emission goes through
  `sir_str_index` (checked `index_of`). Folding reads (`StrLen`, `StrByteAt`) go
  through `resolve_index`, which sees only published text, as the old `get` did.
  `record_scalar_fact` adopts SIR indices (pending ones included).
- `try_auto_specialize_internal_const_vm` keeps its public `Vec<String>`
  signature. Its only caller is `src/tiers.rs` (frozen). It is a boundary adapter:
  adopt the Vec into a `StringPool`, run the typed `_in_pool` body, seal back.
- `src/codegen_x86_64.rs`: the `"worker"` symbol push is in a **test**
  (`private_structured_run_relocates_worker_and_joins_before_return`). It goes
  through the pool with `push_pending` (no dedup, same index as before).
  Production codegen does not write the string pool.

Why pending visibility matters: during specialization, the old `get` could not
see interned-but-unflushed strings, so `StrLen` of a static string was not folded
there. A plain shared pool would fold it and change output. The site test
`interned_static_string_is_pending_during_specialization_and_published_after`
pins this.

### S4: local consumers (partial, done for the frontend linear checker)
- `consume_linear_slot` and `check_linear_alive` take `SlotId`. Each runs a checked
  remap (`resolve_local_id_at`, span-aware, so E0920/E0921/E0922 report at the use
  site), then compares to the binding slot.
- 31 call sites use `local_id(index)`, the boundary adapter (assert index < locals
  length; SIR slots from the frontend's own table are always current).
- `resolve_local_id` is now used (its `dead_code` allow removed).

### S5/S6 residue (not migrated), with reasons
- **S5 futamura `MixEnv` maps** (`ints`, `bools`, `arrays`, `strs` keys) stay
  `usize`: about 47 access sites. Keys mix with `HashSet<usize>` from the SIR
  walkers (`collect_*`, `extract_sigma`, `prune_unused_static_slots`), and the
  table grows in-pass (`arr_slot` at the static-array prologue). Typing needs the
  slot-scope bound carried in `MixEnv`. Not done here, to avoid a large churn in a
  3800-line file without a separate gate.
- **S5 futamura SIR walkers** (about 15 helpers with `slot: usize` / `&[usize]`):
  read-only over public SIR. Same reason as above.
- **S5 frontend refinement facts**: `facts_for_var_cmp` and `RefineFact.slot`
  (18 uses). Refinement maps are keyed by `usize` across the frontend.
- **S5 other frontend `usize` helpers** (16 `fn ...: usize` items, excluding the
  linear checker): not local-consuming, or they are index plumbing. Left as is.
- **S6 downstream passes** (about 33 files outside the frontend/futamura that touch
  `locals`: regalloc, ssa_opt, sir_ranges, codegen, ...): they read the public SIR
  fields `Var(usize)` and `*_slot: usize`. Typing them requires changing the public
  SIR contract, and `sir_verify.rs` (frozen) consumes those fields. This is a
  contract change, so it is out of scope for the frozen-file adapter rule.

### Verification of this package
- Byte-for-byte against `origin/main` (built both binaries; 25 example and benchmark
  files × default, -O0..-O3 = 150 pairs): **150/150 identical** executables and
  identical logs (after stripping the output path and build time).
- Frozen files byte-equal to `origin/main`: `sir_scope_confinement.rs`, `sir_verify.rs`,
  `tiers.rs`, `sir_layout.rs`, `docs/LINUX_FUTEX_V1_DESIGN.md`.

## 9. S5 design: MixEnv boundary (phase 1, before code)

### Facts established from the code (not assumed)
- `specialize_with_bta` creates exactly one `MixEnv` (`MixEnv::default()`, futamura.rs:670). Every other environment is a `clone()` fork (`env_t`, `env_e`, `inner_env`, `arm_env`, `def_env`, `step_env`). Forks never create slots.
- The locals table `locals: Vec<LocalSlot>` grows at exactly one site: the static-array prologue (`locals.push`, futamura.rs:737). That site runs **after** the whole `peval_block` (line 707), and `env` is not read between 707 and the push. So during any `MixEnv` use the table length is fixed at `interp.locals.len()`.
- The table is never truncated, so no revision bump is needed inside the pass.

### Design
1. **`SlotTable` (typed_ids.rs)**: owner token (`SlotScope`) plus `len`, immutable for the lifetime of one specialization.
   - `adopt(usize) -> Result<SlotId, RemapError>`: the SIR boundary. Checked against `len` (E0922 on refusal).
   - `index_of(SlotId) -> Result<usize, RemapError>`: the egress boundary. Checked against owner and revision (E0920/E0921), then bounds.
2. **`MixEnv` storage keyed by `SlotId`** (`ints`, `bools`, `arrays`, `strs`). The env holds `Rc<SlotTable>`, so forks share one table identity and `clone()` stays cheap.
3. **Query API takes SIR `usize`** and adopts internally:
   - reads (`int`, `bool_of`, `arr`, `str_of`, `has_arr`, `has_str`): a refused index is an absent fact (`None`/`false`). This is exactly the old behaviour of a `HashMap` miss for an out-of-table slot.
   - writes (`set_int`, `set_bool`, `set_arr`, `set_str`, `arr_mut`): a refused index is an internal invariant violation (panic with the E0922 code). Interpreter SIR never names a slot outside its own function's locals.
   - enumeration (`int_slots`, `arr_slots`, `str_slots`, `bool_slots`): egress via `index_of`. These feed the SIR-side polyvariant analysis, which stays on `usize` sets.
4. **SIR walkers stay `usize` (boundary functions, not residue).** `collect_*`, `expr_mentions_slot`, `stmt_mentions_slot`, `collect_read_slots_*`, `expr_only_uses_slots` compare SIR indices with SIR indices. They hold no owner-bound value. Typing them would wrap every comparison in fallible code without adding a guarantee. Their results enter typed storage only through the checked query API above.
5. **Prologue `arr_slot` (futamura.rs:736)** remains `usize`: it is SIR construction after the pass, outside any `MixEnv` use.

### Invariants and tests planned
- Reads outside the table: absent (tested). Writes outside: refused with E0922 (`#[should_panic]`).
- Foreign table handle reaching `index_of`: E0920 (tested).
- Fork independence: a write in a fork is not visible in its parent (existing behaviour, tested).
- Byte-for-byte equality with `origin/main` over the corpus (phase 3).

### Out of scope for this package
- Frontend `RefineFact.slot` (C3): depends on whether a slot revision bump can occur between a fact's creation and its application. Checked before implementation, see below.
- S6: public SIR `Var(usize)` / `*_slot: usize` fields and `sir_verify.rs` (frozen). Design note only, no code, pending coordinator decision on unfreezing.

### S5 status after phase 2
- **Done (C1, C2):** `SlotTable` (owner + fixed length, checked `adopt`/`index_of`); `MixEnv`
  storage keyed by `SlotId` (`ints`, `bools`, `arrays`, `strs`), shared table via `Rc`; 47 access
  sites moved to the checked query API; set-based analysis takes keys through egress.
- **Done, decided by design (not converted):** the SIR walkers (`collect_*`, `expr_mentions_slot`,
  `stmt_mentions_slot`, `collect_read_slots_*`, `expr_only_uses_slots`, `extract_sigma`'s list
  parameter, and `*_slot` prologue values). They are boundary functions over SIR `usize`. Their
  results enter typed storage through the checked API. Converting them would wrap comparisons
  that have no owner-bound value.
- **STOP: frontend `RefineFact.slot` (C3).** Reason, from the code: `ExprOut.refine_facts_*`
  (frontend.rs:127) carries facts from a condition to the `if`/`while` that applies them
  (10513, 10519, 11334), and to the early-return guard narrowing that applies `refine_facts_false`
  to statements after the `if` (10540). A condition containing a block with `let` pops its
  locals (`locals.pop()` + `slot_scope.bump()`, frontend.rs ~8846) before the fact is applied.
  A typed `SlotId` minted before that bump is refused (E0921) and the fact is skipped. The current
  `usize` code applies it to whatever binding holds that index now, even if the index was reused.
  So typing it changes behaviour in that case: either a fact is skipped (a semantic change) or it
  is kept as an unchecked `usize` (no gain). Not verified by a test program. Needs a coordinator
  decision: fix as a latent bug (skip stale facts), or keep byte-identical behaviour.
- **S6 (design note only, no code):** public SIR fields (`Var(usize)`, `*_slot: usize`) and
  `sir_verify.rs` (frozen). Typing them changes the public SIR contract. Pending a coordinator
  decision on unfreezing.

### S5 C3 precondition (a): stale-fact scenario NOT reproduced
Coordinator condition (a) required a test program proving the stale-fact path before any
drop-stale change. It was not proven; C3 was not implemented.
- Probe: a copy of the branch with a debug line in `apply_refine_facts` (not committed).
  A runtime-value comparison (`fn f(w: int) { if w != 5 ... }`) prints `hit=true`, so the
  probe fires; no program produced a fact whose slot was absent from `scopes` at apply time.
- Forms tried, all compiled, all printed the correct result (9 or 93):
  typed `comptime fn @probe(p) -> int { let y ... }` in an `if` condition; expression template
  `@fn ne5(x) => x != 5` and `@fn lt0(x) => x < 0` with a computed argument `w + 0`.
- Block expression `({ let y ...; y }) != 5` and `match ... { _ => { let ... } }` in a condition
  do not parse (E0009 / unexpected token). No construct in the grammar was found that scopes
  a `let` inside a condition.
- Code reading (frontend.rs ~10513-10540): facts from a condition are applied right after the
  condition is parsed. The early-return guard uses `else_after`, which is built from a snapshot
  taken after the condition. No pop happens between creating and applying a fact.
- Consequence: with the current grammar, a stale `SlotId` cannot reach `apply_refine_facts`.
  Drop-stale would be unobservable (dead branch). Options for the coordinator:
  (i) close C3 as "no reachable stale path, keep usize", or (ii) keep drop-stale as a defensive
  change without a reproducer (this violates condition (a)).

## 10. S6 design addendum (design only: no code, `sir_verify.rs` stays frozen)

Status: design only. S6 is not unfrozen and no code is written here. Numbers were
measured on `main` at `c7bbb95` (the code is unchanged on `main` at `88aa9cb`).
Correction to §8: the "about 33 downstream files" estimate was low. The exact
recount below gives 38 consumer files in `src/` plus `typed_ids.rs`.

### 10.1 Public SIR identity fields (`src/ast.rs`): 31 fields
Identity = slot, string-pool, or block index. Lengths and offsets are not identities.

| owner | field | identity kind | ast.rs line |
|---|---|---|---:|
| `SirExpr::StrId(usize)` | string pool index | 1228 |
| `SirExpr::Var(usize)` | local slot | 1229 |
| `SirExpr::RuntimeDivMagic` | `mul_slot`, `shift_slot` | local slot | 1254–1255 |
| `SirExpr::ArrayLit` | `slot` | local slot | 1304 |
| `SirExpr::ArrayRepeat` | `slot` | local slot | 1308 |
| `SirExpr::Index` | `base_slot` | local slot | 1314 |
| `SirExpr::SafeGetOr` | `base_slot` | local slot | 1320 |
| `SirExpr::StructLit` | `slot` | local slot | 1326 |
| `SirExpr::FieldLoad` | `base_slot` | local slot | 1330 |
| `SirExpr::ParReduce` | `iter_slot` | local slot | 1342 |
| `SirExpr::Await` | `future_slot` | local slot | 1353 |
| `SirStmt::Let` / `Assign` | `slot` | local slot | 1360, 1364 |
| `SirStmt::IndexAssign` / `FieldAssign` | `base_slot` | local slot | 1368, 1373 |
| `SirStmt::ForRange` | `iter_slot` | local slot | 1388 |
| `SirStmt::SimdVecLoop` | `dst_slot`, `src_a`, `src_b: Option` | local slot | 1407–1409 |
| `SirStmt::Prefetch` | `base_slot` | local slot | 1415 |
| `SirStmt::CfgGraph` | `entry` | block index | 1425 |
| `SirCfgBlock` | `id` | block index | 1435 |
| `SirCfgTerm::Jump` / `Branch` | `Jump(usize)`, `then_bb`, `else_bb` | block index | 1442, 1445–1446 |
| `SirFunc.params` | `Vec<(String, Type, usize)>` | local slot | 1462 |
| `VecLoopKind::DynAddI64/DynAddF64` | `len_slot` | local slot | 1131, 1133 |
| `VecLoopKind::ScaleBiasI64/ScaleBiasF64` | `dyn_len_slot: Option` | local slot | 1138, 1145 |

Count: SirExpr 12, SirStmt 10, CFG 4, params 1, VecLoopKind 4 = **31**.
Not identities (stay `usize`): `ArrayRepeat.len`, `Index.elem_size`, `SafeGetOr.len`,
`SimdVecLoop.len`, `FieldLoad.offset_slots`, `FieldAssign.offset_slots` (6 fields),
`LocalSlot.qword_count`. Also by name, not index: `Call { func_name: String }`
(16 resolution sites in 12 files, §2). It is out of S6 scope and listed as a separate item.

### 10.2 Consumer sites (grep-level, measured on `c7bbb95`)
A site = a line that matches an ID variant pattern (`SirExpr::Var`, ...) or an ID field
name. Method: `grep -cE` per file. These are an upper bound: a line may match twice, and
a same-named field in an unrelated type can be counted. The exact count comes from the
compiler error list after the first change, not from this grep.

| zone | files | variant lines | field lines | notes |
|---|---:|---:|---:|---|
| SIR definition `src/ast.rs` | 1 | 9 | 24 | owner of the contract |
| S5 zone (`frontend.rs`, `frontend_v10_intrinsics.rs`, `futamura.rs`, `futamura_typed_pool_tests.rs`) | 4 | 476 | 184 | `frontend.rs` alone: 288 / 117 |
| **frozen**: `sir_verify.rs` 46/19, `sir_scope_confinement.rs` 99/8, `tiers.rs` 21/0 | 3 | 166 | 27 | cannot change without unfreeze |
| **downstream consumers in `src/`** | **38** | **1645** | **695** | list in 10.3 |
| `src/typed_ids.rs` (typed module itself) | 1 | 1 | 0 | |
| tests (`tests/*.rs`) | 56 | 472 | 91 | |
| examples (`examples/lifetime_bench.rs`) | 1 | 12 | 1 | |

### 10.3 Downstream consumer files (38), by pass family, lines = variant + field
- **Optimizer / rewrite:** `ssa_opt.rs` 329, `supercompile.rs` 256, `superopt.rs` 150,
  `sroa_escape.rs` 180, `whole_prog.rs` 93, `vectorizer.rs` 103, `loop_nest.rs` 52,
  `scev.rs` 23, `stoke.rs` 18, `egraph.rs` 9, `pgo_branch.rs` 8, `multiversion.rs` 2 (≈1 220)
- **Codegen / backend:** `codegen_x86_64.rs` 296, `regalloc.rs` 124, `codegen_aarch64.rs` 41,
  `codegen_riscv64.rs` 23, `lir_x86_64.rs` 8, `cost_model.rs` 7 (≈500)
- **Safety / lifetime / contracts:** `trust.rs` 140, `across_await.rs` 83, `sir_lifetime.rs` 67,
  `sir_init.rs` 55, `sir_memory_contracts.rs` 39, `async_safety.rs` 36, `sir_ranges.rs` 34,
  `hw_safety.rs` 29, `sir_regions.rs` 18, `sir_types.rs` 14, `sir_effects.rs` 10,
  `sir_param_contracts.rs` 13, `intrinsic_contracts.rs` 6, `sir_simd.rs` 1, `sir_physical_abi.rs` 1 (≈550)
- **Tooling / oracle / driver:** `oracle_vm.rs` 19, `memory_oracle.rs` 14, `reference_eval.rs` 13,
  `comptime_mega.rs` 14, `main.rs` 12 (≈72)

### 10.4 Contract change: options
**A. Staged, dual fields with a boundary adapter (recommended).** Keep the raw `usize`
fields. Add a typed field next to each one (for example `base: SlotId`, `block: BlockId`,
`StrRef`). The constructor asserts `typed.index() == raw` on every emitted node.
Consumers migrate one family at a time, and each slice has its own gate. The frozen
`sir_verify.rs` keeps reading the `usize` fields during every slice, so **no unfreeze is
needed until the last slice**. The last slice removes the raw fields. That slice touches
`sir_verify.rs`, `tiers.rs` and `sir_scope_confinement.rs`, so it needs a decision.
- Cost: dual state in every node (memory, constructor checks) during the migration.

**B. One-shot contract change.** Change all 31 fields and rebuild every consumer in one
PR. This touches the frozen files from day one, so the unfreeze comes first. The diff is
about 2 500 lines across about 100 files. Review is hard, and the byte gate only runs at
the end, so a regression cannot be localised.

Recommendation: **A**. The unfreeze is then a single, late, small decision, and every
slice has a byte-for-byte gate.

### 10.5 Slices and hour estimates (estimates, not measured)
Assumptions: mechanical edits guided by the compiler; one full gate per slice (full
`cargo test --release --no-fail-fast` ≈ 70 min on 2 cores, measured in S5; 150-pair byte
compare; harness 6×10); +30 % contingency.

| slice | scope | est. hours |
|---|---|---:|
| S6.0 | typed fields + constructor assertion in `ast.rs`, `typed_ids.rs`; no consumer change | 6 |
| S6.1 | producers: `frontend.rs` (288/117), `frontend_v10_intrinsics.rs`, S5-zone `futamura.rs` | 12 |
| S6.2 | optimizer family (≈1 220 lines, 12 files) | 25 |
| S6.3 | codegen family (≈500 lines, 6 files) | 15 |
| S6.4 | safety / lifetime family (≈550 lines, 15 files) | 15 |
| S6.5 | tooling / oracle family (≈72 lines, 5 files) | 4 |
| S6.6 | tests (56 files, ≈560 lines) and the example | 12 |
| S6.7 | remove raw fields; frozen files updated (needs decision) | 8 |
| **total** | | **≈ 97** (range 70–125) |

### 10.6 Gate tests per stage
Every stage: full `cargo test --release --no-fail-fast`; 150-pair byte-for-byte against a
fresh `main` (separate target dirs, neutral source dir); harness 6×10 (cyclic hash must
stay `78ebf9ad…`); O2 harness sha256 of the 16 golda binaries unchanged.
- S6.0: unit tests for the typed handles; a test that `typed == raw` holds on every emitted node of the corpus.
- S6.1: `compile_fail`/unit tests for stale or foreign handles (E0920–E0922 paths).
- S6.2–S6.6: binary byte equality is the main gate. Frozen files stay byte-equal to `main`
  (blob comparison, as in S5).
- S6.7: `sir_verify.rs` with typed fields; the frozen-file diff is reported, not hidden.

### 10.7 What blocks implementation
1. **Unfreeze decision for `sir_verify.rs`** (and for `tiers.rs`, `sir_scope_confinement.rs`).
   Required only for S6.7 under option A, and from day one under option B.
2. **P2 wave decision: per-function `Arc` storage** (`CompiledProgram.funcs: Vec<Arc<SirFunc>>`,
   `benchmarks/p2_sealed_boundaries_plan.md` §4). It changes the same `SirFunc` and
   `CompiledProgram` surface. S6 and P2 need an agreed order. Both at once conflict on
   `frontend.rs`, `main.rs` and the verifier entry points.
3. P2 also depends on the P5 gate ("incremental == full on corpus"), which does not exist yet.
   This does not block S6.0–S6.6, but it limits what P2 can claim.
4. Coordinator approval of the ≈97 h budget and of the slot in the track order.

Not in S6 (separate items): `Call { func_name }` by-name resolution (16 sites / 12 files,
§2); the S5 frontend `RefineFact.slot` (closed as unreachable, §9).
