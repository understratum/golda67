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
| `len(stack) < capacity or len(order) < capacity → -22` | `:91` | the only stack-shape assertion — **step 3**: `project_worklist_words_for(capacity) > len(items)`, two words per node |
| **no `depth < len(stack)` check** | `:133-134` | safety via colour (§0c); unenforced — **closed in step 3**: `push` refuses at capacity, `state[10]` tracks the high-water mark, and `project_graph` re-checks `depth <= capacity` before returning (I12) |
| destructive resume cursor `nodes[node*8+6] = edge.next` | `:117` | graph not a value (§0d) — **gone in step 3**: the cursor is `WorkItem.cursor`, and `project_scan_node` takes it as an argument |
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

Two disjoint classes. **Retryable** means the budget can act on it; everything else is
terminal and must surface unchanged. The classification is data in one place
(`selfhost/driver/project_budget.gld`, `project_budget_growth`), not a property of four ladders.

| code | meaning | class | lane acted on |
| --- | --- | --- | --- |
| `-5` | contract violated / retry exhausted | terminal | — |
| `-7` | node table full | **retryable** | nodes (lane 0) |
| `-27` | source bytes exhausted | **retryable** | sources (lane 2) |
| `-36` | path cache **or** scratch exhausted | **retryable** | paths + scratch (lanes 1, 3) |
| `-12` | ENOMEM (`owned_try_alloc` refused) | terminal | — |
| `-17` | EEXIST / duplicate identity | terminal | — |
| `-22` | invalid shape or index domain | terminal | — |
| `-61` | stale handle: owner+revision no longer current | terminal | — |
| `-75` | checked arithmetic overflow (A2) | terminal | — |

* **`-36` stays overloaded** (D-R2-DRV 3b). The bounded graph reports one code for two caches;
  splitting it would change what a caller observes, so it is grown as a pair and the compromise
  is written down once instead of being folklore in four comments.
* **`-61` is new with the A6 core and is explicitly NOT a capacity signal.** A stale
  owner+revision pair means the caller reused an invalidated view; no amount of extra capacity
  fixes it. It must be terminal by contract, and is pinned by a test rather than left to a
  default branch.
* **`-75` was already in use before this slice** — 12 occurrences in the audited zone
  (`project_source_map.gld:22,25,63`, `project_map_artifact.gld:76`, `binary_wire.gld:6`,
  `clock_decode.gld:5-6`, Windows host windows) and it coincides with A6's `R2_ERR_OVERFLOW`.
  The previous list in this section omitted it, which was wrong, not merely incomplete.
* The container code the A6 core returns is `0 / -22 / -61 / -12 / -75`; the driver adds
  `-5 / -7 / -17 / -27 / -36`. Nothing else may be introduced without a §8 entry.
* **Historical:** "added to all four ladder copies" was the old rule. Step 1 of §7 replaced the
  copies with the single owner; `grep` for `1..4096` outside `project_budget.gld` returns
  nothing (§6.4).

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

### 4.0 Ownership form (normative for §4.1–§4.3)

The signatures below were originally written as `struct Worklist { items: ^WorkItem, … }` with
methods taking `^Worklist`. That form is **not expressible in this language** — established by
probe, not by preference (each shape was compiled with `golda build` and rejected):

| attempted shape | result |
| --- | --- |
| owning buffer stored in a struct field, resized in place | `E0201` |
| read-only accessor over a linear (owned) field | `E0202` |
| `fn f(&mut Boxed)` — mutable reference to a boxed owner | `E0114` |
| returning `(owner, value)` as a tuple | `E0009` |
| `free_buf(...)` used as an expression value | `E0111` (it is void) |
| keeping a `buf_slice` view alive across a mutating call | `E0901` invalidated borrow |
| `get_or` over a non-`Array` storage | `E0113` |
| slice taken from an `OwnedBuf` directly (`(&mut buf).slice(…)`) | `E0100` — use `buf_slice` |
| helper takes `state: &mut [int]`, writes it, then returns `empty_buf()`; called twice in one scope | `E0901` in the **caller** |
| fixed array indexed by a loop variable with no bound proof | `E0102` — needs `assert(i < N)` in scope |
| owner consumed in one `match` arm, rebound in the sibling arm | `E0201` — arms are not treated as exclusive |
| `defer { free(owner) }` plus a later `buf_slice(owner, …)`, or a later rebind in a loop | `E0901` indirect loan escapes / `E0201` use of moved |
| nine owner round-trips in one function (`project_graph` shape) | `E0901: borrow solver work limit` at `-O2`/`-O3`; `-O0`/`-O1` pass |
| `buf_slice` loan of an owner returned by a container function, passed on with its state array | `E0901` (both wordings); the same shape over an owner from `r2_alloc_words` and a fixed array compiles |

So every container in §4.1–§4.3 uses the **split-owner form**, which is also what the merged A6
core (`selfhost/core/*.gld`) already does:

* the **owner** (`OwnedBuf`) is passed **by value** and **returned by value**; a mutation that
  can retire or re-establish the buffer must hand it back so the caller rebinds it;
* the **shape** (`len`, `capacity`, `owner`, `revision`, `last-result`, `last-error`,
  `lifecycle`, `aux`) lives in a caller-owned `&mut [int]` state vector — A6's 8-word layout;
* **read-only** operations take a `&[int]`/`&[u8]` view that the caller re-acquires per call from
  the owner, never a stored view;
* a **result** crosses as a scalar in `state[4]`/`state[5]`, never as a reference into the table;
* freeing is a statement, not a value (`free_buf` is void).

Anything in §4.1–§4.3 that contradicts this form is a drafting error; the form wins.

### 4.1 Worklist (`selfhost/core/project_worklist.gld`)

