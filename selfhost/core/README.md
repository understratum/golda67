# R2 transitional storage core (A6)

This directory is a **transitional `selfhost/core` increment**, not a claim that
R2 or the Golda compiler rewrite is complete.  It provides a growable word Vec,
a packed byte builder, and a fixed-capacity typed word arena over the existing
fallible `OwnedBuf` host primitive.

## Why the owner and metadata are separate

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

## API overview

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

## Growth policy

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

## Tests and receipt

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
