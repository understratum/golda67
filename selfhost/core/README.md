# Transitional R2 `selfhost/core` catalog

This file catalogs the storage-core and string-interner components. Their APIs,
ownership rules, growth policies, and safety boundaries are kept separate below.

## R2 transitional storage core (A6)

This directory is a **transitional `selfhost/core` increment**, not a claim that
R2 or the Golda compiler rewrite is complete.  It provides a growable word Vec,
a packed byte builder, and a fixed-capacity typed word arena over the existing
fallible `OwnedBuf` host primitive.

### Why the owner and metadata are separate

Golda currently rejects some resize/result forms when a linear `OwnedBuf` is
nested in an aggregate.  These modules therefore keep the linear owner as a
separate value and keep copyable metadata in a caller-owned `[int; 8]` state.
No raw pointer, erased owner, shared `Box` reference, or infallible `alloc_buf`
fallback is used.  Every buffer access still goes through checked host
intrinsics.

The state layout is:

| word | meaning |
| --- | --- |
| 0 | length / bytes used / arena words used |
| 1 | capacity in the container's unit |
| 2 | logical owner id |
| 3 | revision |
| 4 | last result (value, packed word, or allocation offset) |
| 5 | last error (`0` or a negative code) |
| 6 | lifecycle: 0 empty, 1 live, 2 freed/retired |
| 7 | element stride, or bytes per packed word |

A caller must use a unique nonnegative owner id for each independently owned
collection, keep the owner/state pairing intact, and free before reinitializing
a live state.  These are explicit API invariants, not a proof that arbitrary forged
metadata is safe.  Handles contain owner id + revision + index/range; they are
not bare IDs and contain no host pointer.

### API overview

- `vector.gld`: `r2_vec_init`, `r2_vec_push`, `r2_vec_reserve`, `r2_vec_get`,
  `r2_vec_set`, `r2_vec_len`, `r2_vec_capacity`, `r2_vec_handle`, `r2_vec_free`.
- `byte_builder.gld`: `r2_builder_init`, `r2_builder_push`,
  `r2_builder_pack`, `r2_builder_unpack`, `r2_builder_handle`,
  `r2_builder_len`, `r2_builder_capacity`, `r2_builder_reserve`,
  `r2_builder_free`.
  Bytes are packed little-endian, eight per `OwnedBuf` word; capacity is in
  bytes and storage length is checked in words.
- `arena.gld`: `r2_arena_init`, `r2_arena_alloc`, `r2_arena_get`,
  `r2_arena_set`, `r2_arena_handle`, `r2_arena_clear`, `r2_arena_used`,
  `r2_arena_capacity`, `r2_arena_free`.  The element stride is a positive
  power of two words.  Allocation zeroes its range and returns the offset in
  `state[4]`; a handle describes the complete allocated word range.
- `storage.gld`: common initialization/free, lifecycle, and local checked
  add/multiply/growth/alignment/byte-to-word helpers.

Storage-taking operations consume the input owner and return the owner to use
next, including on error.  Always rebind to that returned value.  `free`
functions consume the owner and return only a status.  A failed resize preserves
the old contents and permits a retry; a failed ordinary growth also advances the
revision conservatively, so old handles fail closed rather than risking an
alias.  Capacity-only reserves are the exception: a failed reserve preserves the
revision.  If revision arithmetic itself overflows during ordinary growth or
clear, the metadata is retired but the returned storage owner is still live;
reserve overflow instead returns `-75` with LIVE metadata intact.  Always rebind
the returned owner and free it.  Initialization failures return an empty,
freeable owner.

Errors are returned in `state[5]`: `-22` invalid bounds/metadata, `-61` stale
owner/revision, `-12` resource exhaustion, and `-75` checked arithmetic
overflow.  Host allocation errors are propagated as negative statuses.  The
kernel OOM-kill case remains outside recoverable allocation, as in the existing
host contract.

### Growth policy

Vec and byte-builder growth use checked arithmetic, a minimum of eight units,
and checked doubling, never below the required length.  Vec units are words;
builder units are bytes, with storage rounded up to whole words.  This is a
policy choice, not an allocation guarantee or a proof of success.  Arena is
fixed-capacity and reports `-12` instead of silently returning an unchanged
length when full.

