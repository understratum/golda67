# GOLDA R2 — Driver Container Audit and Design (A5)

Status: **audit + design only** (plan §R2, D-R2). No container code lands in this change;
implementation is the next slice and is **gated on A6 storage foundations merging**
(`selfhost/core/{region,slot_vector,handle,checkpoint}.gld`).

Measured on head `9003074` (merge of `origin/main` at `c2e4627`, containing the whole merged
R1 wave `#263`–`#276`). Read-only inputs: `90878ef` coordination journal
(`arena/2b627d7a-golda67`, fetch-don't-edit), `#267` source-graph receipt, `#266` C1 binding
receipt, `#277` A1 R2 ledger + B0 fixed-limit inventory, `#278` A2 checked arithmetic.

## 0. Headline findings

Four statements, each verified at head by reading the code and by the measurements in §2.

**(a) The driver's traversals are already iterative and already worklist-shaped.** `grep` over
`selfhost/driver/*.gld` finds **no self-recursion in any pass**; `project_graph`
(`project_loader.gld:87-139`) runs `while depth > 0` over a caller-supplied `stack` array and
carries a resume cursor. So there is no stack-depth cliff and no algorithm rewrite needed.
What is wrong is the *representation* the worklist and the colour live in.

**(b) There is no 127-object mask in this stack.** §R2 exit 3's "fixed 127-object masks"
describes B0, not the driver: the only `127` in `selfhost/driver/**` is two exit-status signal
masks (`project_driver.gld:49`, `runtime/host/linux_process.gld:13`), and the `1u128 << …`
place/loan sets live in `src/sir_lifetime.rs` (`:368`, `:1227`, `:1289`, `:1383`, `:1389`,
`:1409`, plus the `while cells < 128` pool fill). A5's obligation to exit 3 is therefore
**capacity-shaped**, not mask-shaped: replace fixed-size input-derived tables with declared,
growable, sparse-dense containers, and hand B0 the same bitmap so its 128-bit sets have one
implementation to migrate to. Overstating this would have put A5 in B0's zone; it does not go
there.

**(c) Colour is a dense word *inside* the node record, and stack safety is an unstated
three-step consequence of it.** `Node = [device, inode, path off, path len, source off,
source len, scan cursor, color]` (`project_loader.gld:6-7`), with colour at
`nodes[node * 8 + 7]` (`:100`, `:112`, `:131-135`). Nothing checks `depth < len(stack)` —
it is safe only because (i) a node is pushed only when its colour is 0 and painted 1 in the
same step, so each node is on the stack at most once, (ii) node count is capped by
`state[0] >= len(nodes)/8 → Err(-7)` (`:26`), and (iii) `len(stack) >= capacity` is asserted
once at entry (`:91`). Those three facts are spread over two functions and one comment. **Any
change to where colour lives must re-establish this chain in one place or it becomes a silent
out-of-range write into the caller's array.** That is the single most dangerous latent item in
the audit and it is the reason §5's invariants are normative rather than advisory.

**(d) The graph record table is mutated by traversal, so a graph is not a value.** The scan
cursor is consumed in place — `nodes[node * 8 + 6] = edge.next` (`:117`) — and colour is
written at `:100/:112/:134`. The retry ladder's own comment states the cost: "Each retry
reloads from entry after all previous owners/fds have been freed" (`project_heap.gld:102`),
i.e. a capacity failure throws away the whole graph and re-reads every file, because the
traversal left no resumable state. Moving cursor and colour out of the record table (§4.1,
§4.2) turns retries into cheap resumes and makes the record table an immutable published
snapshot — which is what D-R2's "handles bound to owner **and revision**, growth invalidates
views" needs from a graph.

## 1. Inventory — fixed tables, cursors, and limits

All `file:line` at head `9003074`. "Consumer" = who is bounded by it.

### 1.1 Static arena (`project_bundle.gld`, `project_bundle_diagnostic.gld`)

| Item | Site | Semantics | Resident cost |
| --- | --- | --- | --- |
| `paths: [u8; 65536]` | `project_bundle.gld:7`, `project_bundle_diagnostic.gld:24` | path pool, `int` lanes | 512 KiB for 64 KiB of paths |
| `sources: [u8; 262144]` | `:8`, `:25` | source pool, `int` lanes | 2 MiB for 256 KiB of sources |
| `nodes: [int; 512]` | `:9`, `:26` | 8 words/node ⇒ **64 nodes** | 4 KiB |
| `state: [int; 4]` | `:10`, `:27` (diag `[int; 8]`) | cursors, **not** a bitmap | 32/64 B |
| `stack: [int; 64]` | `:11`, `:28` | DFS stack, exactly `capacity` | 512 B |
| `order: [int; 64]` | `:12`, `:29` | reverse post-order, exactly `capacity` | 512 B |
| `scratch: [u8; 4096]` | `:13`, `:30` | joined-path scratch | 32 KiB |

**`state` is a cursor vector, not a bitset.** Documented at `project_loader.gld:7`
(`State = [node count, path bytes, source bytes, order count]`), used at `:26` (`state[0]` =
node count), `:27/:50` (path cursor), `:28/:51` (source cursor), `:113-114` (`state[3]` =
order length), and the optional diagnostic tail `state[4..8] = phase, node, anchor, candidate`
(`:75-86`). Two observations for the design:

* **The same array has two meanings depending on its length**: `project_graph` requires
  `len(state) >= 4` (`:90`) and writes the tail only `if len(state) >= 8` (`:80`). A
  length-dispatched struct is invisible at the call site — `project_bundle.gld:10` passes the
  4-word shape and silently gets no diagnostics, while `project_bundle_diagnostic.gld:27`
  passes 8. The container design must make these two shapes two types.
* The 8-word layout is duplicated with different widths in the bundle and diagnostic bundle.
  Two copies of one capacity contract is how the first mismatch is introduced.

Derived, exact consequences: **64 nodes is the static ceiling** (`512/8`), and colour is
1 word/node → **32 KiB of colour for the 4096-node heap ceiling, where a bitmap needs 512 B
(64×)**. The static pass additionally cannot exceed 64 nodes because `stack`/`order` are
sized `capacity` and validated against it (`:91`).

### 1.2 Heap caps (the real R1 growth path)

| Limit | Sites | On violation |
| --- | --- | --- |
| `node_count ≤ 4096` | `project_heap.gld:16`, `project_publication.gld:16` (+`:110`), `project_driver_snapshot.gld:13`, `project_bundle_new.gld:6-7`, `project_bundle_timed.gld:15-16`, `project_driver.gld:35-36` | `-7` (`project_loader.gld:26`) |
| `paths ≤ 1 MiB` | same set | `-36` |
| `sources ≤ 16 MiB` | same set | `-27` (measured §2.4) |
| `scratch ≤ 64 KiB` | same set | `-36` (`project_loader.gld:94`) |
| inclusive limits, doubling ceiling | `project_heap.gld:107-109`, `:118-126` | retry, then `-5` |
| byte views cost **8×** logical size in VA | `project_heap.gld:20-21` | budget fact, not an error |

The four numbers are retyped at **seven** sites, and the *code→growth* mapping is retyped at
**four** (`project_heap.gld:118-126`, `project_publication.gld:118-123`,
`project_driver_snapshot.gld:190-194`, plus the predicate at `project_driver_snapshot.gld:17`).
Single-sourcing limits **and** their growth meaning is §4.4's job.

### 1.3 Traversal internals (`project_loader.gld`)

| Item | Site | Note |
| --- | --- | --- |
| `capacity = len(nodes) / 8` | `:89` | node ceiling derived from record width, not declared |
| `len(nodes) % 8 != 0 or len(state) < 4 → -22` | `:90` | |
| `len(stack) < capacity or len(order) < capacity → -22` | `:91` | the only stack-shape assertion |
| **no `depth < len(stack)` check** | `:133-134` | safety via colour (§0c); unenforced |
| destructive resume cursor `nodes[node*8+6] = edge.next` | `:117` | graph not a value (§0d) |
| `for i in 0..state[0] { nodes[i*8]==device and nodes[i*8+1]==inode }` | `:24-26` | **O(n) dedupe per node ⇒ O(n²)**, keyed on `(device, inode)` *already* |
| `len(path) > len(paths) - path_at → -36` | `:29` | subtraction-form bound (per `:36` comment) |
| `sources.slice(source_at, len(sources))` | `:31` | short read → `-27`, fail-closed (§2.4) |
| degenerate 1-element fixtures | `:183-189` | |

Fan-out is **not** capped by the record layout: imports come from a scanner over the source
bytes (`project_scan_node:64-68`, `project_next_import`, cursor at word 6), so a node may
have any number of children. §R2's concern here is the cursor's *location*, not its width.

### 1.4 Artifacts

| Item | Site | Complexity |
| --- | --- | --- |
| `len(order) < 1 or > 4096 or len(nodes) != len(order)*8 → -22` | `project_source_map.gld:38` | |
| `node < 0 or node >= len(order) → -22` | `:42` | index domain check (good precedent) |
| duplicate-order scan | `:43` | **O(n²)** |
| `nodes[at+7] != 2 → -22` (colour read from the record) | `:51` | |
| NUL scan over every path byte | `:52` | O(total path bytes) |
| source-extent overlap scan | `:53-57` | **O(n²)** |
| `count < 1 or > 4096 → -22`; `count > nodes_capacity → -7` | `project_map_artifact.gld:44-45` | |
| quad-overlap scan | `:57` | **O(n²)** |
| `source_size > sources_capacity - source_used → -27` | `:71` | underflow-safe by subtraction form |
| magic `GLDMAP1\0`, 24 B/node header | `:40-41` | |

### 1.5 Binding (`project_binding.gld`, from `#266`)

| Item | Site | Note |
| --- | --- | --- |
| `[u8; 144]` fstat record, `used != 144 → -5` | `:137,:140` | pinned host layout (`runtime/host/linux_metadata.gld:15,22,30`) |
| `len(scratch) < prefix → -36` | `:162` | container precondition, not a policy choice |
| `span < 1 or span > 4095 → -36` | `:179` | bound = openat2 path limit |
| `len(text) > len(pool) → -27` | `:203` | source-size overflow signal reused consistently |
| policy resolve word `14` = `NO_MAGICLINKS\|NO_SYMLINKS\|BENEATH` | `project_bind_resolve()` | `NO_XDEV` deliberately off; grammar is the deterministic authority (C1 receipt §6) |

### 1.6 Process/runtime adjacency

| Item | Site | Note |
| --- | --- | --- |
| `for errno in 1..4096` linear wait-status decode | `project_driver_snapshot.gld:161,165`, `project_heap.gld:87`, `project_publication.gld:91` | **O(4096) per call, 4 copies** |
| `argc ≤ 4107`, `arguments: [u8; 65536]` | `project_driver.gld:26,55` | argv pool bound |
| packed argv ≤ 64 KiB, ≤ 4096 entries | `runtime/host/linux_process.gld:3-4` | host contract |
| `raw & 127`, `report[4] & 127` (signal field) | `linux_process.gld:13`, `project_driver.gld:49` | the only `127`s in the stack |
| `scratch/storage [u8; 8192]` | `project_driver_run.gld:48`, `artifact_copy.gld:10` | |
| `[u8; 512]`, `[u8; 64]` | `project_scan.gld:162,186,164` | `len(text) > len(data) → Err(-27)` |
| `[u8; 144]` metadata, `extra != 256 → Err(-27)` | `runtime/host/linux_source_io.gld:22` | |

## 2. Cost model — measured

Method: driver built `gld build -O0` (`/tmp/gldtest/drv-r2`), projects generated on disk, one
`snapshot` per project, wall clock + child peak RSS from `getrusage(RUSAGE_CHILDREN)`;
artifact preflight (`project_map_artifact_check`) timed in its own process. Kernel `6.1.158`,
x86-64. `-O0` deliberately: the shape must be the algorithm's, not the optimiser's.

### 2.1 Growth in N (entry importing N modules; fan-out = N)

| N | wall | per node |
| --- | --- | --- |
| 64 | 2.4 ms | 0.037 ms |
| 256 | 11.0 ms | 0.043 ms |
| 1024 | 77.7 ms | 0.076 ms |
| 2048 | 256.8 ms | 0.125 ms |
| 4095 | 552.7 ms | 0.135 ms |
| 5000 | 218.7 ms | — rejected `status -7 phase 3`, no partial output |

Superlinear through the range that matters (per-node cost grows **3.6×** from 64 → 4095). The
O(n²) pairs — dedupe (`project_loader.gld:24-26`), duplicate-order
(`project_source_map.gld:43`), overlap (`:53-57`, `project_map_artifact.gld:57`) — are why
small projects cost more per node than large ones do. Chain topology (fan-out 1) is the same
order: 1024 → 56.2 ms, 4095 → 521.5 ms. **Node count drives cost, not shape.**

Artifact preflight decode on the same projects: 256 → 4.9 ms (0.019 ms/node), 1024 → 67.3 ms
(0.066), 4095 → 1064.8 ms (**0.260** ms/node). A **13.6× per-node growth** across 16× nodes,
and the preflight costs **1.9× the build it is checking** at the ceiling. Highest-value
single fix in §2.

### 2.2 Memory

| Project | peak RSS |
| --- | --- |
| ≤ 4095 nodes, sources ≪ 1 MiB | flat **~10.9 MiB** |
| 14.0 MiB sources (7 × 2 MiB) | **14.7 MiB** (bundle 14 680 093 B, map 14 680 546 B) |

So the 8× word-lane note (`project_heap.gld:20-21`) is a **virtual-address** cost, not a
resident one; RSS tracks the pools actually in use (~1.0× source bytes). VA is where the cap
bites:

| `ulimit -v` | tiny 2-file project | 14 MiB source project |
| --- | --- | --- |
| ≤ 16 MiB | **SIGSEGV (139)** | SIGSEGV (139) |
| 24 MiB | runs | — |
| 96 MiB / 128 MiB | runs | `-12` at phase 2 (`ENOMEM`, diagnosed) |
| ≥ 160 MiB | runs | runs (≈ 11× VA for 14 MiB of sources) |

The ≤16 MiB crash is **not driver-specific**: `fn main() -> int { return 7 }` built the same
way also SIGSEGVs at 16 MiB and runs at 24 MiB, independent of the size of a static array in
the program. It is the runtime image/heap reservation failing to map with no handler — a B1
fact, but it is the real lower bound on what "a budget" can mean, and it violates D-R2's rule
that exhaustion be *diagnosed* rather than a signal. Flagged in §8.4, not fixed by A5.

### 2.3 Fail-closed behaviours to preserve (all verified)

* `N = 5000 > 4096` → `-7` at phase 3, **no partial artifacts**.
* ENOMEM above the VA floor → `-12` at phase 2, **no partial artifacts**.
* Source pool exhaustion → `-27`, **node not published** (§2.4).
These are the semantics D-R2 requires; no container may introduce a path that dies in the
kernel instead.

### 2.4 Source-pool exhaustion boundary (new measurement)

Project: `entry.gld` 52 B importing `a.gld` 46 B importing `b.gld` 406 B (total 504 B), run
through `project_graph` directly with fixed pools:

| `sources` pool | errno | nodes published | last published extent |
| --- | --- | --- | --- |
| 52 (entry exactly fills) | **`-27`** | 1 | node 0: off 0, len 52 |
| 53 (1 B left) | **`-27`** | 1 | |
| 498 (6 B short of total) | **`-27`** | 2 | node 1: off 52, len 46, colour 2 |
| 504 (exact fit) | 0 | 3 | all black, `state[2] = 504` |

Confirmed good: fail-closed, nothing published past the failure, `-27` (EFBIG) is the source
capacity signal and the ladder grows on it (`project_heap.gld:121`,
`project_publication.gld:121`, `project_driver_snapshot.gld:17,192`).

Confirmed as a design constraint — **`-36` is overloaded across two independent capacities**
(path pool and scratch), which the code itself admits: "The bounded graph uses -36 for both
path cache and scratch" (`project_heap.gld:122-123`). Consequence: a path overflow forces a
scratch doubling and vice versa, so a project that needs one grows both. Containers must
signal **per-capacity** exhaustion, or a new container adds a code the four-copy ladder does
not know. §4.4 makes the code→capacity mapping single-sourced with the limits.

### 2.5 Error taxonomy (current, complete)

`-5` contract/retry-exhausted · `-7` node count · `-12` ENOMEM · `-17` EEXIST · `-22` invalid
shape or index domain · `-27` source bytes · `-36` path **or** scratch. Any new code introduced
by a container must be added to all four ladder copies in the same change, or better: replaced
by §4.4's single mapping.

## 3. Requirements derived from the live consumers

### 3.1 `#267` source graph (`src/frontend.rs:22796-24400`)

B0's graph is allocator-shaped: `BTreeMap<SourceModuleIdentity, SourceModule>` + canonical
`order: Vec<_>` + `retained`/`edges` maps, DFS colour as a **separate sparse** `BTreeMap<_, u8>`
defaulting white via `unwrap_or(0)`, iterative `Vec<(identity, next_edge_index)>` stack, no
fixed node cap, and a single clamp `u32::try_from(span).unwrap_or(u32::MAX)` (`:22825-22826`) —
a saturating cast, which D-R2 forbids for capacity arithmetic.

Copy three properties, not a fourth:

1. **Colour separate from the record table.** B0 does; the driver stores it at `word 7`.
   Separating them is what makes the record table immutable-after-publish possible (§0d).
2. **The stack carries the resume cursor.** B0 stores `(identity, next_edge_index)`; the
   driver stores the cursor in the record instead. Move the cursor into the worklist and the
   graph regains value semantics.
3. **Ordering is its own output vector** — an aborted traversal leaves no half-written
   topological order. The driver already does this (`order`, `state[3]`).
4. **Do not copy** the comparator-ordered identity map. B0's key order is lexical on identity
   bytes; the driver's node order is insertion order, and artifact bytes depend on it
   (`project_source_map.gld:38`'s `len(nodes) == len(order) * 8` contract). Keep index-major
   storage **plus** an explicit identity key; the `#267` byte-identity gate keeps its
   authority only if insertion order survives.

### 3.2 `#266` C1 binding

Binding is **per-path, in pop order**, authority = `(device, inode)` read while a descriptor is
open below the root fd, every component re-resolved under that descriptor. Consequences:

* **Pop order must be deterministic** (§5 I5) — a binding result is attributable to a node
  forever after, so a container that reorders or compacts while live invalidates results.
* **Key = `(device, inode)`, which is already the dedupe key** (`project_loader.gld:24-26`).
  The map is therefore a drop-in for that loop, and it must keep the loop's position:
  **lookup before the read**, so duplicates cost no I/O.
* **No fd in a container** (D-R2: handles are owner+revision, not bare ints). Store the
  `#266` identity triple only; a decoded `GLDMAP1` carries `device=0/inode=node/color=2`, so a
  decoded map never substitutes for the binding pass — keep that asymmetry.
* **Scratch preconditions survive**: `len(scratch) < prefix → -36` (`project_binding.gld:162`)
  is a container-construction requirement; a map that outgrows the fixed scratch must surface
  the same `-36`, not a new code.
* **Stopping is attributable**: `#266`'s rule is errno before any fd is retained, so the
  worklist must report *which* element and *which* errno (§4.1 `stopped_at`).

### 3.3 B0 128-bit masks — the boundary of A5's job

`src/sir_lifetime.rs`'s `1u128 << …` sets are B0's, owned by A1/B0. A5's obligation is
contractual: provide the driver's bitmap with the properties those masks want (O(1)
membership, ascending iteration, declared capacity, exhaustion as an error) so there is **one**
implementation to migrate to, and publish this document as the reconciliation note. A5 must not
ship a driver-local alternative that B0 later reconciles with a second one. Where the driver
genuinely needs the sparse half is measured in §2: many nodes, few coloured — 4096 nodes with
30 dirty costs 32 KiB word-per-node (today) / 512 B dense / 240 B sparse.

## 4. Design: three containers + a budget

Transitional placement per D-R2: `selfhost/core/*.gld` with per-file receipts, final
`compiler/core/` at migration. A5 is the consumer; A1 owns code, A2 owns arithmetic, B1 owns
storage primitives. Prefix follows the driver (`project_*`); `int` is the 64-bit word
throughout; all width changes go through A2's checked helpers (no `u16`/`u48` literals exist in
Golda, and none are proposed).