Replaces `stack` (`project_loader.gld:91`, `project_bundle.gld:11` — as-found line numbers, both are
in §1.3's inventory) and the in-record cursor `nodes[at+6]`. **Landed in §7 step 3**, in the caller-owned
`&mut [int]` form below rather than the sketched `OwnedBuf` one, and shipped as
`selfhost/core/project_worklist.gld` + `selfhost/core/project_worklist_tests.gld`.

```
// items: 2 words per slot — [0]=node, [1]=cursor, at slot*2
// state (caller-owned, 8 words): [0]len [1]capacity [2]owner [3]revision
//                                [4]last-result [5]last-error [6]lifecycle [7]order
fn project_worklist_new(items: OwnedBuf, state: &mut [int], capacity: int, order: int) -> OwnedBuf
fn project_worklist_push(items: OwnedBuf, state: &mut [int], node: int, cursor: int) -> OwnedBuf
fn project_worklist_pop(items: OwnedBuf, state: &mut [int]) -> OwnedBuf    // item in state[4], state[7]
fn project_worklist_peek(items: OwnedBuf, state: &mut [int]) -> OwnedBuf
fn project_worklist_stop(items: OwnedBuf, state: &mut [int], index: int, errno: int) -> OwnedBuf
fn project_worklist_len(items: OwnedBuf, state: &mut [int]) -> OwnedBuf    // counts in state[0]
fn project_worklist_free(items: OwnedBuf, state: &mut [int]) -> ()         // void: free_buf is void
// pure observers, taking a re-acquired view, no owner move:
fn project_worklist_is_empty(state: &[int]) -> bool
fn project_worklist_node(items: OwnedBuf, index: int) -> int
```

Outcome is in `state[4]`: `0` ok, `-22` bad shape/domain, `-12` full (no room; growth is the
budget owner's call, §4.4), `-61` stale owner+revision, `-75` arithmetic overflow. The popped
item comes back as two scalars (`state[4]` = node, <s>`state[7]`</s> **`state[8]`** = cursor) because
there are no tuple returns; `WorkItem` stays a conceptual pair, not a struct in a table.

> **Amended as §7 step 3 landed — three contradictions between the sketch above and §4.0's
> normative form, resolved in favour of the form.**
>
> 1. **`state[7]` cannot be both `order` and the popped cursor.** The sketch lists `[7] order` in the
>    state layout and then says the popped cursor lands in `state[7]`. They are the same word, and the
>    container re-reads `order` on *every* pop to decide which end to take — so writing the cursor
>    there would replace the traversal discipline after the first pop and make property 4 unimplementable.
>    `order` keeps `state[7]` (immutable after `worklist_new`, property 4, pinned by T-W3, which asserts
>    `project_worklist_order(state) == mode` after every single pop); the cursor gets the first extension
>    word, `state[8]`.
> 2. **The state vector is 11 words, not 8.** Words 0..7 are exactly the layout above; the sketch's own
>    property 5 needs two more (`stopped_at`, and the `stop_errno` it pairs with is `state[5]`), and
>    property 3's "depth ≤ capacity" is only checkable across a traversal if the container tracks the
>    high-water mark — `state[10]`. So: `8` last cursor, `9` `stopped_at`, `10` depth high-water. A state
>    slice shorter than 11 words answers `-22` **before** any word is written, because writing a result
>    into a short array would be the out-of-range store the caller's shape error was supposed to prevent.
> 3. **`items` is caller-owned storage (`&mut [int]`), not an `OwnedBuf`, and `state[2]` is therefore
>    a reserved tag rather than a buffer owner.** §4.0's last line ("Anything in §4.1–§4.3 that
>    contradicts this form is a drafting error; the form wins") decides this, and §4.2 note 9 measures
>    it: a traversal that holds views for its whole life cannot also hand an owner to a function
>    (E0901 "indirect loan escapes to external memory"), which is exactly why the colour lanes are
>    arrays. `push`/`pop`/`stop` return codes rather than an owner for the same reason, and
>    `project_worklist_free` is a statement: it zeroes the bound storage and retires the binding, and
>    releasing the caller's array or buffer is the caller's (or, for the heap driver, §4.4's) business.
>
> Two more decisions the sketch left open, taken here because the `#267` gate depends on them.
> **`-61` means "released binding"**: every mutator on a state whose `lifecycle` is not `LIVE` answers
> `-61` (T-W/shape test), which is the stale-`(owner, revision)` case property 2 predicts for A6
> handles; `state[2]` is filled with `PROJECT_WORKLIST_UNOWNED` and reserved for that binding.
> **The driver constructs the worklist with `order = LIFO`.** Pop order determines the postorder, the
> postorder determines the record sequence in the artifact, so LIFO is not a preference but the
> byte-identity gate itself; FIFO is a supported, tested container mode (T-W1, T-W7) that no driver
> uses yet. `capacity` is a caller argument — there is deliberately no 4096 or other node constant in
> `project_worklist.gld`, since the ceiling belongs to `project_heap.gld:118-126` and
> `project_map_artifact.gld` as policy (property 1).
>
> The suite lives in `selfhost/core/project_worklist_tests.gld`, not in the API file, for the measured
> reason in §4.2 note 10; `worklist_container_suite_is_green_at_every_tier`
> (`tests/project_loader_runtime_tests.rs`) compiles it at all four tiers in CI and asserts the API
> file itself still answers `running 0 tests`.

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
// words: ceil(nbits/64) int words, in an OwnedBuf (A6 storage), passed and returned by value
// state: [0]count [1]nwords [2]owner [3]revision [4]last-result [5]last-error [6]lifecycle [7]nbits
// handle: ProjectBitsHandle { owner, revision } — captured once, stale after reset/free (-61)
fn project_bits_init(owner_id: int, nbits: int, state: &mut [int]) -> OwnedBuf
fn project_bits_ensure(bits: OwnedBuf, state: &mut [int], handle: ProjectBitsHandle, nbits: int) -> OwnedBuf
fn project_bits_reset(bits: OwnedBuf, state: &mut [int], handle: ProjectBitsHandle) -> OwnedBuf   // count -> 0
fn project_bits_set(bits: OwnedBuf, state: &mut [int], handle: ProjectBitsHandle, index: int) -> OwnedBuf
fn project_bits_clear(bits: OwnedBuf, state: &mut [int], handle: ProjectBitsHandle, index: int) -> OwnedBuf
fn project_bits_next_set(bits: OwnedBuf, state: &mut [int], handle: ProjectBitsHandle, from: int) -> OwnedBuf
fn project_bits_free(bits: OwnedBuf, state: &mut [int]) -> int      // status; `free_buf` is void
// pure observers, over a view the caller re-acquires per call from the owner:
fn project_bits_test(bits: &[int], nbits: int, index: int) -> int   // 0 | 1 | -22 out of domain
fn project_bits_is_black(bits: &[int], nbits: int, index: int) -> int
fn project_bits_color(gray: &[int], black: &[int], nbits: int, index: int) -> int   // 2 | 1 | 0
// metadata, no borrow of the owner:
fn project_bits_count(state: &[int]) -> int
fn project_bits_words_for(nbits: int) -> int
fn project_bits_shape(state: &[int]) -> bool
```

`set`/`clear` answer *did this change the table* in `state[4]` (1 | 0 | -1 refused), so a
re-set of an already-lit bit is a no-op that leaves `count` alone; `next_set` answers the index or
`-1`. Both are why the result cannot be a bare status code.

`project_bits_init` returns the owner and reports failure through `state[4]`/`state[5]` — there is no
`Result<Bits>`: a constructor that must release a partially built owner on every error path
cannot return one (`E0201` on the in-place form, and linear-owner discipline `#275` B1c
otherwise forces six `free_buf` ladders). Dense form only: `mode`/small-set promotion is
dropped, see §4.2 note 8 and §8.1.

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
   `project_bits_next_set` carries the same rule for its **anchor**: `from < 0` is `-22` with
   `state[4] = -1`, refused inertly (count and revision untouched). It originally had only the upper
   bound, so a negative anchor reached `buf_read(bits, -1, 0)` followed by a shift of -1 — the answer
   depended on negative-shift semantics. Ratified in review; pinned in T-B4 with `from = -1` and
   `from = -64`.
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
7. **`reset` is the cheap white-all path, and it invalidates.** It keeps the allocation, zeroes the
   words, sets `count = 0` and advances the revision, so every handle the caller still holds answers
   `-61` instead of silently reading a cleared table. The retry ladder uses it rather than
   free-and-re-init, which is what keeps a retry from costing a reallocation.

8. **Dense only at B0; no small-set promotion mode.** `mode` was dropped from the struct above
   because a two-representation container needs its own equivalence test suite before it is
   worth the risk, and the measured win is already at hand: word-per-node colour is 781 KiB at
   n=100 000, dense `ceil(n/64)×8 B` is 13 KiB (§6.4). Promotion would add a representation
   without adding memory we currently need. Revisit in §8 if a sparse workload appears.

9. **Two caller shapes, both shipped, pinned against each other (step 2).** `project_bits_read`
   answers a point query through the owner (`state[4]` = 0 | 1 | −1, reason in `state[5]`), and
   `project_bits_set_view` / `clear_view` / `read_view` answer the same operations through a
   caller-owned `&mut [int]` of exactly `state[1]` words. The view forms exist because a traversal
   cannot use the owner forms at all four tiers: nine owner round-trips in `project_graph` clear
   `-O0`/`-O1` and fail `-O2`/`-O3` with `E0901: borrow solver work limit`, while a `buf_slice` loan
   of an owner that a container function returned cannot escape into a call alongside its own state
   array (`E0901`, both wordings, measured in `selfhost/core` probes). `project_bits_retire` is the
   metadata half of `project_bits_free`, for callers that retire with the `free_buf` builtin the way
   `project_heap.gld:87-92` does. **T-B10** runs one operation sequence through both forms and
   compares `state[0]`, `state[3]`, `state[4]`, `state[5]` and every bit, so the forms cannot drift.
   Consequence for the migration: the graph bitmaps must be **caller-owned word arrays passed in as
   lane slices** (the `stack`/`order` pattern), not `OwnedBuf`s created inside `project_graph`.
   That is the shape step 2's loader patch will take; the patch as written first (owners inside
   `project_graph`) was reverted rather than shipped at two tiers out of four.

10. **`project_bits_attach` is the lane constructor, and three things about it are measured** (step 2b).
   (a) *Exact width.* `words` must be exactly `project_bits_words_for(nbits)` long, because
   `project_bits_refuse` compares the receiver length against `state[1]`; a padded array attaches and
   then answers `-22` forever. The loader therefore derives the domain **from the lane** — `nbits =
   len(grey) * 64` — which makes exactness structural and lets a caller oversize a lane harmlessly.
   (b) *`&mut` receivers.* All three view forms take `&mut [int]`, not `&[int]`: a lane caller holds a
   mutable slice, and a shared receiver forces a shared-from-mutable reborrow that lives beside the
   mutable alias — `E0901: mutable and shared views of one object are live together` (measured; the
   reads do not write the words, so this is purely a receiver-type consequence). (c) *One handle for
   the traversal.* `set`/`clear`/`read` never advance `state[3]`; only `reset` does (note 7), which is
   what lets `project_graph` take one handle at `attach` and keep it to the return. Pinned in
   `project_loader.gld`'s walk test (`bstate[3] == 0` after twelve mutations).
   Finally: **`test` blocks in an imported module are compiled into every importer.** With the suite
   beside the API, `project_bundle.gld` at `-O0` measured 88 522 bytes against 29 522 before the
   container was imported; the suite now lives in `selfhost/core/project_bits_tests.gld` and the
   bundler is 50 090 bytes. The container API is still ~20 KB of that, which is the honest price of
   the representation change.

### 4.3 Key → record map (`selfhost/core/project_map.gld`)

Replaces the O(n²) scans (§2.1) and makes the identity explicit.

```
// Entry: 8 words/slot (7 used, 1 pad) — [0]device [1]inode [2]path_off [3]path_len
//        [4]node [5]source_off [6]source_len [7]_pad
// state: [0]len [1]capacity [2]owner [3]revision [4]last-result [5]last-error [6]lifecycle [7]scratch
struct Key { device: int, inode: int, path_off: int, path_len: int }   // plain ints: by value is fine
fn project_map_new(entries: OwnedBuf, state: &mut [int], capacity: int) -> OwnedBuf
fn project_map_insert(entries: OwnedBuf, state: &mut [int], key: Key, node: int) -> OwnedBuf
fn project_map_lookup(entries: OwnedBuf, state: &mut [int], key: Key) -> OwnedBuf  // node -> state[4]
fn project_map_remove_at(entries: OwnedBuf, state: &mut [int], index: int) -> OwnedBuf
fn project_map_first_overlap(entries: OwnedBuf, state: &mut [int]) -> OwnedBuf     // record index -> state[4]
fn project_map_free(entries: OwnedBuf, state: &mut [int]) -> ()
// pure observers over a re-acquired view
fn project_map_at(entries: &[int], index: int) -> int        // field read, ascending key order
fn project_map_len(state: &[int]) -> int
```

`map_lookup` **must stay before the read**, so a duplicate costs no I/O (§4.3 note 1). The 8-word
stride matches the existing `node*8` layout in the artifact, so padding the 7-field entry costs
no artifact bytes (§4.3 note 7). The sorted-array insert shift stays hand-written: A6's `arena`
offers no range-remove/free, so there is nothing to delegate it to.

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
6. **`map_at` reads fields out of a view** rather than returning an `Entry` by reference, per
   D-R2 view invalidation: there are no tuple returns (`E0009`), so a "copy of a record" is
   either a struct value (fine: `Key` is plain ints) or scalar reads through `state`. (I6)
7. **8 words/slot, deliberately.** The A6 `arena` requires `element_words` to be a positive
   power of two, so a 7-field entry pads to 8 — which happens to equal the existing `node*8`
   stride in the published artifact, so the container costs no artifact bytes (§2.3 fail-closed
   invariant, `#267` byte-identity gate).

### 4.4 Budget (cross-cutting)

**Shipped form** (`selfhost/driver/project_budget.gld`, §7 step 1). `Budget` is a 4-lane
`[int; 4]` vector — nodes, path bytes, source bytes, scratch bytes — not a struct, because
vectors are what every consumer already passes as `&[int]` and a struct would need eight more
accessors to do the same arithmetic:

```
const PROJECT_BUDGET_LEN / PROJECT_BUDGET_ERRNO_MAX                       // 4 / 4096
const PROJECT_LANE_NODES / _PATHS / _SOURCES / _SCRATCH                   // 0..3
const PROJECT_GROW_NONE / _NODES / _PATHS / _SOURCES / _SCRATCH / _BYTES  // 0,1,2,4,8,10
fn project_budget_limit(lane: int) -> int        // the ceiling set, one place
fn project_budget_initial(lane: int) -> int
fn project_budget_fill_limits(view: &mut [int]) -> int
fn project_budget_fill_initial(view: &mut [int]) -> int
fn project_budget_within_limits(limits: &[int]) -> bool
fn project_budget_policy(initial: &[int], limits: &[int]) -> bool
fn project_budget_capacity_ok(capacity: &[int]) -> bool
fn project_budget_lane_ok(lane: int, capacity: int) -> bool
fn project_budget_growth(status: int, capacity: &[int], limits: &[int]) -> int   // mask, §2.5
fn project_budget_apply(mask: int, capacity: &mut [int], limits: &[int]) -> int  // lanes moved
fn project_budget_status(code: int) -> int          // heap/publication reification
fn project_budget_negative_status(code: int) -> int // driver reification
fn project_budget_cleanup(code: int) -> int
fn project_budget_report(code: int) -> int
fn project_budget_word_lane_cost(bytes: int) -> Result[int, int]   // ×8, -75 on overflow
fn project_budget_packed_words(bytes: int) -> Result[int, int]     // ÷8, -75 on overflow
```

Growth is a **mask, not a boolean**: the four ladders needed to know *which* lanes move, and
`project_budget_apply` returns the number of lanes that actually changed, so `0` ends the retry
loop. Termination is therefore derived from the mutation instead of being a second condition
that can drift from the first.

* **One declaration** of `4096 / 1 MiB / 16 MiB / 64 KiB`, replacing seven copies (§1.2) —
  measured after step 1: one carrier file, zero inline quadruple literals (§6.4).
* **One mapping** of errno → which capacity grows, replacing four ladder copies and making the
  `-36`-overloading of §2.4 an explicit, visible compromise until per-capacity codes exist.
* Costs stated in **residents and lanes separately** (`lane_cost`), because §2.2 measured that
  the 8× is VA, not RSS — the budget must not double-count it.
* **Floor awareness**: refuse a total VA demand below the measured ~20 MiB image floor unless
  the caller opts out, and document that an over-tight budget must produce `-12`, never a
  signal (§2.2, §8.4).
* **No new errno taxonomy beyond §2.5.** `-61` and `-75` arrive with the A6 core and are
  terminal here, so no ladder, test, or artifact changes meaning: the driver refuses them rather
  than treating an unknown code as "grow and try again". (I8)
* `lane_cost` ships as two named helpers, because the ×8 is a **VA** cost of `buf_slice`
  word-per-lane allocation while the ÷8 is the packed-word cost of a bitmap — the same number
  means opposite things depending on the substrate, and one function would have invited exactly
  the double-counting §2.2 warns about.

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
| T-G2 | `n = 100 000`, random DAG, `m = 10n` | worklist peak ≤ declared bound; colour = 25 000 B as two bitmaps, 12 500 B each (vs 781 KiB word-per-node); wall within the §6.4 exit criteria |
| T-G3 | `n = 1 000 000`, paths ≈ 64 MiB, sources = 0 | the 4096 wall is gone; `path_bytes > 1 MiB` now needs an explicit raise ⇒ must diagnose `-36` naming the limit |
| T-G4 | fan-out star, `n = 100 000` | one node with 99 999 children: cursor lives in the worklist, records stay immutable (I13) |
| T-G5 | 100 000 extents, half overlapping | first-overlap answer **identical** to a reference O(n²) implementation (I9) |
| T-G6 | `n = 100 000`, dirty sets `k ∈ {1, 30, 1000, n}` | sparse-dense crossover is a win or a tie, never a regression |
| T-G7 | sources `20 MiB` (> 16 MiB cap) | diagnosed `-27`/`-12`, no partial artifact, ladder terminates |

**Measured after §7 step 3** (record size and wall time re-derived for the new representation, at the
commit that lands step 3 — criterion 1 and the record-size question, which are the two §6.4 rows step
3 can move; criteria 2/3/5 still wait for steps 4–5 raising the 4096 cap):

| quantity | step 2b | step 3 | how it was obtained |
| --- | --- | --- | --- |
| node record stride | 8 words = 64 B | **8 words = 64 B, unchanged** | `capacity = len(nodes) / 8` in `project_graph`; the stride is not narrowed until `word 7` leaves, which §7 step 3's case note puts in step 4 |
| record fields written by the traversal | 2 (cursor `word 6`, shadow `word 7`) | **1** (`word 7` only) | `grep -c 'nodes\[.* + 6\]' selfhost/driver/*.gld` → 0; sentinel test in `project_loader.gld` |
| traversal bookkeeping per node | 8 B (`stack` slot) | **16 B** (`[node, cursor]` item) | `project_worklist_words_for(capacity)` = `capacity * 2`, allocated as `node_capacity * 2` in the three heap drivers |
| peak traversal words at `n = 4096` | 4 096 | 8 192 | arithmetic on the lane size above; the chain bound is the same `n`, the item is twice as wide |
| wall `-O0` at `n = 1024` / `4095` | 25.1 / 166.5 ms | **24.3 / 166.6 ms** (0.97×, 1.00×) | median of 9 **interleaved** runs of `project_bundle_timed.gld`, both binaries built by the same compiler from the two trees, same `/tmp/fan1024` and `/tmp/fan4095`; a second round gave 1.07× / 1.01× |
| §6.4 criterion 1 (wall ≤ 1.5× at `n ≤ 4096`) | met | **met** | the row above |
| artifact byte identity | 68 609 / 274 366 B | **byte-identical** | `cmp` of both `n`, plus `sha256sum` prefixes |
| colour (step 2b, for reference) | 2 bits/node | **2 bits/node** | unchanged by step 3 |

**Machine-readable exit criteria for slice 2** (so "beyond current thresholds" is checkable):

1. For `n ≤ 4096`, driver wall time within **1.5×** of the §2.1 table at `-O0`.
2. For `n ∈ {10 000, 100 000}` the driver **completes** where today it returns `-7`.
3. Artifact preflight **sub-linear per node** at `n = 4095`: today 0.260 ms/node with 13.6×
   growth from `n = 256`; the target is **≤ 2×** growth across the same 16× span.
4. Colour memory at `n = 100 000` **≤ 26 KiB** (`ceil(n/64) × 8 B` **per bitmap × two bitmaps** =
   25 000 B, against 781 KiB word-per-node today ⇒ **32×** at every `n`). *Corrected in step 2b*: this
   read "≤ 13 KiB; 64× at every `n`", which is the size of **one** bitmap. §4.2 note 2 mandates
   three colours as two bitmaps (`gray`, `black`) and forbids 2-bit packing, so the reachable target is
   2 bits/node, not 1. The reduction is 32×, and it is arithmetic on the shipped formula
   (`selfhost/core/project_bits.gld:65`, `project_bits_words_for`), not a measured allocation — the
   4096-node cap still binds today, which is what step 5 removes. At the cap: 1024 B of colour for
   4096 nodes, against 32 768 B of record field.
5. No test may depend on `ulimit -v < 24 MiB`.
6. All four ladders reduced to one `budget_grow` call site, and the seven limit copies reduced
   to one `Budget` declaration (grep-countable).

**Measured after §7 step 1** (counts over `selfhost/driver/*.gld`, at the commit that lands
step 1; re-run these with the commands in §6.6 rather than trusting this table):

| criterion | before | after |
| --- | --- | --- |
| files carrying `1048576` or `16777216` | 4 | **1** (`project_budget.gld`) |
| files with the inline `4096, 1048576, 16777216, 65536` literal | 4 | **0** outside the owner |
| `for errno in 1..4096` reification scans | 4 sites in 3 files | **0** outside the owner |
| hand-written growth ladders (`min(x*2, limits[i])`) | 4 | **0**; 3 `project_budget_apply` call sites |
| inline ceiling comparisons (`> 4096` etc.) in consumers | 5 | **0** |
| files importing the Budget owner | 0 | **7** |
| driver runtime tests | 13 passed | **15 passed** (+R-B3, +R-B4) |
| publication / loader runtime tests | 8 / 8 passed | **8 / 8 passed**, unchanged |
| `project_binding.gld` | 6/6 at -O0, -O3 | **6/6** at -O0, -O3 |
| `project_loader.gld` | 11/11 at -O0, -O3 | **11/11** at -O0, -O3 |
| `project_heap/publication/driver_snapshot` | (not run standalone) | **28 / 30 / 37 passed** at -O0 and -O3 |

### 6.5 Rust-side acceptance

Extend `tests/project_driver_runtime_tests.rs` (13 tests at head) with at least:

* **R-B1** colour/node capacity agreement for projects of 33, 64, 65 nodes (the §0c/§1.1
  boundaries) — must be diagnosed, never corrupt. **Landed** as
  `colour_and_node_capacity_agree_at_the_record_boundaries`: 33/64/65-node projects × all eight
  artifacts, asserting bundle byte identity, one map record per node in id order, and per-node
  source integrity (31 s).
* **R-B2** the §0c chain after colour moves: a mis-painted node cannot overflow `stack`.
* **R-B3** single declaration: limits read from one place, asserted to agree across loader,
  publication, and driver paths (kills the seven copies).
* **R-B4** wait-status decode: **amended after measurement.** The intended "pure swap" — a
  bounded range test returning `code` instead of scanning `1..4096` — was implemented in step 1
  and **rejected by the verifier**, not by review: it compiles at `-O0` and fails at `-O3` with
  `E0901: resource lifetime` in `project_heap_attempt`, `project_publish_attempt`, and
  `project_driver_snapshot_io`. B0 attaches observer loans to scalar `Result` payloads, so a
  value the verifier still tracks as loan-derived cannot cross back into caller memory even
  after a range check; only a fresh constant may. The scan therefore stays, in one owner instead
  of four copies. R-B4 is satisfied in the form that is achievable here:
  `tests/project_driver_runtime_tests.rs::wait_status_decode_answers_match_the_pinned_errno_table`
  drives the single owner over 21 pinned codes × 4 reification shapes + retryability through the
  compiled binary at `-O0` and `-O3`, against a Rust oracle that restates what the four original
  inline scans produced. Deleting the scan entirely is a verifier-side change (§8.8).
* **R-B5** §2.4 source-exhaustion boundary table as executable expectations.

### 6.6 Re-measuring the step-1 counts

Everything in the table above is reproducible from the repo root; there is no hidden state.

```sh
export PATH=$HOME/.local/bin:$PATH
export RUST_MIN_STACK=16777216
export RUSTFLAGS='-C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd'
cargo build -q
# ceilings, scans, ladders
grep -rl '1048576\|16777216' selfhost/driver/*.gld
grep -rln '4096, 1048576, 16777216, 65536' selfhost/driver/*.gld | grep -v project_budget
grep -rn '1\.\.4096\|1\.\.PROJECT_BUDGET_ERRNO_MAX' selfhost/driver/*.gld | grep -vc project_budget.gld
grep -rc 'project_budget_apply' selfhost/driver/*.gld | grep -v ':0'
# behaviour
cargo test -q --test project_driver_runtime_tests --test publication_runtime_tests \
           --test project_loader_runtime_tests
for f in project_budget project_heap project_publication project_driver_snapshot \
         project_binding project_loader; do
  for t in O0 O1 O2 O3; do ./target/debug/golda test -$t selfhost/driver/$f.gld | tail -1; done
done
# the container and its suite (separate files: docs §4.2 note 10). These four runs are also
# reproduced in CI by `bits_container_suite_is_green_at_every_tier` (tests/project_loader_runtime_tests)
for t in O0 O1 O2 O3; do ./target/debug/golda test -$t selfhost/core/project_bits.gld | tail -1; done
for t in O0 O1 O2 O3; do ./target/debug/golda test -$t selfhost/core/project_bits_tests.gld | tail -1; done
# ledger: freshness is a MERGED-TREE property (§8.8 item 10) - a recorded line shifts when any
# earlier scanned file grows, including from another PR. So: merge origin/main first, regenerate both
# artifacts (never by hand), then --check on the merged tree, and only then call the step ready.
python3 selfhost/tools/r2_limits_inventory.py --write
python3 selfhost/tools/r2_limits_inventory.py --write --markdown docs/GOLDA_R2_LIMITS.md
python3 selfhost/tools/r2_limits_inventory.py --check
for f in project_driver project_bundle_new project_bundle_heap project_bundle_timed; do
  ./target/debug/golda build -O0 selfhost/driver/$f.gld -o /tmp/$f; done
```

## 7. Migration order (next slice, gated on A6)

1. **Budget + `budget_grow`** (§4.4) — no behaviour change; kills 7 limit copies + 4 ladders
   first so every later step measures against one number. Tests R-B3, R-B4.
   **Done** — `selfhost/driver/project_budget.gld` (8 tests green at -O0…-O3) wired into all
   seven owners; behavior-preserving per §6.4; R-B3/R-B4 landed in
   `tests/project_driver_runtime_tests.rs`. Two findings came out of doing it, both recorded in
   the file that owns them: R-B4's scan-free decode is verifier-blocked (§5), and a loop whose
   body makes two calls into functions containing the two-sided errno scan fails codegen at
   `-O3` with `E0901: invalid SIR … scalar ABI class mismatch: Int vs Bool` — the tests are
   written one call per iteration to dodge it, which is a compiler defect to file against B0,
   not a driver constraint to keep forever.
2. **Bits** (§4.2) in `project_loader.gld` / `project_bundle*.gld`; colour leaves `word 7`.
   Fixes §0c/§1.1. T-B1…T-B6, T-B3 equivalence, R-B1.
   *Container landed, migration did not.* `selfhost/core/project_bits.gld` — dense form, both
   caller shapes of §4.2 note 9, T-B1…T-B10 (incl. the representation half of T-B3 and the sign-bit
   word): **10/10 green at -O0, -O1, -O2, -O3**. R-B1 landed above (31 s, all eight artifacts).
   The loader patch was written — all four colour sites at
   `project_loader.gld:100,112,131,132` moved to Bits, word 7 kept as a shadow because
   `project_source_map.gld:51` still reads it — and it reached 28 passed at -O0 and -O1, but
   `E0901: borrow solver work limit` at -O2 and -O3 in `project_graph`, and every alternative
   receiver shape measured in §4.0's last four rows. It was **reverted** rather than ship a loader
   that is green on two tiers instead of four; `project_loader.gld` is byte-identical to main again.
   *Migration landed as step 2b.* `project_graph` now takes `grey` and `black` word lanes beside
   `stack` and `order`, bound by `project_bits_attach`, and all four colour sites
   (`project_loader.gld:100,112,131,132`) go through `project_graph_paint` /
   `project_graph_is_white` instead of the record field. Word 7 stays as a **synced shadow** written
   from the derived colour, because `project_source_map.gld:51` reads it off an artifact-loaded table
   where no traversal ran; step 3 deletes the field. Ten call sites were threaded:
   `project_bundle`, `project_bundle_diagnostic` (wrapper + `main`), `project_heap`,
   `project_publication`, `project_driver_snapshot` (`_io` signature + `_attempt` owners) and the
   three inline programs in `tests/project_loader_runtime_tests.rs`,
   `tests/project_diagnostic_runtime_tests.rs`, `tests/project_source_map_tests.rs`. The graph also
   gained the O(1) pre-return check note 6 promised — `count(gray) == 0`, `count(black) == order
   length` — and a lane that cannot cover `len(nodes)/8` nodes answers `-22` before any file opens.
   The graph-level half of T-B3 landed as an in-file walk test (grey descent, black finish, diamond,
   self-cycle, out-of-domain refusal), the `#267` byte-identity gate was re-run after all of it, and
   the container suite is now gated in CI itself (`bits_container_suite_is_green_at_every_tier`,
   `tests/project_loader_runtime_tests.rs`) — before it, nothing in CI compiled `project_bits.gld`
   at all, so the four-tier claim rested on hand-run §6.6 commands.
   `selfhost/r1/windows/` is untouched: it is the frozen R1 mirror and keeps its own word-7 copy.

   Measured at the commit that lands step 2b (re-run with §6.6 plus the timing recipe below; do not
   trust this table, trust the commands):

   | measurement | before (`76339e3`) | after step 2b |
   | --- | --- | --- |
   | colour storage per node | 8 B (record word 7) | 2 bits (two dense bitmaps), word 7 kept as a shadow |
   | colour at `n = 1024` / `4096` / `100\,000` | 8 192 / 32 768 / 800 000 B | 256 / 1 024 / 25 000 B — **32× at every n** |
   | colour sites in `project_graph` | 5 direct `nodes[… + 7]` reads/writes | 0 direct sites; every read/write goes through `project_graph_paint` / `project_graph_is_white` |
   | wall `-O0`, fan-out tree, median of 7 | 19.4 ms (n=1024), 145.2 ms (n=4095) | 21.7 ms (**1.12×**), 150.1 ms (**1.03×**) — inside §6.4 criterion 1 |
   | bundle artifact bytes | 68 609 / 274 366 | identical (`cmp`, plus sha256 prefix) at both n |
   | `project_bundle.gld` at -O0 | 29 522 B | 50 090 B (88 522 B if the container's `test` blocks stay in the API file) |
   | `.gld` suites, all four tiers | — | 9 files green at -O0/-O1/-O2/-O3: bits 12, loader 12, bundle 12, diagnostic 16, heap 29, publication 31, snapshot 38, driver 41, budget 8, binding 6 |
   | Rust suites | driver 16, pub 8, loader 8, p8 5, scale **5 pass / 1 FAIL** | driver **16**, publication **8**, loader **8**, p8 **5**, scale **6**, diagnostic **3**, source map **5** — 51 tests, 0 failures |

   Timing recipe (the same trees for both binaries, so only the representation differs):

   ```sh
   ./target/debug/golda build -O0 selfhost/driver/project_bundle_timed.gld -o /tmp/timed_after
   git worktree add --detach /tmp/before2b 76339e3
   ./target/debug/golda build -O0 /tmp/before2b/selfhost/driver/project_bundle_timed.gld -o /tmp/timed_before
   # entry.gld imports N stub modules; "project elapsed ns" is on stderr
   for i in 1 2 3 4 5 6 7; do (cd /tmp/fan4095 && /tmp/timed_before entry.gld >/dev/null); done
   ```

   Still open after 2b: `project_source_map.gld:51` still reads the shadow rather than `bits_is_black`
   (it validates artifact-loaded tables, which have no traversal — step 4 owns that), and the record
   field itself is only removed in step 3.
3. **Worklist** (§4.1) — *landed*. The cursor left `word 6` and the record table is immutable after
   publish **except colour**, which is the promise §4.1 property 2 actually makes; `word 7` itself is
   **not** removed, and that is a case, not an omission (see the last paragraph). Fixes §0d.
   T-W1…T-W7, T-R1, R-B2.

   `selfhost/core/project_worklist.gld` is the container: two words per item, capacity fixed at
   `project_worklist_new`, `push` at capacity answering `-12` with `len` and `revision` unmoved and no
   word written past the bound, LIFO/FIFO chosen once at construction, `stopped_at`/`stop_errno` part
   of the value, all arithmetic through the checked A2 helpers (`r2_checked_mul` on `capacity * 2`, so
   `2^62` slots answer `-75` before any allocation), and no node-count constant in the file. Its suite
   is the separate `project_worklist_tests.gld` (§4.2 note 10), gated in CI at all four tiers.
   §4.1's three contradictions with §4.0's normative form — `state[7]` as both `order` and the popped
   cursor, the 8-word state versus `stopped_at`, and `OwnedBuf` items — are resolved in the amendment
   written into §4.1, not silently in code.

   `project_graph`'s `stack` parameter became worklist storage with the **same arity**: the item array
   is caller-owned like `order` and the two colour lanes, and the state vector is a local, so no
   signature in the tree grew again. Ten call sites changed size instead of shape — `project_bundle`,
   `project_bundle_diagnostic`, `project_heap`, `project_publication`, `project_driver_snapshot`
   (the lane is now `2 * node_capacity`, allocated by the same budget owner, so growth stays a §4.4
   decision and not a container side effect) and the three inline programs in
   `tests/project_loader_runtime_tests.rs`, `tests/project_diagnostic_runtime_tests.rs`,
   `tests/project_source_map_tests.rs`. Inside the graph, `let mut depth = 1` is gone: the loop is
   `while not project_worklist_is_empty(&wstate)`, the continuation is re-pushed with `edge.next`
   before the child is opened, and the child lands on top of it — the identical stack shape
   `stack[depth] = child` produced, which is *why* the artifact bytes do not move. Three sites
   deleted: `nodes[at + 6] = 0` at publish, `nodes[node * 8 + 6] = edge.next` in the walk, and
   `nodes[slot + 6] = 0` in the artifact decoder. One read moved to an argument:
   `project_scan_node(..., cursor)`. `selfhost/r1/windows/` is untouched, as in 2b.

   Measured at the commit that lands step 3 (re-run with §6.6 plus §7 step 2b's timing recipe; trust
   the commands, not this table). Before = `b7da90b` (step 2b), same compiler, same trees:

   | measurement | before (step 2b) | after step 3 |
   | --- | --- | --- |
   | resume cursor | record word 6, written 2×/node during the walk | worklist item word 2; **0** record reads/writes of word 6 |
   | node fields a traversal writes | 2 (words 6 and 7) | 1 (word 7, the colour shadow) — stride still 8 words |
   | worklist storage per node | 8 B (one `int` slot in `stack`) | 16 B (two words: node + cursor), allocated by the Budget owner |
   | wall `-O0`, fan-out tree, median of 9 interleaved | 25.1 ms (n=1024), 166.5 ms (n=4095) | 24.3 ms (**0.97×**), 166.6 ms (**1.00×**) — §6.4 criterion 1 holds. Two interleaved rounds were run against the shipped binary; the ratios were 0.97× and 1.07× at n=1024, 1.00× and 1.01× at n=4095, i.e. the movement is inside the spread of the recipe, not a trend |
   | bundle artifact bytes | 68 609 / 274 366 | **identical** (`cmp` clean, `sha256` prefixes `7ccef2bb1091b24f` / `914406f2f0ece4a9`) at both n |
   | `project_bundle.gld` at -O0 | 50 090 B | 60 802 B (**+21.4 %**); 67 858 B if the suite stays in the API file |
   | `project_bundle_timed.gld` at -O0 | 73 373 B | 84 117 B (+14.6 %) |
   | `.gld` suites, all four tiers | 9 files | **15 files** green at -O0/-O1/-O2/-O3: worklist API 0 tests, worklist suite **10**, bits 12, loader **13**, bundle 13, diagnostic 17, heap 30, publication 32, snapshot 39, map artifact 20, source map 16, budget 8, binding 6, driver 42 |
   | Rust suites | driver 16, loader 9, source map 3, diagnostic 5, heap 6, scale gates 6 | driver **16**, loader **10** (9 plus `worklist_container_suite_is_green_at_every_tier`), source map **3**, diagnostic **5**, heap **6**, scale gates **6** — 0 failures, `identity_gate_reforges_stale_records_without_leaving_descriptors` and `r2_limits_inventory_matches_sources` included |
   | limits ledger | fingerprint `b5a9112775ef7662`, 510 rows | `dbeea261ede38515`, **528** rows (`table 358 → 376`: +12 from the suite's fixed arrays, +5 from the loader's step-3 test, +1 from a resized inline program) |

   The **+10 712 B** on the bundler is the container compiled into every driver tool — including the
   API surface no driver calls yet (`peek`, `stop`, `free`, the observers), because Golda emits every
   function of an imported module. It is otherwise the whole cost of the step: the traversal is the
   same number of operations, and the wall time moved 1.07× at `n = 1024` and 1.01× at `n = 4095`,
   which is inside run-to-run spread for this recipe. Keeping the suite inside the API file would have
   added a further **7 056 B** on top of that (60 802 → 67 858), which is why §4.2 note 10 is a rule and not a preference.

   **The `word 7` case, recorded rather than worked around.** Deleting the colour shadow is not a
   two-line change: `project_source_map.gld:51` answers "is this record finished?" by reading
   `nodes[at + 7] != 2` off an **artifact-loaded** table — a table that never ran a traversal and so
   has no `Bits` lanes bound over it. `project_map_validate` takes only `paths, sources, nodes, order`,
   so converting that read to `project_bits_is_black` means threading two lanes plus their state into
   `project_map_validate`, `project_map_artifact_emit/publish/check`, `project_driver_snapshot.gld:47`
   and the decode path that fills `nodes[slot + 7] = 2` in the first place. That is §4.2/§7 step 4's
   scope, and a publish-boundary conversion cannot be done byte-neutrally today because the artifact
   decoder *is* the thing that writes the field the validator reads. So step 3 leaves word 7 written
   and read, leaves the eight-word stride alone (shrinking it to six is a separate representation
   change and §6.4 records the size honestly), and step 4 owns the deletion. The in-file proof that
   the split is clean is the step-3 loader test: it fills word 6 of every record with a sentinel, runs
   a real two-file traversal, and asserts the sentinel survives while word 7 is still written.
4. **Map** (§4.3) inside `project_source_map.gld` / `project_map_artifact.gld`; kills the
   three O(n²) scans and the O(n) dedupe. T-M1…T-M6, T-G5.
5. **Scale gates** T-G1…T-G7 + receipt: `file:line` before/after, §2.1 re-measured, exact
   head, checks named individually.

Steps 2 and 3 each land alone so a reviewer sees one representation change at a time, and so
the `#267` byte-identity gate keeps its authority at every step.

### 8.8 Step-2 follow-ups for B0 (measured, not stylistic)

1. **`borrow solver work limit` is reachable from ordinary driver code.** A single function with two
   linear owners and nine owner round-trips compiles at -O0/-O1 and fails at -O2/-O3. Every §4
   container will hit this in a traversal, so either the limit rises or the containers must ship the
   view forms as primary — which in turn needs (2).
2. **Loan provenance is inconsistent.** A `buf_slice` view of an owner produced by `r2_alloc_words`
   can be passed to a function; the same view of an owner produced by `project_bits_init` (which
   calls `r2_init_storage`, which calls the same allocator) cannot. That makes "the owner came from a
   container" a semantic difference in the verifier, which no amount of driver-side restructuring
   should have to respect.
3. **Match arms merge linear state.** Consuming an owner in one arm and rebinding it in the sibling
   arm is sound control flow (the arms are exclusive and both diverge or continue), yet it reports
   `E0201`. This is what forced the single-exit rewrite and is the reason `defer` cannot retire
   container owners.

9. **Four verifier/codegen items from step 2b**, all hit while migrating the loader, none of them
   driver design:
   * *A `while` induction variable is not proven non-negative.*
     `let mut at = 0` → `while at < 4 { … table[at] … }` fails `E0102` with the note "index has proven
     range [−9223372036854775808..3]" — and putting `assert(at >= 0)` in the body immediately before
     the index **did not refine it either** (measured, `project_bits.gld` T-B11 draft). The tests use
     constant indices instead, which is fine for four words but not a pattern that scales; either the
     loop entry range should survive the back edge or `assert` should refine.
   * *`&mut` of a `&mut [int]` parameter is rejected with a misleading message.* Taking `&mut param`
     inside a function whose parameter is already `&mut [int]` answers
     `E0109: cannot take &mut slice of immutable array … array is not declared mut`, naming a
     parameter the caller did declare mutable. The fix is to pass the parameter onward; the diagnostic
     sent me looking for a `mut` keyword on the wrong declaration.
   * *No forward references.* A helper defined below its caller is `E0012: unknown function`, so the
     colour helpers had to be hoisted above `project_graph`. Worth a real message ("defined later in
     this file") instead of "unknown".
   * *`test` blocks are linked into `golda build` output for importers.* A module's test suite and its
     helpers are emitted into every program that imports it (measured through §4.2 note 10: 88 522 vs
     50 090 bytes), so a container that is tested in place makes every driver tool carry its tests.
     Either exclude `test` blocks from `build`, or every core container needs the file split we just did.
11. **Three worklist handoffs from §7 step 3**, all of them deliberate and none of them silent.
    *`stopped_at` has no driver caller yet*: `project_worklist_stop` is a container property (T-W5) while
    the loader's failure attribution still runs through `project_graph_context`'s four state words; the
    step that unifies them is the diagnostic record, not this one. *`state[2]` is a tag, not an owner*:
    §4.1's sketch assumed an `OwnedBuf`, so `-61` today means "released binding" and the `(owner,
    revision)` handle A6 predicts is still unconstructed by any caller — `revision` does advance on
    every structural change (pinned by `project_worklist_revision(&state) == 18` after a nine-push,
    nine-pop walk), so a later handle has something correct to bind to. *The item lane is 2× the old
    stack*: allocated by the same Budget owner in all three heap drivers, which makes the worklist the
    first traversal structure whose growth is a §4.4 decision rather than a `stack[depth] = child`
    assumption.
12. **B0's `1u128 << …` edge-index sets have a home now.** §4.2 said the colour sets can move to
    `Bits`; §4.1's container is the analogous destination for the resume-index sets, since an item is
    already `(node, cursor)`. Not attempted in step 3: no B0-side caller exists in this tree.

10. **Ledger freshness is a property of the merged tree, not of a pull request.** The gate exists and
    it does fire. `r2_limits_inventory_matches_sources` (`tests/r2_scale_gates_tests.rs:71`) is
    registered in chunk `full-c2-rest-a` (`.github/cargo-test-partition.json:101`, since `#282`), and
    the same check runs as its own step in the `r2-scale-static-gates` job
    (`.github/workflows/r2-scale-gates.yml`, "Limits inventory matches the sources"). Post-merge
    `cargo-tests` on main is red at `76339e3` and `922f038` (run 53291664692, failing job
    `full-full-c2-rest-a`); re-measured in a worktree at `76339e3`, the failure is
    `LIMITS_LEDGER_STALE rows_committed=4604 rows_regenerated=4640`. So the lesson is **not** "the
    ledger rots silently for lack of a gate" — it is that two PRs, each green against its own base,
    combine into a stale ledger: a recorded `line` moves whenever any *earlier* scanned file grows,
    including from a PR that adds no array at all. The rule for every remaining §7 step, now written
    into §6.6 and followed in this slice (`b669189`): merge `origin/main` into the branch first,
    regenerate with `--write` and `--write --markdown docs/GOLDA_R2_LIMITS.md`, re-run `--check` on the
    merged tree, and only then call the step ready to merge. Main at `059ff63` answers `--check`
    exit 0; `docs/GOLDA_R2_LIMITS.md` and `selfhost/r2/limits-inventory.json` are generator output and
    must be resolved by regeneration, never by hand.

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
8. **Two verifier/codegen items found by §7 step 1**, both blocked upstream rather than in the
   driver, so they are handed to B0 instead of being designed around permanently:
   * *Scan-free errno decode is rejected.* Replacing `for errno in 1..4096` with a bounded range
     test that returns the value fails `-O3` verification with `E0901: resource lifetime`
     (`project_heap_attempt`, `project_publish_attempt`, `project_driver_snapshot_io`). The
     scalar-observer-loan rule means the four reification scans survive in one owner. If B0 can
     prove a range check reifies as well as a scan, §5 R-B4 upgrades to its original form and the
     scans delete in one place.
   * *`-O3` codegen defect.* A loop whose body makes two calls into functions that each contain a
     two-sided errno scan aborts with `E0901: invalid SIR … scalar ABI class mismatch: Int vs
     Bool`. Same shape in a `test` block or with a single call per iteration compiles. The
     differential tests in `project_budget.gld` are written around it (one call per iteration,
     comparison hoisted into an `*_agrees` helper), which is a workaround, not a fix.
