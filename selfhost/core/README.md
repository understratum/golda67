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

- `vector.gld`: `r2_vec_init`, `r2_vec_push`, `r2_vec_get`, `r2_vec_set`,
  `r2_vec_len`, `r2_vec_capacity`, `r2_vec_handle`, `r2_vec_free`.
- `byte_builder.gld`: `r2_builder_init`, `r2_builder_push`,
  `r2_builder_pack`, `r2_builder_unpack`, `r2_builder_handle`,
  `r2_builder_len`, `r2_builder_capacity`, `r2_builder_free`.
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
the old contents and permits a retry; a failed growth also advances the
revision conservatively, so old handles fail closed rather than risking an
alias.  If revision arithmetic itself overflows during growth or clear, the
metadata is retired but the returned storage owner is still live: always rebind
it and free it.  Initialization failures return an empty, freeable owner.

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

Growth (including a conservatively rejected growth attempt) and clear advance
revision; free retires the lifecycle, and reinitialization after free advances
revision.  Old handles are rejected.  Arena allocation alone does not
reallocate and thus does not invalidate existing handles.

### Tests and receipt

From the repository root, with a compiler built from this tree:

```sh
golda test -O0 selfhost/core/native_tests.gld
golda test -O2 selfhost/core/native_tests.gld
cargo test --offline --test r2_core_tests
```

The native suite covers checked arithmetic edges, repeated growth, deterministic
randomized model comparisons, packed byte boundaries, stale/forged handles,
free/reuse, arena exhaustion, allocation refusal, and buffers larger than 64
KiB.  `docs/GOLDA_R2_VEC_RECEIPT.json` records the exact targeted evidence and
its limitations.  It is not a full-build or all-target certification.

## Transitional R2/A3 string interner

`interner.gld` is a Golda implementation of a byte-string interner for the
transitional `selfhost/core` tree. It does not use Agent 6's `Vec`, a hidden
allocator, or a second byte-storage buffer.

### API and ownership

- `Id { owner_id, index }` is a nominal, stable ID. It is distinct from every
  other Golda struct type, including structs with the same fields.
- `StringHandle { owner_id, revision, index }` is the access handle. A root
  handle has `index == -1` and is accepted only by `intern` as write authority.
- `init` initializes the metadata slice. `root_handle` mints a fresh root;
  `handle_for_id` mints a fresh handle for a stable ID.
- `intern(storage, state, bytes, handle)` deduplicates byte-for-byte and
  appends a new byte string. `storage` is the first caller-owned `&mut [u8]`;
  all interned bytes live in that slice. `state` is caller-owned metadata.
  A new entry bumps `revision`; deduplication does not. IDs and their indices
  remain stable when the caller supplies a larger slice over the same storage.
- `resolve_id(storage, state, id)` retrieves a `StringView`; `resolve` accepts
  an existing handle. Both validate metadata, owner, revision, index, and
  bounds before returning a borrowed byte slice.
- Growth is explicit: pass a larger slice over the same backing array. The
  initial-slice growth test starts with length 2 and continues with length 16.
  Exhausting byte or metadata capacity returns `-12`; checked arithmetic
  overflow returns `-75`. Other failures return `-18`, `-116`, or `-22`.
  Validation and capacity checks precede every write.

The required Golda tests cover identical and binary-string deduplication,
empty strings, growth beyond the initial slice, stable IDs, stale reads and
writes, foreign owners, malformed metadata, and transactional exhaustion.

### Merge and safety boundary

**TODO merge:** after Agent 6's Vec/builder/arenas foundation is merged, merge
this transitional storage API with that foundation. Do not introduce a hidden
`Vec` dependency in this file.

Handle-mediated reads and writes fail closed on owner/revision mismatch. A
returned `StringView.data` is nevertheless a raw borrowed slice, not a scope
capability. The current Golda compiler accepts a copied raw slice after a later
mutable call; it does not provide the D3 invalidation guarantee by itself.
Callers must reacquire a view through `resolve`/`resolve_id` after any structural
mutation. This limitation is recorded in `receipt.json` and is not claimed as a
complete D3/scope-capability implementation.

Run the suite with:

```sh
target/debug/golda test -O0 selfhost/core/interner.gld
```

The Rust integration harness runs the same suite at O0, O1, O2, and O3 and
checks the nominal-ID compile failure.