### 4.1 Worklist (`selfhost/core/project_worklist.gld`)

Replaces `stack` (`project_loader.gld:91`, `project_bundle.gld:11`) and the in-record cursor
`nodes[at+6]`.

```
struct WorkItem { node: int, cursor: int }
struct Worklist { items: ^WorkItem, capacity: int, len: int, order: int,
                  stopped_at: int, stop_errno: int }
fn worklist_new(capacity: int, order: int, status: ^int) -> Result<Worklist>
fn worklist_push(w: ^Worklist, item: WorkItem) -> Result<int>
fn worklist_pop(w: ^Worklist) -> Result<WorkItem>
fn worklist_peek(w: ^Worklist) -> Result<WorkItem>
fn worklist_len(w: ^Worklist) -> int
fn worklist_is_empty(w: ^Worklist) -> bool
fn worklist_stop(w: ^Worklist, index: int, errno: int) -> int
fn worklist_free(w: Worklist) -> int
```

1. **Bounded by construction.** `capacity` is fixed at `worklist_new`; a push at capacity
   returns a diagnosed exhaustion code and leaves `len` unchanged. No silent doubling — growth
   is the budget owner's decision (§4.4), which keeps the ladder at
   `project_heap.gld:118-126` readable. (I1)
2. **It owns the cursor, so records stop changing.** `WorkItem.cursor` replaces `word 6`;
   after publishing, the node table is read-only except colour, which §4.2 also moves out.
   Result: a retry can resume instead of reloading (§0d), and the published graph is a value
   that A6's handles can bind to `(owner, revision)`. (I4)