Growth (including a conservatively rejected ordinary growth attempt) and clear
advance revision; free retires the lifecycle, and reinitialization after free
advances revision.  Old handles are rejected.  `r2_vec_reserve` and
`r2_builder_reserve` are capacity-only: `required` is the complete capacity in
the container's unit, a no-op reserve preserves the revision, a successful
reserve advances it once, and a failed reserve preserves capacity, revision,
contents, and the usable owner.  Arena allocation alone does not reallocate and
thus does not invalidate existing handles.

### Tests and receipt

From the repository root, with a compiler built from this tree:

```sh
golda test -O0 selfhost/core/native_tests.gld
golda test -O2 selfhost/core/native_tests.gld
cargo test --offline --test r2_core_tests
```

The native suite covers checked arithmetic edges, repeated growth, deterministic
randomized model comparisons, packed byte boundaries, stale/forged handles,
free/reuse, transactional byte-builder reserve, arena exhaustion, allocation
refusal, and buffers larger than 64 KiB.  `docs/GOLDA_R2_VEC_RECEIPT.json` records the exact targeted evidence and
its limitations.  It is not a full-build or all-target certification.

## Transitional R2/A3 string interner

`interner.gld` is a Golda byte-string interner backed by one packed R2
`byte_builder` owner.  Each record contains an eight-byte little-endian length
followed by exactly that many payload bytes.  The caller owns a 17-word metadata
state: eight interner words, the builder's eight-word state in words 8 through
15, and a persistent lifetime epoch in word 16.  The builder slice remains
exactly eight words (`[8, 16)`); it does not include the epoch.  There is no
caller-owned byte slice, hidden allocator, or second storage owner.  The
single-owner representation also avoids Golda's unsupported nested linear
aggregate result forms; it does not imply a Vec or maps/sets convergence.

### API and ownership

- `Id { owner_id, epoch, index }` is a nominal, stable ID within one interner
  lifetime.  It is distinct from every other Golda struct type, including
  structs with the same fields.  `epoch` is a lifetime generation, not the
  insertion/handle `revision` in metadata word 1.  `id_eq` compares owner, epoch,
  and index.
- `StringHandle { owner_id, revision, index }` is the access handle.  A root
  handle has `index == -1` and is accepted only by `intern` as write authority.
- `init` and `init_with_capacity` initialize the metadata and return
  `InitResult { storage: OwnedBuf, error }`.  `root_handle` mints a fresh root;
  `handle_for_id` mints a fresh handle for a stable ID.
- `intern(storage, state, bytes, handle)` returns `InternResult` containing the
  owner to use next, an `Id`, and an error.  It deduplicates byte-for-byte and
  appends a new record.  A new entry bumps `revision`; deduplication does not.
  IDs and indices remain stable when the foundation grows the buffer.
- `resolve` and `resolve_id` return `ResolveResult` containing the owner, a
  `StringView`, and an error.  `StringView` is a copyable descriptor with
  owner/revision/index/offset/length fields, not a borrowed slice.  Use
  `view_byte(storage, state, view, index)` to read a byte; it revalidates the
  current handle and complete record table before the read.
- `free_interner` consumes the owner and returns a status.  Owners returned by
  initialization or any other operation, including error results, must be
  rebound and eventually consumed; an initialization failure returns an empty,
  freeable owner.

A fresh initialization starts at lifetime epoch 1.  The free/reinitialization
transition advances that persistent epoch once: `free_interner` retires the old
lifecycle, and the next `init`/`init_with_capacity` installs the checked next
epoch.  Ordinary insertion and foundation growth change only the insertion
revision in `state[1]`; they do not change the epoch or invalidate stable IDs.
`handle_for_id` validates in the exact order **owner → bounds → epoch**.  Thus a
foreign owner returns `-18`, an invalid index returns `-22` (including B1 before
a fresh entry), and a stale epoch returns `-116`; `resolve_id` inherits the same
check.  Epoch overflow returns `-75` before any metadata write, leaving existing
LIVE metadata and its owner intact, analogously to revision overflow.

