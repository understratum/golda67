# R2 interner `Id` ABA — lifetime epoch implementation

## Coordinator directive / slice-6 addendum

The branch-bound coordinator directive recorded in `ac7c602` and `fe6347c`
cancels the earlier do-not-touch-#295 instruction for this slice and authorizes
the slice-6 implementation in the **same PR #295** on
`arena/cfe3839c-golda67`. Its conditions are a merge-only sync with actual main
(`922f038` or newer), this addendum, and a PR title/body containing both report
and implementation sections. PR #295 must only be merged after main is green
again following the A7 #296 inventory fix; this slice does not self-merge.

Slice 6 implements the coordinator-selected **distinct lifetime epoch** design.
This document supersedes the slice-5 design/probe-only report: the
implementation, public contract, and native pins are now part of this branch.
The earlier ABA measurements below are historical evidence, not descriptions of
the current implementation.

## Status

The implementation is present on the current branch. The local merge-only sync
with actual `origin/main` is recorded in the verification section below.

## Delivered contract

- `Id` is `Id { owner_id, epoch, index }`; `id_eq` compares owner, epoch, and
  index. Fallback IDs use `epoch = -1`.
- The caller-owned metadata state has **17 words**. Words 0–7 are interner
  metadata, words 8–15 are the existing eight-word builder state, and word 16
  is the persistent lifetime epoch. Builder operations still receive exactly
  the slice `[8, 16)`; they never receive the epoch word.
- A fresh initialization starts at epoch 1. Free/reinitialization advances the
  persistent epoch once with checked arithmetic. `state[1]` remains the
  insertion/handle revision and is not changed by foundation growth.
- `handle_for_id` validates in exact **owner → bounds → epoch** order. A foreign
  owner returns `-18`; an invalid index returns `-22`; a stale epoch returns
  `-116`. `resolve_id` inherits this validation through the minted handle.
  Consequently B1 returns `-22` before a fresh entry exists, while B2A after a
  fresh index-0 entry returns `-116` with fallback view length `-1`.
- Checked epoch overflow returns `-75` before metadata writes, leaving live
  metadata and its owner intact. The Golda built-in overflow test and the
  Rust-driven native `interner_main_epoch_overflow` trace cover this
  transaction at O0/O1/O2/O3.
- Epoch does not make public struct fields unforgeable. A caller can forge an
  `Id` containing the current owner, epoch, and index; the C5 forgeability
  limitation remains. This is not an adversarial capability boundary.

## Why a distinct epoch was needed (slice-5 historical measurements)

The pre-slice-6 `Id` contained only `owner_id` and `index`. After same-owner
free/reinitialization and a fresh index-0 insertion, an old ID could therefore
resolve the new string: the baseline B2A probe returned success and view length
`3` at O0/O1. That was the measured ABA. O2/O3 versions of the large original
driver hit the compiler's `E0901` memory-place budget; this was a compiler
budget failure, not a reason to remove the test.

The probe results that motivated the design were:

- Adding only an `epoch` field/constructors without validation left the ABA
  unchanged, so shape alone was not a fix.
- Reusing the insertion/handle `state[1]` revision as the ID epoch broke
  growth-stable IDs: a second insertion invalidated an old ID.
- A metadata-only tombstone epoch could not distinguish old and fresh IDs with
  the same `(owner_id, index)`; it rejected fresh IDs too.
- Contractual owner non-reuse was only a precondition, did not enforce the old
  ID at runtime, and conflicted with existing same-owner foundation/A3
  reinitialization conventions.

The separate epoch in `Id` and persistent metadata word 16 addresses those
cases while preserving growth-stable IDs and same-owner reinitialization.

## Migration completed in slice 6

- `selfhost/core/interner.gld`: added the epoch field/layout, checked epoch
  initialization, epoch validation, epoch-aware `id_eq`, and bounded builder
  slices. The built-in suite now has 11 tests, including stale-epoch and
  revision/epoch overflow coverage.
- `tests/interner_core_tests.rs`: updated the nominal-ID compile-failure probe
  to the three-field shape and expects 11/11 at O0/O1/O2/O3.
- `tests/r2_p8_real_driver_tests.rs`: migrated interner state arrays to 17
  words, updated explicit ID literals and B1/B2A/B2B expectations, and run all
  native traces at O0/O1/O2/O3. B2A now pins stale-epoch rejection rather than
  ABA revival.
- Over-budget built-in/driver bodies were divided into smaller native
  function/program units, with setup replayed where needed. This follows the
  #290 memory-place-budget approach; no tests or assertions were removed.
- `selfhost/core/README.md` and `selfhost/core/receipt.json`: updated the
  17-word layout, epoch semantics, error precedence, coverage, and evidence.

## Verification on the merged slice-6 tree

The branch was locally merged with actual `origin/main`
`988c69b711f1db2748adaa2aae7f8813f25ebbfb` (PR #296) at local merge commit
`21c898b3c30355aa5ff85b567ad07736d21a914e`. The following checks were run
after that merge:

| Check | Result |
| --- | --- |
| `golda test -O0/-O1/-O2/-O3 --no-color selfhost/core/interner.gld` | **11 passed; 0 failed at every tier** |
| `golda check -O0/-O1/-O2/-O3 --no-color selfhost/core/interner.gld` | **OK at every tier** |
| `cargo test --offline --test interner_core_tests` | **3 passed; 0 failed**, including nominal `E0100` and the 11-test all-tier suite |
| `cargo test --offline --test r2_p8_real_driver_tests` | **5 passed; 0 failed**; native traces run at O0, O1, O2, and O3 |
| `cargo test --offline --test input_budget_tests` | **7 passed; 0 failed** |
| `cargo build --offline --bin golda` | **passed** (two warnings) |

The native interner traces include B1 old ID `-22`, B2A old ID `-116` with
fallback view length `-1`, and B2B old handle `-116`. The Rust-driven native
epoch-overflow pin passes at O0/O1/O2/O3 with trace
`0, 0, -75, 1, 1, 9223372036854775807, 9223372036854775807, 9, 1, 0`:
the refused reinitialization returns `-75`, both lifecycles and the epoch,
revision, used-byte count, and entry count remain unchanged, and the original
owner remains freeable. Exact command logs are under
`/tmp/golda-slice6-verify/`; the receipt records the commands and paths.

No A3 files or `limits-inventory` files were changed by slice 6, and no
self-merge of PR #295 was performed.

## Scope and validation caveats

These are compile/native measurements, not a formal proof or a claim of
maps/sets convergence, asymptotic maps behavior, or full R2/compiler migration.
The over-budget migration changes program division only; it does not claim to
raise or remove the compiler's memory-place budget. The local Rust 1.88.0
toolchain used for native harnesses was assembled from npm-distributed
rustc/cargo/std packages and is not an official or checksum-verified Rust
distribution; no toolchain provenance claim is made.

Disposable extracted drivers and probe variants remain under
`/tmp/golda-epoch-all-drivers/`, `/tmp/golda-epoch-drivers/`, and
`/tmp/golda-epoch-variant/`. The original `/tmp/id-aba-probes/` directory was
removed after the historical probes; it is not a current artifact location.
