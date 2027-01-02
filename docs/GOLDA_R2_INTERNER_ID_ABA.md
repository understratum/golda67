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

## Slice-8 M1/M2 addendum — interner scan measurement and design only

### Evidence head and scope

- Measurement head: `94859a0f56d35498d2edcae238bcdb9f8de24fae`. This is the harness revision used for the table; the final PR head is reported separately in the PR body.
- STEP 0 used separate merge-only commits: `ad1d52d52a6217461f313513e269b7626861580e` contained actual `origin/main` `1f4ced4f35c1e2f4662177de1198fcf0cdd64f08`, and `0a4e31831e5997f2deb501716de3d961cfdd1a7d` contains the newer actual `origin/main` `a6a54b586f6b3c9331eb8658a8c0623fc5fcd975`. No rebase or force-push was used.
- Harness: `benchmarks/interner_scan_bench.py`. Reproduce with `python3 benchmarks/interner_scan_bench.py --golda /path/to/golda --json /tmp/interner-scan.json --markdown /tmp/interner-scan.md`; the local raw evidence is `/tmp/golda-slice8-verify-v2/interner-scan-final.json` and `/tmp/golda-slice8-verify-v2/interner-scan-final.md`.
- This slice does not edit `selfhost/core/interner.gld` or `selfhost/core/receipt.json`, does not implement an index or a new interner API, and does not claim maps A3 convergence or a parity decision. The existing known limitation remains truthful.
- Fixtures are not the discarded synthetic prototype: each N is built by N calls to the real public `intern` operation at O2, then its 17-word state and every packed byte are serialized and validated. Benchmark processes reload that fixture outside the timed region; setup is not repeated for each sample.

### M1 method

The workload uses deterministic, distinct 8-byte binary keys. A hit interns the last existing key (index N−1); a miss interns a distinct absent key (index N). Each record is an 8-byte little-endian length plus an 8-byte payload, or 16 bytes. `init_with_capacity` reserves N+1 records, so the miss does not grow or allocate. The timed region is exactly one public `intern` call bracketed by `clock_ns()`; fixture loading, key generation, printing, assertions, and free are excluded.

Every cell has three consecutive process runs. The table gives median [minimum–maximum] in microseconds. A separate counted build uses a temporary copy of `byte_builder.gld` with a marker immediately after the existing packed `buf_write` in `r2_builder_append_word`; the timing build uses pristine sources. Each marker observes one full 8-byte OwnedBuf word write. `bytes/write` is measured packed word bytes divided by measured write calls; it is n/a for a zero-write hit. Metadata and marker-channel writes are excluded.

The ladder preallocates N+1 records and therefore does not exercise failed growth; it is not a transaction test. Existing transactional interner tests remain separate evidence, and this slice changes no growth semantics.

### M1 capacity ladder and public-replay cost

| N | bytes/record | used bytes at N | init_with_capacity bytes | OwnedBuf words | spare record bytes | public-replay setup wall (s) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1000 | 16 | 16000 | 16016 | 2002 | 16 | 0.353 |
| 4000 | 16 | 64000 | 64016 | 8002 | 16 | 5.646 |
| 16000 | 16 | 256000 | 256016 | 32002 | 16 | 90.819 |
| 64000 | 16 | 1024000 | 1024016 | 128002 | 16 | 1499.142 |

The setup wall includes the public insertion replay and fixture serialization/output; the subsequent Python byte validation is outside that wall. It is not a timed `intern` sample. The capacity checks pass at every N: 16 bytes/record, exactly one spare record, and the expected owned-word count.

### M1 complete hit/miss table

| N | tier | operation | median [range] µs | packed bytes appended | packed write calls | packed write bytes | bytes/write |
| ---: | --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1000 | O0 | hit | 938.091 [937.003–977.532] | 0 | 0 | 0 | n/a |
| 1000 | O0 | miss | 941.707 [939.785–965.637] | 16 | 16 | 128 | 8 |
| 1000 | O2 | hit | 693.241 [690.724–697.179] | 0 | 0 | 0 | n/a |
| 1000 | O2 | miss | 690.318 [690.218–701.510] | 16 | 16 | 128 | 8 |
| 4000 | O0 | hit | 3773.837 [3741.288–3828.624] | 0 | 0 | 0 | n/a |
| 4000 | O0 | miss | 3777.543 [3769.501–3804.667] | 16 | 16 | 128 | 8 |
| 4000 | O2 | hit | 2760.491 [2753.688–2781.554] | 0 | 0 | 0 | n/a |
| 4000 | O2 | miss | 2794.884 [2774.435–2893.202] | 16 | 16 | 128 | 8 |
| 16000 | O0 | hit | 15232.067 [15203.937–15493.095] | 0 | 0 | 0 | n/a |
| 16000 | O0 | miss | 15357.730 [15077.484–15701.848] | 16 | 16 | 128 | 8 |
| 16000 | O2 | hit | 11125.483 [11069.517–11156.755] | 0 | 0 | 0 | n/a |
| 16000 | O2 | miss | 11294.673 [11124.858–11334.332] | 16 | 16 | 128 | 8 |
| 64000 | O0 | hit | 62818.074 [60520.730–63838.210] | 0 | 0 | 0 | n/a |
| 64000 | O0 | miss | 60639.465 [60568.845–63200.120] | 16 | 16 | 128 | 8 |
| 64000 | O2 | hit | 45189.270 [45091.843–45741.429] | 0 | 0 | 0 | n/a |
| 64000 | O2 | miss | 44390.612 [44070.088–44569.651] | 16 | 16 | 128 | 8 |