The public `Id`, handle, insertion, and resolution meanings are preserved:
IDs remain nominal and stable, handles carry owner/revision authority, duplicate
insertion returns the existing ID without a revision bump, and resolution
rejects stale, foreign, or malformed access.  The owner and result representations
are adapted to Golda's linear `OwnedBuf` rules.  The former raw `view.data`
borrow is intentionally replaced by the revalidated descriptor above rather
than by a caller-owned byte slice.

Every storage-taking operation follows the foundation rule: consume the input
owner and always rebind to the returned owner, including on error.  Result
structs are plain (not tagged `Result`) because the current Golda ownership
checker does not permit linear owners in inactive tagged-union payloads.

### Growth and fail-closed validation

Before the first write of a new record, `intern` checks all count, revision,
header, payload, and checked-arithmetic limits and calls
`r2_builder_reserve` for the complete record size.  The foundation uses checked
minimum-eight/double growth, including checked byte/word conversion overflow.
Once reserve succeeds, the header and payload pushes are capacity-only.  A
failed reserve preserves contents, capacity, revision, and the usable owner.
An unexpected post-reserve foundation
inconsistency retires the interner instead of publishing partial metadata.

Every scan validates the complete record table before exposing a result:
record headers, payload extents, checked length decoding, count bounds, and the
final used-byte extent are checked.  Errors retain the interner meanings `-18`
foreign owner, `-116` stale revision or lifetime epoch, `-22` invalid
state/handle/bounds, `-12` resource exhaustion, and `-75` checked overflow.  The
transitional lookup scans records; no maps/sets convergence or asymptotic maps
claim is included.

### Safety boundary and tests

Handle-mediated reads and writes fail closed on owner/revision/index mismatch,
and ID-mediated resolution additionally checks the lifetime epoch.  This file
exposes no raw `StringView.data` slice.  A copied view descriptor is not a
capability by itself; callers must reacquire it after structural mutation, and
`view_byte` performs the validation again.  Epoch does **not** make public
struct fields unforgeable: a caller can forge an `Id` with the current owner,
epoch, and index (the C5 forgeability class remains).  This is not a claim of
complete D3 scope-capability enforcement for arbitrary raw slices outside this
API or an adversarial capability boundary.

Run the suite at every tier with:

```sh
target/debug/golda test -O0 selfhost/core/interner.gld
target/debug/golda test -O1 selfhost/core/interner.gld
target/debug/golda test -O2 selfhost/core/interner.gld
target/debug/golda test -O3 selfhost/core/interner.gld
golda check -O0 selfhost/core/interner.gld
golda check -O1 selfhost/core/interner.gld
golda check -O2 selfhost/core/interner.gld
golda check -O3 selfhost/core/interner.gld
cargo test --offline --test interner_core_tests
cargo test --offline --test r2_p8_real_driver_tests
cargo test --offline --test input_budget_tests
```

The eleven Golda tests cover identical and binary-string deduplication, empty
strings, foundation growth with stable IDs, stale reads and writes, foreign
owners, malformed metadata, binary view reads, multi-byte record lengths and
packed boundaries, stale-epoch rejection and epoch-aware equality, checked
revision/epoch overflow, and allocation refusal.  The Rust integration harness
runs the suite at O0, O1, O2, and O3, checks the nominal-ID compile failure, and
performs import-aware compile/translation validation through
`compile_file_with_options` at every tier.  The real-driver integration harness
also runs its native interner traces, including the epoch-overflow transaction,
at O0, O1, O2, and O3.  The CLI `check` path uses the same local-import bundling
as the file APIs; its import-aware checks and the `input_budget_tests`
regression are recorded in `receipt.json`.  Local import
bundling also accepts hyphenated absolute paths, with a regression covering that
case.  Exact commands, hashes, and targeted limitations are recorded there.
This is not a full R2/compiler completion claim, and no maps/sets convergence is
included.

## Transitional R2 maps and sets

`maps_sets.gld` provides byte-keyed maps and sets without Agent 6's `Vec`, a
hidden allocator, or a second byte-storage buffer. The first caller-owned
`&mut [u8]` slice stores keys. The caller-owned `&mut [int]` slice stores the
header, slot records, and map word values. A map is therefore `bytes -> word`
(Golda `int`); a set stores the same byte keys with a zero word value.

### API and ownership

