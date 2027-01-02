# R2 interner `Id` ABA — design/probe report (slice 5)

## Status and scope

This is a **design/probe report only**. No interner implementation, public
README contract, or test pin is landed by this slice. The active branch is
`arena/cfe3839c-golda67`; the probed baseline is actual `origin/main` at
`76339e35e5f3687a00fb9452a638002d0b4290df` (confirmed again with
`git ls-remote`). Disposable probe copies are under `/tmp/id-aba-probes`; the
repository source tree used for the report was not modified by the probes.

The measurements below are compile/native probes, not a formal proof and not a
claim of maps/sets convergence, asymptotic maps behavior, or full R2/compiler
migration.

## Baseline and current ABA

The live `Id` is currently:

```golda
struct Id {
    owner_id: int,
    index: int,
}
```

`handle_for_id` mints a `StringHandle` using the *current* `state[1]` revision.
A new insertion advances `state[1]`; `free_interner` retires the lifecycle but
does not advance that revision, and reinitialization advances it. Consequently
an old `Id` is re-minted with the new lifetime's revision and index.

Fresh baseline results on `76339e35`:

| Check | Result |
| --- | --- |
| `golda test -O0/-O1/-O2/-O3 selfhost/core/interner.gld` | **10 passed; 0 failed at each tier** |
| `golda check -O0/-O1/-O2/-O3 selfhost/core/interner.gld` | **OK at each tier** |
| `cargo test --test interner_core_tests` | **3 passed; 0 failed** |
| `cargo test --test r2_p8_real_driver_tests` | **5 passed; 0 failed** |

The extracted current-behavior drivers give:

| Driver | Tiers | Measured result |
| --- | --- | --- |
| `INTERNER_MAIN_B1` (free/reinit, old Id before a new entry) | O0, O1, O2, O3 | init/free/reinit `0`; revision `2`; old root `-116`; old Id `-22`; free `0` |
| `INTERNER_MAIN_B2A` (free/reinit, fresh index-0 entry, old Id) | O0, O1 | old Id resolve `0`, returned view length `3` — the new record, so ABA remains |
| `INTERNER_MAIN_B2A` | O2, O3 | driver compile fails with **`E0901`** (borrow-solver work limit), the existing driver limitation |
| `INTERNER_MAIN_B2B` (old StringHandle) | O0–O3 in extracted driver probes (the Rust harness loops O0/O2) | old handle `-116` |

The B2A output at O0/O1 is `0, 0, 0, 0, 0, 0, 3, 0` in source print order;
the sixth zero is the erroneous old-Id resolution and `3` is the new record's
length. The existing Rust harness pins this behavior and passes.

## Option (a): epoch/revision field in `Id`

### Shape and compiler diagnostics

A probe adding `epoch` to `Id` gives the following results at **all four tiers**:

| Probe | Result |
| --- | --- |
| Old two-field `Id::{owner_id, index}` literal after adding `epoch` | **`E0112`**: missing field `epoch` |
| Three-field nominal `Id` versus three-field nominal `OtherId` passed to an `Id` parameter | **`E0100`**: expected `Id`, found `OtherId` |
| Shape-only probe (field and constructors added, but no epoch validation) | Builds and the existing interner suite passes **10/10 at O0–O3**, but the ABA driver still returns old-Id resolve `0` and view length `3` at O0/O1; it is **not a fix** |

Thus the nominal `E0100` pin itself is not invalidated. However,
`tests/interner_core_tests.rs` currently defines its own two-field `Id` and
`OtherId`; if that pin is intended to mirror the public shape, both local
structs and the `OtherId` initializer must gain the new field. Leaving the pin
unchanged would still test nominal mismatch, but would no longer exercise the
public three-field shape.

### The revision choice matters

A naïve probe using `Id.revision == state[1]` builds at O0–O3, but is behaviorally
wrong for the existing API: after a second insertion, the old Id returns
`-116`. The growth probe prints `0, -116, 0` (first resolve, resolve after the
next insertion, free), violating the existing “IDs remain stable when the
foundation grows” contract. The current `state[1]` is an **insertion/handle
revision**, not an owner-lifetime epoch.

A separate-lifetime-epoch probe was therefore made with:

- `Id { owner_id, epoch, index }`;
- a persistent epoch in metadata word 16, while word 1 remains the insertion
  revision;