3. **Depth is checked by the container, not implied by colour.** `worklist_push` returns
   exhaustion when `len == capacity` — the invariant of §0c becomes one local assertion
   instead of a three-site consequence. (I1, I12)
4. **Deterministic pop order** (`order` ∈ {LIFO, FIFO}, fixed at construction, never
   re-sorted internally). Binding attribution and artifact byte-identity depend on it. (I5)
5. **`stopped_at` + `stop_errno` are part of the value**, so "I stopped at element k with
   EFBIG" needs no caller-side guesswork. (I7)
6. **`peek`/`pop` return copies**, never `^WorkItem` into the backing store — the language
   already rejects borrow-across-mutation (`E0901`), and D-R2's view-invalidation rule makes a
   live reference into the table wrong by construction.
7. **Constructor returns an owner**; every `Err` path releases it (linear-owner discipline,
   `#275` B1c). (I10)

### 4.2 Reachability bitmap (`selfhost/core/project_bits.gld`)

Replaces the word-per-node colour at `nodes[node*8+7]`, and is the representation B0's
`1u128 << …` sets can move to.

```
struct Bits { words: ^int, nwords: int, nbits: int, count: int, mode: int }
fn bits_new(nbits: int, status: ^int) -> Result<Bits>   // dense: ceil(nbits/64) words
fn bits_reset(b: ^Bits) -> int
fn bits_test(b: ^Bits, index: int) -> Result<bool>      // out of domain -> Err(-22)
fn bits_set(b: ^Bits, index: int) -> Result<bool>       // "changed"
fn bits_clear(b: ^Bits, index: int) -> Result<bool>
fn bits_count(b: ^Bits) -> int
fn bits_next_set(b: ^Bits, from: int) -> Result<int>    // ascending, -1 at end
fn bits_free(b: Bits) -> int
```