The miss includes the absent-key scan and append. Every generated program asserts the result index, owner, epoch, revision, count, used bytes, capacity, and owned-word count. In particular, a dedup hit leaves revision unchanged; a miss appends exactly 16 logical bytes and causes 16 measured packed word writes (128 bytes passed to `buf_write`, hence 8 bytes/write).

Median scaling ratios for each 4× increase in N are:

| tier / operation | 1k→4k | 4k→16k | 16k→64k |
| --- | ---: | ---: | ---: |
| O0 / hit | 4.023× | 4.036× | 4.124× |
| O0 / miss | 4.011× | 4.066× | 3.948× |
| O2 / hit | 3.982× | 4.030× | 4.062× |
| O2 / miss | 4.049× | 4.041× | 3.930× |

These are single-operation measurements, not an end-to-end workload benchmark. They show why the linear scan remains a material debt at large N; they do not establish that either proposed index is faster until the post-A3 lookup and transaction tests exist.

### M2 design comparison

The following memory and write figures are **analytical layout estimates**, not measurements of a new index. They use int64 words (8 bytes), a declared slot count S=2N (50% load), and the current maps layout of a 7-word header plus 5 ints per slot. Allocator slack and growth/rehash traffic are excluded unless stated. The current interner reserved footprint is `16(N+1) + 17*8 = 16N+152` bytes.

#### Auxiliary maps-owner index

Use an external map owned by the maps owner, with an epoch-qualified key (8-byte epoch + 8-byte payload) and a one-int record-index value. Epoch qualification prevents an old lifetime entry from aliasing a new interner lifetime; the map must also be cleared or rebuilt on reinitialization to keep memory bounded. The current maps layout gives:

- key storage: `16N` bytes;
- metadata: `(7 + 5S)*8 = 80N+56` bytes;
- auxiliary total: `96N+56` bytes;
- combined with the current reserved interner: `112N+208` bytes.

A byte-only key would save another `8N` bytes (`88N+56` auxiliary, combined `104N+208`), but it is not sufficient for ABA unless lifetime clearing and validation are separately proved. It is shown only as a lower-bound variant, not as the recommended design. A self-contained three-field `Id` map value would require an additional layout/value cost and is not included in this estimate.

#### Internal open-addressing table

Keep the packed records as the source of truth and use a table of `(hash, record index, status)` slots, so key bytes are not duplicated. With the same 7-word table header and S=2N, the table region is `(7+3S)*8 = 48N+56` bytes. A concrete reference layout that appends four state words after the existing word 16 would make the state 21 words rather than 17, preserve words 0–16 and builder slice `[8,16)`, and add an explicit 32-byte state cost. The resulting combined reference footprint is `64N+240` bytes.

That is a cost model, **not an approved or implemented layout**. Locating and growing the table in the single-owner `OwnedBuf`, preflighting both regions, and preserving record offsets/StringView invalidation all require an explicit design. A separate table allocation would instead reintroduce a second owner and is not silently counted as an internal solution. If the 17-word/single-owner contract is absolute, this option is rejected rather than assumed compatible.

### Analytical memory at the measured N values

| N | current reserved interner B | auxiliary epoch-qualified combined B | auxiliary byte-key lower bound B | internal reference combined B |
| ---: | ---: | ---: | ---: | ---: |
| 1000 | 16152 | 112208 | 104208 | 64240 |
| 4000 | 64152 | 448208 | 416208 | 256240 |
| 16000 | 256152 | 1792208 | 1664208 | 1024240 |
| 64000 | 1024152 | 7168208 | 6656208 | 4096240 |