- `INTERN_STATE_WORDS = 17`, with the builder slice still ending at word 16
  (the builder itself remains eight words);
- epoch included in both Id constructors and `id_eq`;
- epoch validation in `handle_for_id`, so `resolve_id` inherits the check.

The 16 existing metadata words are all accounted for: eight interner words
(owner, revision, used, count, last offset/length/error/lifecycle) and eight
builder words (length, capacity, owner, revision, result, error, lifecycle,
auxiliary). There is no spare word in the current layout.

For the separate-epoch form:

| Check | Result |
| --- | --- |
| Library with `main` | **Build and `golda check` succeed at O0, O1, O2, O3** |
| Full built-in interner suite | **10/10 at O0 and O1** |
| Full built-in interner suite at O2/O3 | **`E0901`** while compiling the modified test suite (borrow edge/work limits) |
| Individual O2 test filters | 8/10 pass; “multi-byte lengths and packed boundaries” and “resolved views read binary bytes” each fail with `E0901` |
| ABA driver at O0/O1 | old Id resolve **`-116`**, fallback view length **`-1`**, free `0` |
| Growth driver at O0/O1 | first resolve `0`, resolve after another insertion `0`, free `0` |

Checking epoch before bounds makes a stale Id report `-116`; checking owner,
then bounds, then epoch preserves B1's existing `-22` when the new lifetime has
not yet inserted an entry. The latter order was also probed: B1 retains
`-22`, while B2A after a fresh index-0 entry returns `-116` and view length
`-1`. The coordinator should choose and pin this error-precedence rule.

The epoch probe addresses stale IDs minted by the API; it does not make public
struct fields unforgeable. A caller can forge an Id with the current owner,
epoch, and index, just as #290 pins forged correct-revision `StringHandle`
acceptance. No adversarial capability or formal-proof claim is made.

### Migration cost if implemented later

- `selfhost/core/interner.gld`: public `Id`, fallback and two Id construction
  sites, `handle_for_id`/`resolve_id`, `id_eq`, metadata constant/layout,
  initialization and validation.
- `tests/r2_p8_real_driver_tests.rs`: **14** hard-coded `[int; 16]` interner
  state declarations (lines 347, 382, 404, 427, 447, 468, 492, 516, 549, 576,
  603, 631, 658, 1192 in the baseline), two explicit `Id` literals (foreign and
  out-of-bounds), and the B1/B2A/B2B expectations/comments. The B2A expectation
  must change from old-Id success/length `3` to the selected stale result.
- `tests/interner_core_tests.rs`: update the local nominal structs if the pin
  is to track the public shape; retain the `E0100` assertion and add a stale-
  epoch pin if desired.
- `selfhost/core/README.md`: Id shape, 16-word metadata statement, lifetime
  epoch semantics, and error precedence.
- The builder slice endpoint must not accidentally become a nine-word slice
  when the outer state grows to 17 words.
- The O2/O3 test-budget failures are a real follow-up work item, not something
  to hide by claiming all-tier success.

## Option (b): tombstone epoch only in metadata, unchanged `Id`

This form is **not feasible as specified**.

A disposable probe added a persistent metadata epoch (17-word state) and a
`resolve_id` guard that rejects a nonzero tombstone epoch, without changing
`Id`. At O0/O1 the old and fresh IDs after same-owner reinit compare equal
(`id_eq` prints `true`), and both old-Id and fresh-Id resolution return `-116`.
The probe therefore rejects the whole new generation rather than accepting only
the fresh ID. O2/O3 of that large driver hit the known `E0901` limit.

The reason is structural, not just a missing check: after free/reinit with the
same owner and a fresh index-0 entry, the old and fresh `Id` values have the
same `(owner_id, index)` inputs. A metadata-only epoch cannot tell which
lifetime an `Id` came from. Rejecting all IDs in the new epoch is fail-closed
but unusable; accepting the current epoch accepts the old ID too. A real fix
needs generation information in `Id`, per-entry generation metadata/records,
or a changed index/lifetime encoding (which is a different design and would
break the current index contract).

## Option (c): contractual owner-lifetime/non-reuse

The proposed contract is:

> An `Id` is valid only during the lifetime of the interner owner that minted
> it. After `free_interner`, the caller must not reuse that `owner_id` for a
> new `init`/`init_with_capacity` owner; a fresh owner id is required.