| | dense words | small sorted set |
| --- | --- | --- |
| memory | `ceil(n/64) × 8 B` (4096 → 512 B) | `k × 8 B` |
| `test` | O(1) | O(log k) |
| iterate ascending | O(n) | O(k) |
| promote to dense | when `k > n / 64` | |

1. **Index domain is checked.** Today it cannot be: with colour as a record field,
   `nodes[node*8+7]` for `node ≥ capacity` writes **into the next record's `device` field**
   rather than faulting — the only thing preventing it is `:26`'s node cap. `bits_*` return
   `-22` for `index < 0`, `index >= nbits`. This closes §R2 exit 3's "no silent alias". (I2)
2. **Three colours as two bitmaps** (`gray`, `black`), never a 2-bit-packed word: packing
   invites `1u128 << 2*i` shift idioms that A2's pins guard (`#270`/`#271` must not regress).
   `color(i) = black(i) ? 2 : gray(i) ? 1 : 0` is a **pure function**, so
   `project_source_map.gld:51`'s `nodes[at+7] != 2` check becomes `bits_is_black(i)` with
   byte-identical semantics. (I3)
3. **Capacity declared as a function of the node table**: `bits_new(len(nodes)/8)` — the
   `nodes`↔colour relation becomes an argument, not an arithmetic coincidence. (I3)
