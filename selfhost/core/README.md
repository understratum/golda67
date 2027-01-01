# Transitional R2/A3 string interner

`interner.gld` is a Golda implementation of a byte-string interner for the
transitional `selfhost/core` tree. It does not use Agent 6's `Vec`, a hidden
allocator, or a second byte-storage buffer.

## API and ownership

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

## Merge and safety boundary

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
  Each high-water slot record is `[offset, length, hash, value, status]`, with
  status `0` empty, `1` active, or `2` tombstone. Removal leaves tombstones and
  never moves or reclaims key bytes.
- Every successful overwrite, new insertion, removal, explicit grow, and
  reinitialization bumps `revision`. All handle-mediated operations validate
  owner, revision, metadata, capacities, index, and bounds before access. Stale
  handles return `-116`;
  foreign owners return `-18`; malformed state or capacity transitions return
  `-22`; exhaustion returns `-12`; checked overflow returns `-75`.
- `map_grow` and `set_grow` require larger slices over the same caller-owned
  backing arrays. They return a fresh root and invalidate every old handle.
  Passing a larger slice without grow is rejected rather than silently adopted.
  Validation, overflow checks, and capacity checks precede the first write, so
  storage or metadata exhaustion has no partial insertion.

The hash is a deterministic polynomial hash (`131`, modulus `1000000007`).
Lookup uses deterministic linear probing over the high-water slot count and
records the first empty/tombstone slot. After a hash and length match, the full
key is compared byte-for-byte; distinct colliding keys therefore never alias.
The collision tests include a real polynomial-hash collision and remove/reinsert
checks for both keys.

No borrowed views are exposed in this increment. `set_get` returns a
revisioned handle, not a raw slice, and every handle-mediated access revalidates
it after mutation. Caller-owned raw slices are not capabilities. As with other
slice APIs, supplying larger slices over the *same* backing arrays is a caller
contract; capacity checks do not prove pointer identity.

**TODO merge:** after Agent 6's Vec/builder/arenas foundation is merged, merge
this transitional map/set storage API with that foundation. Do not introduce a
hidden `Vec` dependency in this file.

Run the suite with:

```sh
target/debug/golda test -O0 selfhost/core/maps_sets.gld
```

The Rust integration harness `tests/maps_sets_core_tests.rs` runs the same 32
tests at O0, O1, O2, and O3 and checks the nominal-handle compile failure.
Verification details are in `selfhost/core/maps_sets_receipt.json`.