The internal reference saves `48N−32` bytes relative to the epoch-qualified auxiliary design, but only after its explicit layout and ownership costs are accepted. These are not claims about measured map performance.

### Write cost and failure surface

For a new miss, the measured current packed append is 16 write calls / 128 packed word bytes / 16 logical appended bytes; a hit has zero packed-storage writes (its metadata error field may still be cleared). The following additional steady-state costs are derived from the existing maps code and the reference internal layout, and exclude growth/rehash and allocator work:

- Auxiliary epoch-qualified map insertion: 16 key-byte writes + 5 slot-word writes + 4 header-word writes = **25 calls / 88 bytes** in addition to the interner append. Byte and word writes are kept separate; there is no meaningful single bytes/write number for this mixed workload.
- Internal reference insertion: 3 slot-word writes + up to 3 header-word writes = **6 calls / 48 bytes** in addition to the interner append. The four-word state extension and table-region initialization are one-time/layout costs, not hidden per-hit costs.
- Both designs need capacity preflight before the first public write. A map growth/rehash can rewrite O(N) slots and invalidate map handles; an internal rehash must not bump the interner insertion revision or move record offsets.

| Concern | Auxiliary maps-owner index | Internal open-addressing table |
| --- | --- | --- |
| Public layout/API | Can leave the interner 17 words and public signature unchanged, but adds a second owner, map state, and lifetime protocol. | Reference needs 17→21 words (+32 B) and a table-region/ownership design; not drop-in. |
| Failed growth transaction | Interner append and map insertion are separate transactions. A map `-12/-22/-75/-116` failure after append cannot be rolled back with the current API; preflight and a single commit/rollback protocol are required. | Can preflight packed reserve and table capacity before either write if implemented as one transaction; growth/rehash must remain fail-closed. |
| ABA and B1/B2A | Must epoch-qualify or clear/rebuild and must still run owner→bounds→epoch validation. A raw byte-key cache can incorrectly resurrect an old index. | Table epoch and record index must be checked with the existing owner/bounds/epoch order; B1 remains `-22`, B2A `-116` by construction. |
| StringView/invalidations | A map hit cannot bypass the existing revalidation rules for resolve/view. Index growth must not alter interner revision or view semantics. | Rehash only index metadata; record offsets and StringView invalidation rules must remain unchanged. |
| Failure surface | Two owners/revisions and map growth add stale-handle, partial-commit, and cleanup paths. | One owner can reduce paths, but layout extension, table exhaustion, overflow, and rehash rollback are new failure surface. |
| Performance evidence | No current maps measurement at N=64k or maps A3 convergence is claimed; worst-case probing is still O(S). | No implementation measurement exists; hashing does not remove worst-case O(S) probing. |

### Option decision table

| Option | Slice-8 decision | Post-A3 condition |
| --- | --- | --- |
| Keep the linear scan | Retain; no implementation change | Default below the N=4000 replay-debt trigger and fallback if neither index passes its transaction/layout gate. |
| Auxiliary epoch-qualified maps-owner index | Defer; no second owner or map API is added here | Preferred at N≥4000 only after maps A3 convergence, epoch/lifetime handling, and a single-transaction failure proof. |
| Internal open-addressing table | Defer; no 17-word layout extension is made here | Consider only with explicit layout cost, single-owner preflight/growth, and unchanged record offsets/StringView rules. |

### Numeric recommendation and decision table

Use a **one-second public-replay debt budget** as an explicit design policy for this addendum (not a claimed performance crossover). On the measured O2 miss curve, N=1000 is below that budget and N=4000 is above it. The recommendation is therefore: retain the scan through N=1000; open the post-A3 index design at **N≥4000**. Prefer the **auxiliary epoch-qualified maps-owner index only after maps A3 convergence and a transaction/ABA proof**. Do not select the internal table unless the owner separately approves the explicit layout cost and single-owner growth design; otherwise retain the scan and record the measured debt. No implementation or parity change is authorized by this slice.

| N | O2 miss median (ms) | public-replay setup wall (s) | decision under the 1 s replay budget |
| ---: | ---: | ---: | --- |
| 1000 | 0.690 | 0.353 | retain scan; no index trigger |
| 4000 | 2.795 | 5.646 | post-A3 auxiliary-index evaluation; internal needs layout approval |
| 16000 | 11.295 | 90.819 | index debt is material; transaction/layout decision before implementation |
| 64000 | 44.391 | 1499.142 | index debt is material; transaction/layout decision before implementation |

At N=64000 the measured O2 miss median is **44.391 ms** and the public-replay setup wall is **1499.142 s**. This is the numeric deferral/debt record; it is not silently closed. Parity remains the owner’s decision after maps A3 convergence.