4. **Growth invalidates**: a `Bits` bound to `nbits` refuses reuse against a larger table
   (`Err`), per D-R2. (I3)
5. **No silent wrap**: only two arithmetic forms permitted — `index / 64` and `index % 64`
   feeding one shift — both pinned by T-B2 at `nbits ∈ {1,63,64,65,127,128,129,4095,4096,4097}`.
   (I2)
6. **`count` maintained on every mutation**, so "all nodes black before emission" is O(1)
   instead of the O(n) loop `project_source_map.gld:40-58` runs today.
7. `bits_reset` exists because the retry ladder reloads from entry
   (`project_heap.gld:102`): a reused bitmap must be cheaply restorable to white.

### 4.3 Key → record map (`selfhost/core/project_map.gld`)

Replaces the O(n²) scans (§2.1) and makes the identity explicit.

```
struct Key { device: int, inode: int, path_off: int, path_len: int }
struct Entry { key: Key, node: int, source_off: int, source_len: int }
fn map_new(capacity: int, status: ^int) -> Result[GraphMap]
fn map_insert(m: ^GraphMap, key: Key, node: int) -> Result<int>   // Err(-17) if present
fn map_lookup(m: ^GraphMap, key: Key) -> Result<int>
fn map_len(m: ^GraphMap) -> int
fn map_at(m: ^GraphMap, i: int) -> Result<Entry>                  // ascending key order
fn map_first_overlap(m: ^GraphMap, off: int, len: int) -> Result<int>
fn map_free(m: GraphMap) -> int
```

