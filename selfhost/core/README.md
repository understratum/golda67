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