- `map_init` and `set_init` initialize the caller-owned metadata. Reinitializing
  a valid existing container clears its records and advances `revision`; it
  cannot reset the revision to resurrect an old root. `map_root_handle` and
  `set_root_handle` mint fresh root capabilities. `MapHandle` and `SetHandle`
  are distinct nominal structs; they cannot be substituted for one another or
  for the internal handle.
- `map_get` returns `Result[Option[int], int]`, so an absent key is distinct
  from a stored zero. `map_insert` overwrites an existing value and returns a
  fresh handle. `map_remove` returns the old value in `Option`, and
  `map_contains` returns `0` or `1` in `Result[int, int]`. `map_value` reads a
  value through an entry handle.
- `set_get` returns `Option[SetHandle]`, `set_insert` is idempotent for a
  duplicate key, `set_remove` returns `0` or `1`, and `set_contains` returns
  `0` or `1`. Set duplicates and absent removals do not change the revision.
- The header is `[owner, revision, used, active, slots, storage_cap, state_cap]`.
  The declared record capacity is `(state_cap - 7) / 5`; `slots` is the
  high-water mark (one past the highest nonzero-status record), so records may
  be sparse. Each record is `[offset, length, hash, value, status]`, with status
  `0` empty, `1` active, or `2` tombstone. Removal leaves tombstones and never
  moves or reclaims key bytes.
- Every successful overwrite, new insertion, removal, explicit grow, and
  reinitialization bumps `revision`. Handle-mediated operations validate
  owner, revision, header/capacities, index, and every touched record before
  access. Stale handles return `-116`; foreign owners return `-18`; malformed
  state or capacity transitions return `-22`; exhaustion returns `-12`; checked
  overflow returns `-75`. `container_self_check` performs the deeper
  whole-container hash/range/duplicate validation for tests and shape changes;
  ordinary operations do not perform pairwise whole-table scans.
- `map_grow` and `set_grow` require larger slices over the same caller-owned
  backing arrays. They return a fresh root and invalidate every old handle.
  Passing a larger slice without grow is rejected rather than silently adopted.
  If the record capacity changes, metadata is rehashed in place using only the
  caller's arrays and one scratch record; key bytes stay in place and tombstones
  become empty records. Validation, overflow checks, and capacity checks precede
  the first write, so storage or metadata exhaustion has no partial insertion.

### Complexity

Ordinary handle-mediated operations do not rescan the whole container. Header
and anchor checks are constant-time; a linear probe is O(record capacity) in
the worst case, with expected constant probe length when the load is bounded
and hashes are well distributed. Explicit `container_self_check`,
reinitialization, and capacity-changing growth retain whole-container
validation; pairwise overlap and duplicate checks can therefore be quadratic
in the record count. The differential benchmark in
`benchmarks/maps_sets_differential.py` measures the ordinary paths without that
global validation tax.

The hash is a deterministic polynomial hash (`131`, modulus `1000000007`).
Lookup uses deterministic linear probing over the declared record capacity;
tombstones are skipped and an empty slot terminates the probe. The first
insertion uses slot zero as an anchor, with an active-anchor comparison to keep
that entry reachable without changing the normal probe order for other keys.
After a hash and length match, the full key is compared byte-for-byte; distinct
colliding keys therefore never alias. The collision tests include a real
polynomial-hash collision and remove/reinsert checks for both keys.

No borrowed views are exposed in this increment. `set_get` returns a
revisioned handle, not a raw slice, and every handle-mediated access revalidates
its owner, revision, header, anchor, and touched records after mutation.
`container_self_check` provides the explicit whole-container validation.
Caller-owned raw slices are not capabilities. As with other slice APIs,
supplying larger slices over the *same* backing arrays is a caller contract;
capacity checks do not prove pointer identity.

**TODO merge:** convergence with Agent 6's Vec/builder/arenas foundation is a
separate slice after #284. Do not introduce a hidden `Vec` dependency in this
file; this resync does not include that convergence.

Run the suite with:

```sh
target/debug/golda test -O0 selfhost/core/maps_sets.gld
```

The Rust integration harness `tests/maps_sets_core_tests.rs` runs the same 32
tests at O0, O1, O2, and O3 and checks the nominal-handle compile failure.
Verification details are in `selfhost/core/maps_sets_receipt.json`.