1. **Key = `(device, inode)` + path tiebreak.** This is literally the existing dedupe
   predicate (`project_loader.gld:24-26`) and the `#266` binding identity, so the map is a
   **drop-in for that loop**, not a new concept — and it must stay *before* the read so
   duplicates cost no I/O.
2. **Sorted array + binary search for the first landing; no hash.** Rationale: deterministic,
   byte-reproducible, total key order structural rather than a collision policy, and
   `O(log n)` lookup turns §1.3's O(n²) dedupe into O(n log n) at the 4096 ceiling without
   A2 needing to bless hash arithmetic. If reviewers prefer hashing now, the probe bound and
   its errno must be written down first (D-R2 forbids a wrap in hash arithmetic) — §8.1.
3. **Insertion order preserved separately** as the node index, so `order` and artifact bytes
   stay stable (§3.1 property 4). Key order and record order are different axes; the map keeps
   both.
4. **Overlap checks become range scans** (`map_first_overlap`): sort extents by `(off, len)`,
   compare neighbours — O(n log n) + O(n) replacing `project_source_map.gld:53-57` and
   `project_map_artifact.gld:57`. **The index reported must be the original record index**,
   not the sorted position, because both callers report "first overlapping pair" today. (I9)
5. **Duplicate identity = duplicate node**, one diagnosed code: `-17` (matching the existing
   `EEXIST` meaning) rather than `-22` as the scans use now. §8.3 asks A1 to ratify the change
   before code; artifact bytes are unaffected because no code is stored in the artifact.
6. **`map_at` returns a copy** (no `^Entry` into the table), per D-R2 view invalidation. (I6)

### 4.4 Budget (cross-cutting)

```
struct Budget { nodes: int, path_bytes: int, source_bytes: int, scratch_bytes: int }
fn budget_check(b: ^Budget, nodes: int, path_bytes: int, source_bytes: int) -> Result<int>
fn budget_grow(b: ^Budget, errno: int, limits: ^Budget) -> Result<bool>  // the code→growth map
fn lane_cost(bytes: int) -> int        // bytes * 8, A2-checked, named instead of commented
```

* **One declaration** of `4096 / 1 MiB / 16 MiB / 64 KiB`, replacing seven copies (§1.2).
* **One mapping** of errno → which capacity grows, replacing four ladder copies and making the
  `-36`-overloading of §2.4 an explicit, visible compromise until per-capacity codes exist.
* Costs stated in **residents and lanes separately** (`lane_cost`), because §2.2 measured that
  the 8× is VA, not RSS — the budget must not double-count it.
* **Floor awareness**: refuse a total VA demand below the measured ~20 MiB image floor unless
  the caller opts out, and document that an over-tight budget must produce `-12`, never a
  signal (§2.2, §8.4).
* **No new errno taxonomy**: `-5/-7/-12/-17/-22/-27/-36` only, so no test or artifact changes
  meaning. (I8)

## 5. Invariants (normative)

| # | Invariant | Enforcement |
| --- | --- | --- |
| I1 | No container grows silently; every growth is a budget decision by the owner. | `push`/`insert` at capacity ⇒ diagnosed exhaustion |
| I2 | No index or capacity arithmetic wraps, or addresses outside its declared domain. | A2 checked helpers; domain checks in `bits_*`/`map_*`; T-B1, T-B2, P5 |
| I3 | Colour capacity and node capacity are declared together; views die when the collection grows. | `bits_new(len(nodes)/8)`; T-B6 |
| I4 | Traversal is iterative, resumable, and each edge is examined once. | `WorkItem.cursor`; T-W4 |
| I5 | Pop order is deterministic for a given input. | T-W3 + the `#267` artifact byte-identity gate |
| I6 | Container identity is the binding identity `(device, inode)` + path; **no fd is stored**. | `Key` layout; T-M1 |
| I7 | Stopping is attributable: element index and errno from the same structure. | `stopped_at`; T-W5 |
| I8 | A failure leaves no partial artifact, and no existing code changes meaning. | §2.3/§2.4 preserved; T-E3 |
| I9 | Duplicate/overlap semantics — *which* index is reported — unchanged. | T-M3, T-S2 |
| I10 | Every `Err` path releases every owner acquired. | linear-owner discipline; T-L1 |
| I11 | No fixed-size array holds an input-sized collection. | only `report`, `diagnostic`, declared-domain `scratch`, and host records (`[u8; 144]`) remain fixed |
| I12 | **Depth ≤ stack capacity is asserted by the container**, not implied by colour placement. | T-W2, T-W7 (the §0c chain, tested at the 64/4096 boundaries) |
| I13 | Published node records are not mutated by traversal. | cursor moved out; T-R1 (record bytes identical before/after a full traversal) |

## 6. Test specification

Tier discipline from `#266`: every suite passes at **`-O0`, `-O1`, `-O2`, `-O3`** — this driver
has been bitten twice by optimiser-dependent behaviour (`E0901` write-before-view, a
const-folded `0 == (2 % 2)`).

### 6.1 Unit — containers in isolation (spec: A5, owner: A1)

