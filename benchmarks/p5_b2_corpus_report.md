# P5 B2 corpus report: incremental == full (observed from outside the crate)

Design: `benchmarks/p5_incremental_design.md` (sections 4, 8, 9). Test file: `tests/p5_incremental_corpus_tests.rs`.
No change to `src/`. No frozen file touched. B1 (fixes) is not in this PR.

## Method
- **Full reference** = fresh child process of the test binary, one compile per process (optimizer cache cold by construction). No seam in `src/` needed.
- **Incremental** = the same compile in the parent process, twice, after other tests have filled the process-global caches (`tiers::INCREMENTAL_FUNC_CACHE`, `stoke::STOKE_CACHE`, frontend futamura cache). Equality is on the emitted bytes, or on the diagnostic text.

## What is covered (test -> result)
| test | covers (design section 4) | result |
|---|---|---|
| `p5_cold_child_equals_in_process_warm_over_matrix` | cold/warm; Legacy<->Certified; baseline<->native CPU; O0–O3; PGO on/off; 8 programs | ok, 256 configurations: 204 byte-identical outputs, 52 identical diagnostics |
| `p5_after_eviction_pressure_warm_equals_cold` | eviction pressure (2300 functions > entry cap 2048); results after pressure | ok (eviction itself is not observable from outside) |
| `p5_stale_revision_and_target_edit_matches_fresh_and_keeps_baseline` | commit after edit equals fresh edit; baseline unchanged; untouched commit shares revision; x86-64 and aarch64 targets | ok |
| `p5_fuel_boundary_never_agrees_when_exhausted` | fuel k-1/k/k+1 in tree oracle and bytecode oracle; exhausted never `AgreeOnCase` | ok; trust-interpreter boundary recorded as a fact (section 9.3) |
| `p5_control_clean_chain_evaluates_without_unwind` | control for the unwind test | ok |
| `p5_unwind_in_interpreter_does_not_poison_thread` | I-21, CALL_DEPTH after panic | **ignored: known FAIL, recorded as a fact, not fixed in B2** (see below) |
| `p5_child_compile` | helper for the cold child | ok (no-op unless spawned) |

Existing coverage not duplicated: FunctionCache input-collision test (`src/tiers.rs`, `collisions_never_substitute_another_input`).

## Known FAIL (fact, not fixed in B2)
Command: `cargo test --release --test p5_incremental_corpus_tests p5_unwind -- --ignored --nocapture`
Result: `assertion left == right failed: clean evaluation after unwind must not be poisoned; left: None; right: Some(19)`. The panic is the expected out-of-range read at `src/trust.rs:429`. Fix belongs to B4 (RAII guard for `CALL_DEPTH`).

## Facts found by the corpus (not caused by the cache)
- `certified` at O3 returns E0904 ("bounded capsule translation inconclusive under certified policy") for `fib`, `sort`, `search`, `arx`, `pure_loop` in all 4 configurations each (20 of 256). Cold and warm agree.
- The "declaration order" programs produce E0012 (callee must be declared before use), in all 32 configurations each. They are diagnostics, **not** an eager/lazy probe. **Eager/lazy coverage is a gap.**
- Trust interpreter fuel (probe program, 20-iteration loop, k = 46): `halted_by_fuel` is `true` at `max_steps = k-1` and `false` at `k` (exact finish). Return value correct at `k`.

## Gaps (not covered by B2, with reason)
- **Forced collisions** (futamura static-value hash, STOKE fingerprint, FunctionCache policy-only): need test seams. FunctionCache policy seam is `tiers.rs` H6 (frozen, pending decision). futamura and STOKE seams are `#[cfg(test)]` in non-frozen `futamura.rs:44` and `stoke.rs:315`, planned with B1. Not claimed here.
- **Eager/lazy projection**: needs a valid lazy-template source (not found in this package).
- **Eviction**: pressure applied, effect not observable.
- **PGO**: the weights map covers only `main`; the per-function path does not read PGO (phase D), so this is a weak probe.
- **Cache-hit report fields** (I-4, I-8, notes on hit): not compared in B2 (only bytes and diagnostics). I-8 belongs to B3.

## Timing (N = 5 runs of the compiled test binary; median; environment below)
Command: `<test binary> --test-threads=2`, wall clock, one run after another, no other cargo process running.
Measured on HEAD `568ddda` (main `2a24c80`, which includes #202 `e5e58af`), i.e. the final head of this PR.
Runs (ms): 12437, 11847, 12391, 11889, 10997. **Median 11 889 ms, min 10 997 ms, max 12 437 ms.**
Earlier figures (median 10 724 ms on an older main) are superseded and are not used here.
Environment: 2 CPU, Intel Xeon 2.60 GHz, rustc 1.101.0, release profile, CARGO_TARGET_DIR separate.

## Receipts (HEAD `568ddda`, main `2a24c80`)
- Build: `cargo test --release --test p5_incremental_corpus_tests --no-run` (RUSTFLAGS `-C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd`): exit 0.
- Run (N=5 timing above): `6 passed; 0 failed; 1 ignored`, exit 0 in all 5 runs.
- Unwind FAIL (fact): `<test binary> p5_unwind --ignored --nocapture` -> `assertion left == right failed: clean evaluation after unwind must not be poisoned; left: None; right: Some(19)`, exit 101. Panic at `src/trust.rs:429` is the intended out-of-range read.
- Matrix (`p5_cold_child_equals_in_process_warm_over_matrix --nocapture`, exit 0, 11.32 s): `P5MATRIX configs=256 ok=204 err=52`.
- Full suite (`cargo test --release --no-fail-fast`, HEAD `568ddda`, `FULL_EXIT=0`): 133 test binaries, **2707 passed, 0 failed, 2 ignored** (1 is the B2 unwind known FAIL, 1 is the `p6_prepared_reuse_measurement` timing test).

## Line references re-checked on HEAD (for design doc section 9)
- `src/trust.rs`: `vm_cache` is at `:5568` (section 9.1 said `:4631` on an older main). `check_function_capsule` `:3985`, `admit_capsule` `:2315`, `clear_interp_slice_heap()` at `:104` and `:2554`, `eval_func` `:92`, `CALL_DEPTH` `:100–104`, depth limit `:111`.
- `src/frontend.rs`: futamura key `:2244–2248`, `__autofut_` `:2271–2294`, `__fut2_` lazy `:5931–5932`, lazy reuse `:5882–5884`, `:8141–8143`, `__fut2_` `:17304–17305`, `__fut3_` `:17389–17390`.
- Frontend areas of agent 3 (`:941`, `:17032`) are not reuse sites and are not touched by B1.
- `src/tiers.rs` and `src/stoke.rs`: unchanged line numbers (sections 8 and 9.1).

## Eager/lazy coverage: explicit gap
The corpus has **no valid eager/lazy projection source**. `order_rev` produces E0012 and is counted as a diagnostic only. A valid lazy-template source is not found in this package. The gap stays open and is not claimed as covered.

## Next (after B2 PR is merged and the final head is re-measured)
- B1 only after coordinator approval of the §8 packet: fixes I-10/I-11, I-13..I-15 (full value comparison), I-8 (notes on hit), and the confirmed defects.