This has no `Id` shape or metadata compile cost, but it is a **precondition,
not runtime enforcement**. The current implementation still accepts
same-owner reinit and the current B2A pin still demonstrates ABA. A probe using
a fresh owner id after free makes the old Id fail as foreign (`-18`) at O0/O1;
the explicit foreign-owner probe returns `-18` at all four tiers. The large
fresh-owner driver has the same O2/O3 `E0901` limitation as B2A.

Migration consequences:

- Existing B1/B2A/B2B drivers deliberately reuse owner `7` after free. They
  must either be migrated to fresh owner ids or retained/documented as
  current-behavior pins for callers violating the new contract.
- A README-only change does not make those programs invalid to the compiler or
  change their runtime result; there is no new error code for a contract
  violation unless a separate runtime check is designed.
- The foundation already documents and tests same-owner reinitialization after
  free (`selfhost/core/native_tests.gld`: Vec, builder, and arena reuse), with
  revision advancement. A global non-reuse rule would require a coordinated
  foundation contract/test migration, not just an interner README edit.
- A3's open maps/sets implementation also has caller-owned reinitialization
  with revision advancement. A global rule would require an A3 decision too.

## A3 convergence impact

The live `main` does not contain `maps_sets.gld`; the relevant A3 code is the
open PR #284 branch (read-only head `82bbcd1c51dc04e48409e8995c7a0d347ff34ee6`
at inspection). Its body explicitly leaves foundation convergence for a later
slice. Its `ContainerHandle`/`MapHandle`/`SetHandle` already carry
`owner_id`, `revision`, and `index`, and its `container_init` advances revision
on reinitialization.

Accordingly:

- There is no direct source dependency from the interner to A3 maps/sets on
  live `main`; no A3 file was changed here.
- For option (a), A3 must not confuse the proposed **lifetime epoch** with its
  public container revision or with internal foundation revisions. If A3 later
  exposes stable entry IDs, it needs an explicit generation design as well.
- Option (b) provides no A3 convergence path because the unchanged-`Id` form
  cannot distinguish the lifetimes.
- Option (c), if made global, is a cross-container contract decision involving
  A3 reinitialization and the foundation's existing same-owner reuse tests.

## Recommendation / coordinator decision requested

1. **Reject option (b) as specified**: metadata alone cannot validate an
   unchanged `Id` across same-owner lifetime reuse.
2. **Prefer option (a) with a distinct lifetime `epoch`**, not the existing
   insertion `revision`. Use a separate persistent lifetime-epoch metadata
   layout (the 17-word probe is one feasibility witness) or an equivalent
   per-entry generation design. Validate in `handle_for_id` so both direct
   handle minting and `resolve_id` fail closed, and include the epoch in
   `id_eq`. Preserve growth-stable IDs and same-owner reinitialization.
3. Before any implementation, resolve the O2/O3 built-in-test `E0901`
   migration and choose/pin the owner/bounds/epoch error precedence. The
   library form itself compiled at all tiers in the probe; the test harness is
   the remaining blocker.
4. Keep option (c) only as a fallback if the coordinator intentionally wants a
   broader owner-non-reuse contract and accepts the foundation/A3 migration.
   It is not a runtime closure of the currently measured ABA.

**No implementation is authorized or included in this report.** The requested
coordinator decision is between the separate-epoch design (recommended,
conditional on the all-tier test migration) and an explicit cross-container
contract change.

## Probe locations and validation caveat

Disposable sources and captured outputs are under:

- `/tmp/id-aba-probes/base` — baseline/current-behavior drivers;
- `/tmp/id-aba-probes/epoch_shape` — shape-only control;
- `/tmp/id-aba-probes/epoch_revision` — naïve current-revision control;
- `/tmp/id-aba-probes/epoch_lifetime` and `epoch_lifetime_order` — separate
  lifetime-epoch probes and error-order variants;
- `/tmp/id-aba-probes/tombstone_only` — metadata-only negative probe;
- `/tmp/id-aba-probes/current_pins` — extracted B1/B2A/B2B and fresh-owner
  contract probes.

The local Rust 1.88.0 toolchain used for the native harnesses was assembled
from npm-distributed rustc/cargo/std packages. It smoke-tested and built the
baseline successfully, but it is not an official or checksum-verified Rust
distribution; no provenance claim is made. The Golda compiler binary itself
was built from the probed baseline.