| ID | Case |
| --- | --- |
| T-W1 | FIFO and LIFO pop sequences match the reference exactly |
| T-W2 | push at capacity ⇒ exhaustion code, `len` unchanged, no write past `capacity` (guard bytes) |
| T-W3 | determinism: same input ⇒ same sequence, at all four tiers |
| T-W4 | each edge examined at most once, on diamonds and multi-parent graphs |
| T-W5 | `stopped_at` reports the element index and errno of the failure |
| T-W6 | empty pop ⇒ diagnosed, not a sentinel the caller must guess |
| T-W7 | **§0c chain**: 64-node and 4096-node chains — depth never exceeds capacity; after colour moves out of the record, a deliberately mis-painted node still cannot overflow the stack |
| T-B1 | `test/set/clear` at `-1`, `0`, `nbits-1`, `nbits`, `nbits+1` ⇒ `Err(-22)` for the last two |
| T-B2 | word/bit split boundaries `nbits ∈ {1,63,64,65,127,128,129,4095,4096,4097}` |
| T-B3 | colour derivation equals the old `nodes[at+7]` values for the **same 64-node graphs** across all topologies in the existing `project_loader.gld` tests |
| T-B4 | `bits_count` == `bits_next_set` scan length after every random mutation (property) |
| T-B5 | sparse→dense promotion at `k > n/64` is semantically invisible |
| T-B6 | `Bits` reused against a larger table ⇒ `Err` |
| T-M1 | key total order independent of insertion order; `(device, inode)` ties broken by path |
| T-M2 | duplicate key ⇒ one diagnosed code, and **lookup happens before the read** (no I/O for a duplicate — assert with fd counts) |
| T-M3 | overlap reported index is the **original** record index |
| T-M4 | adjacent extents `[0,4)`/`[4,8)` do not overlap; identical extents do |
| T-M5 | zero-length extent, `off == pool_len`, `off + len > pool_len` ⇒ existing `-36`/`-7` |
| T-M6 | empty map: `map_at(0)` diagnosed, `map_len == 0` |
| T-R1 | published record bytes unchanged by a full traversal (I13) |
| T-L1 | every error path releases every owner (compile-time owner check + runtime allocation count) |

### 6.2 Property / randomised (plan §R2 exit 1)

* **P1 — model equivalence.** Random DAGs `n ≤ 4096`, `m ≤ 6n`, random edge-insertion order:
  new traversal's reverse post-order equals the B0 model output
  (`src/frontend.rs:22796-24400`) after index↔identity mapping. Fixed seeds recorded in the
  receipt.
* **P2 — bitmap algebra** against a reference `Vec<bool>` under random mutation.
* **P3 — key-order independence.** Random inserts: lookup, `map_len`, first-overlap answer
  invariant.
* **P4 — capacity monotonicity.** Success at budget `B` ⇒ success at `B' ≥ B`; failure at `B`
  ⇒ same reason for all `B' < B`.
* **P5 — no-wrap sweep.** Every arithmetic site at `0, 1, nbits-1, nbits, nbits+1,
  INT_MAX-1, INT_MAX`, expectations computed by a checked model, never by the code under test.

### 6.3 Negative / adversarial (expected values are measured, §2.3–2.4)

* Cycles (self-loop, 2-cycle, long chain-cycle) ⇒ diagnosed cycle error naming the node, as
  B0 does; **no unbounded worklist growth**.
* `node_count ∈ {4095, 4096, 4097, 5000}` ⇒ `-7` at phase 3 with no output for the last two
  (today's exact behaviour, pinned).
* Source pool boundaries `{exact fit, 6 B short, 1 B left, exactly full}` ⇒ `-27` and no node
  published past the failure (§2.4, verbatim).
* Path vs scratch overflow ⇒ assert `-36` on both and record that both capacities grow
  (§2.4's admitted over-allocation), so the compromise is *tested*, not folklore.
* Escape fixtures from `#266` (`/tmp/mx/{plain,link→plain,up→outside,sub/inner}`,
  `/tmp/mx/outside`): `EXDEV` for `../x` and `/abs/x`, `ELOOP` for a symlink under
  `NO_SYMLINKS`, in-root open succeeds — the resolve word stays `14`.
* ENOMEM under `ulimit -v` **above** the floor (96/128 MiB for a 14 MiB-source project) ⇒
  `-12`, no partial output. Below the floor the harness must **refuse** the case rather than
  report a crash (§2.2).
* Artifact tampering: truncated `GLDMAP1`, `count ∈ {0, 4096, 4097}`, wrong magic ⇒
  `-22`/`-7` unchanged (`project_map_artifact.gld:40-45`).
* A capacity code the ladder does not know ⇒ must terminate with `-5`, never spin
  (`project_heap.gld:115` `while true`).

### 6.4 Large graphs beyond current thresholds (plan §R2 exit 2)

| ID | Scale | Proves |
| --- | --- | --- |
| T-G1 | `n = 10 000` (2.4× cap), chain | completes under a raised budget; failure mode is a *budget*, not an arithmetic wall |
| T-G2 | `n = 100 000`, random DAG, `m = 10n` | worklist peak ≤ declared bound; colour = 12 500 B (vs 781 KiB word-per-node); wall within the §6.4 exit criteria |
| T-G3 | `n = 1 000 000`, paths ≈ 64 MiB, sources = 0 | the 4096 wall is gone; `path_bytes > 1 MiB` now needs an explicit raise ⇒ must diagnose `-36` naming the limit |
| T-G4 | fan-out star, `n = 100 000` | one node with 99 999 children: cursor lives in the worklist, records stay immutable (I13) |
| T-G5 | 100 000 extents, half overlapping | first-overlap answer **identical** to a reference O(n²) implementation (I9) |
| T-G6 | `n = 100 000`, dirty sets `k ∈ {1, 30, 1000, n}` | sparse-dense crossover is a win or a tie, never a regression |
| T-G7 | sources `20 MiB` (> 16 MiB cap) | diagnosed `-27`/`-12`, no partial artifact, ladder terminates |

**Machine-readable exit criteria for slice 2** (so "beyond current thresholds" is checkable):

1. For `n ≤ 4096`, driver wall time within **1.5×** of the §2.1 table at `-O0`.
2. For `n ∈ {10 000, 100 000}` the driver **completes** where today it returns `-7`.
3. Artifact preflight **sub-linear per node** at `n = 4095`: today 0.260 ms/node with 13.6×
   growth from `n = 256`; the target is **≤ 2×** growth across the same 16× span.
4. Colour memory at `n = 100 000` **≤ 13 KiB** (today 781 KiB word-per-node; 64× at every `n`).
5. No test may depend on `ulimit -v < 24 MiB`.
6. All four ladders reduced to one `budget_grow` call site, and the seven limit copies reduced
   to one `Budget` declaration (grep-countable).

### 6.5 Rust-side acceptance

Extend `tests/project_driver_runtime_tests.rs` (13 tests at head) with at least:

* **R-B1** colour/node capacity agreement for projects of 33, 64, 65 nodes (the §0c/§1.1
  boundaries) — must be diagnosed, never corrupt.
* **R-B2** the §0c chain after colour moves: a mis-painted node cannot overflow `stack`.
* **R-B3** single declaration: limits read from one place, asserted to agree across loader,
  publication, and driver paths (kills the seven copies).
* **R-B4** wait-status decode without the `1..4096` scan — same answers for all pinned codes;
  a pure swap, do it with step 1 so four copies go to one.
* **R-B5** §2.4 source-exhaustion boundary table as executable expectations.

## 7. Migration order (next slice, gated on A6)

1. **Budget + `budget_grow`** (§4.4) — no behaviour change; kills 7 limit copies + 4 ladders
   first so every later step measures against one number. Tests R-B3, R-B4.
2. **Bits** (§4.2) in `project_loader.gld` / `project_bundle*.gld`; colour leaves `word 7`.
   Fixes §0c/§1.1. T-B1…T-B6, T-B3 equivalence, R-B1.
3. **Worklist** (§4.1); cursor leaves `word 6`, `word 7` removed from the record ⇒
   record table becomes immutable-after-publish. Fixes §0d. T-W1…T-W7, T-R1, R-B2.
4. **Map** (§4.3) inside `project_source_map.gld` / `project_map_artifact.gld`; kills the
   three O(n²) scans and the O(n) dedupe. T-M1…T-M6, T-G5.
5. **Scale gates** T-G1…T-G7 + receipt: `file:line` before/after, §2.1 re-measured, exact
   head, checks named individually.

Steps 2 and 3 each land alone so a reviewer sees one representation change at a time, and so
the `#267` byte-identity gate keeps its authority at every step.

## 8. Open questions for D-R2 / review

1. **§4.3.2 sorted array vs hash.** A5 recommends hash-free for the first landing (determinism
   beats asymptotics at `n ≤ 4096`). If A1 wants hashing now, write the collision/probe policy
   and its errno *before* code — D-R2 forbids a wrap in hash arithmetic.
2. **`int` index at `n = 1 000 000`.** Words are 8 B, so T-G3's tables are ~8 MB per index
   array before byte-lane cost. A 32-bit index halves it, but that is A2's promotion/shift
   territory (`#270`/`#271` pins must not regress). Flagged, not decided.
3. **`-17` vs `-22` for duplicate identity** (§4.3.5) and **splitting `-36` into path-only and
   scratch-only codes** (§2.4): both change which code a caller sees, so both need A1 + C2
   sign-off before slice 2, and both are the kind of change that must not be discovered later
   by a failing test.
4. **Artifact schema version.** `GLDMAP1` encodes `count ≤ 4096` at 24 B/node
   (`project_map_artifact.gld:40-44`). Raising the cap changes bytes on disk: `GLDMAP2` (clean
   break) or a versioned header field? A5 needs one answer before step 4; interacts with
   `#273` (A4 artifact publication).
5. **The ~20 MiB VA floor** (§2.2) is B1/runtime-host, not A5. A5 will refuse to *test* below
   it and will treat `-12` above it as success-with-diagnosis. Recommend adding the floor to
   the §R2 remainders list beside R1's pinned gaps (no-timeout, no-capture-quota, E0902
   non-x86_64 rejection).
6. **C2 coupling.** `report[4] & 127` (`project_driver.gld:49`) and the 4096-entry argv bound
   (`linux_process.gld:3-4`) are C2's. If a container changes how many nodes are reported per
   chunk, C2 re-measures. Nothing here changes them; noting the seam.
7. **B0 handoff.** §3.3 asks A1 to confirm that `project_bits` is the migration target for
   `src/sir_lifetime.rs`'s 128-bit sets, so exit 3 is closed once, in one place.
