#![forbid(unsafe_code)]
//! R2 Phase B (Agent 4): P8 contour against the REAL core APIs
//! (storage/vector/byte_builder/arena #283, interner #280, arith
//! #278), replacing the slice-1 StubDriver placeholder. The Rust
//! reference model (tests/support/r2_p8_model.rs, from #279) stays
//! the oracle; parity is claimed only where a run below measured
//! it. Results per REQ-C1..C11 are in docs/GOLDA_R2_P8_CONTOUR.md
//! and the PR body; divergences are pinned factually here (core
//! behavior), with the expected-per-model verdict in comments --
//! src/ and selfhost/core are NOT touched in this slice.
//!
//! Legs (measured, probe-verified before pinning):
//! - native O0/O2: full differential traces below (agree/diverge).
//! - reference_eval / oracle_vm / vm-replay: NOT runnable for the
//!   storage/interner containers -- measured Err(Unsupported) at
//!   the first core forms (OwnedBuf lifecycle StdCalls, &mut-slice
//!   parameters, struct values). Pinned as factual Unsupported;
//!   the bisect drivers name the first unsupported forms.
//! - arith receipts return structs: direct engine entry is
//!   Unsupported (struct-return gap, measured in Phase A); the
//!   scalar @wrap_* kernels are spec in both engines (Phase A /
//!   A2 flipped pins) and re-anchored here once.

#[path = "support/r2_p8_model.rs"]
mod model;
use model::{Err, HandleDriver, Model, StorageDriver};

use golda::ast::{OptTier, TargetOs};
use golda::cpu::CpuFeatures;
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{evaluate, EvalError, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Stage(PathBuf);
impl Stage {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "r2p8real_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // Stage core sources next to generated drivers so Golda
        // imports resolve. interner.gld defines its own main():
        // the staged copy drops that one line (repo file untouched).
        let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/core");
        for f in ["storage.gld", "vector.gld", "byte_builder.gld", "arena.gld", "arith.gld"] {
            std::fs::copy(core.join(f), dir.join(f)).unwrap();
        }
        let interner = std::fs::read_to_string(core.join("interner.gld")).unwrap();
        let kept: Vec<&str> = interner
            .lines()
            .filter(|l| !l.trim_start().starts_with("fn main()"))
            .collect();
        std::fs::write(dir.join("interner.gld"), kept.join("\n")).unwrap();
        Stage(dir)
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn native_trace(stage: &Stage, label: &str, src: &str, tier: OptTier) -> Vec<String> {
    let sp = stage.0.join(format!("{label}.gld"));
    std::fs::write(&sp, src).unwrap();
    let bp = stage.0.join(format!("{label}_{tier:?}.bin"));
    golda::compile_file_to_path_with_options(
        &sp,
        &bp,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
        None,
    )
    .unwrap_or_else(|e| panic!("{label} native {tier:?} compile: {}", e.replace('\u{1b}', "")));
    let mut attempt = 0;
    let out = loop {
        match std::process::Command::new(&bp).output() {
            Ok(o) => break o,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => panic!("{label} native run: {e}"),
        }
    };
    assert!(out.status.success(), "{label} native {tier:?} exit {:?}", out.status.code());
    String::from_utf8_lossy(&out.stdout).lines().map(|s| s.trim().to_string()).collect()
}

fn native_compile_err(stage: &Stage, label: &str, src: &str) -> String {
    let sp = stage.0.join(format!("{label}.gld"));
    std::fs::write(&sp, src).unwrap();
    let bp = stage.0.join(format!("{label}_diag.bin"));
    match golda::compile_file_to_path_with_options(
        &sp,
        &bp,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        OptTier::O0,
        None,
    ) {
        Ok(_) => panic!("{label}: expected compile diagnostic, compiled fine"),
        Err(e) => e.replace('\u{1b}', ""),
    }
}

/// Flattened source for the engine legs: string compilation cannot
/// resolve file imports, so core texts are concatenated (import
/// lines and interner's own main dropped; same code text).
fn flat_src(driver: &str, imports: &[&str]) -> String {
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("selfhost/core");
    let mut out = String::new();
    for f in imports {
        let text = std::fs::read_to_string(core.join(f)).unwrap();
        for line in text.lines() {
            let t = line.trim_start();
            if !t.starts_with("import ") && !t.starts_with("fn main()") {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    for line in driver.lines() {
        if !line.trim_start().starts_with("import ") {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn engine_main_outcomes(flat: &str) -> (String, String, String) {
    let p = golda::compile_to_sir_with_tier(flat, OptTier::O0).expect("sir compile");
    let mut fuel = 4_000_000usize;
    let r = evaluate(&p, "main", &[], &mut fuel);
    let vm = PreparedProgram::new(&p).expect("prepare");
    let mut f2 = 4_000_000usize;
    let v = vm.execute("main", &[], &mut f2, &mut Scratch::default());
    let bytes = vm.to_bytes();
    let replay = match PreparedProgram::from_bytes(&bytes) {
        Ok(back) => {
            let mut f3 = 4_000_000usize;
            format!("{:?}", back.execute("main", &[], &mut f3, &mut Scratch::default()))
        }
        Err(e) => format!("decode-Err({e:?})"),
    };
    (format!("{r:?}"), format!("{v:?}"), replay)
}

fn lit(v: i64) -> String {
    if v == i64::MIN {
        "-9223372036854775807 - 1".to_string()
    } else {
        v.to_string()
    }
}

// ---------------------------------------------------------------------
// Vector scenario (REQ-C1/C2/C5/C9/C11). Trace lines annotated.
// ---------------------------------------------------------------------
const VEC_MAIN: &str = r#"
import "vector.gld"
fn main() {
    let mut state: [int; 8] = [0; 8]
    let mut storage = r2_vec_init(100, 2, &mut state)
    println(state[5])
    storage = r2_vec_push(storage, &mut state, 42)
    println(state[5])
    let h0 = r2_vec_handle(&state, 0)
    storage = r2_vec_get(storage, &mut state, h0)
    println(state[5])
    println(state[4])
    storage = r2_vec_push(storage, &mut state, 43)
    println(state[5])
    storage = r2_vec_push(storage, &mut state, 44)
    println(state[5])
    storage = r2_vec_get(storage, &mut state, h0)
    println(state[5])
    let h2 = r2_vec_handle(&state, 2)
    storage = r2_vec_get(storage, &mut state, h2)
    println(state[5])
    println(state[4])
    storage = r2_vec_set(storage, &mut state, h2, 99)
    println(state[5])
    let h0b = r2_vec_handle(&state, 0)
    storage = r2_vec_get(storage, &mut state, h0b)
    println(state[5])
    println(state[4])
    let fw = R2VecHandle::{ owner: 100, revision: state[3] + 9, index: 0 }
    storage = r2_vec_get(storage, &mut state, fw)
    println(state[5])
    let hoob = r2_vec_handle(&state, 99)
    storage = r2_vec_get(storage, &mut state, hoob)
    println(state[5])
    let ff = R2VecHandle::{ owner: 100, revision: state[3], index: 1 }
    storage = r2_vec_get(storage, &mut state, ff)
    println(state[5])
    println(state[4])
    let rc = r2_vec_free(storage, &mut state)
    println(rc)
    let mut storage2 = r2_vec_init(100, 1, &mut state)
    println(state[5])
    let rc2 = r2_vec_free(storage2, &mut state)
    println(rc2)
}
"#;

// Vector trace is taken in two halves because the reinit half needs
// the owner again; see VEC_MAIN2 (free -> reinit ABA, REQ-C1/C2).
const VEC_MAIN2: &str = r#"
import "vector.gld"
fn main() {
    let mut state: [int; 8] = [0; 8]
    let mut storage = r2_vec_init(100, 2, &mut state)
    println(state[5])
    storage = r2_vec_push(storage, &mut state, 42)
    storage = r2_vec_push(storage, &mut state, 43)
    storage = r2_vec_push(storage, &mut state, 44)
    let h2 = r2_vec_handle(&state, 2)
    storage = r2_vec_get(storage, &mut state, h2)
    println(state[5])
    println(state[4])
    let rc = r2_vec_free(storage, &mut state)
    println(rc)
    let mut storage2 = r2_vec_init(100, 1, &mut state)
    println(state[5])
    println(state[3])
    storage2 = r2_vec_get(storage2, &mut state, h2)
    println(state[5])
    storage2 = r2_vec_push(storage2, &mut state, 7)
    println(state[5])
    let h7 = r2_vec_handle(&state, 0)
    storage2 = r2_vec_get(storage2, &mut state, h7)
    println(state[5])
    println(state[4])
    let rc2 = r2_vec_free(storage2, &mut state)
    println(rc2)
}
"#;

const VEC_OVF: &str = r#"
import "vector.gld"
fn main() {
    let mut state: [int; 8] = [0; 8]
    let mut storage = r2_vec_init(100, 1, &mut state)
    println(state[5])
    storage = r2_vec_push(storage, &mut state, 42)
    println(state[5])
    state[3] = 9223372036854775807
    storage = r2_vec_push(storage, &mut state, 43)
    println(state[5])
    println(state[0])
    println(state[3])
    println(state[6])
    let h = r2_vec_handle(&state, 0)
    storage = r2_vec_get(storage, &mut state, h)
    println(state[5])
    let rc = r2_vec_free(storage, &mut state)
    println(rc)
}
"#;

const BUILDER_MAIN: &str = r#"
import "byte_builder.gld"
fn main() {
    let mut state: [int; 8] = [0; 8]
    let mut storage = r2_builder_init(200, 8, &mut state)
    println(state[5])
    storage = r2_builder_push(storage, &mut state, 65)
    let h0 = r2_builder_handle(&state, 0)
    storage = r2_builder_push(storage, &mut state, 66)
    storage = r2_builder_push(storage, &mut state, 67)
    storage = r2_builder_unpack(storage, &mut state, h0)
    println(state[5])
    println(state[4])
    storage = r2_builder_push(storage, &mut state, 68)
    storage = r2_builder_push(storage, &mut state, 69)
    storage = r2_builder_push(storage, &mut state, 70)
    storage = r2_builder_push(storage, &mut state, 71)
    storage = r2_builder_push(storage, &mut state, 72)
    storage = r2_builder_push(storage, &mut state, 73)
    println(state[5])
    storage = r2_builder_unpack(storage, &mut state, h0)
    println(state[5])
    let h8 = r2_builder_handle(&state, 8)
    storage = r2_builder_unpack(storage, &mut state, h8)
    println(state[5])
    println(state[4])
    storage = r2_builder_pack(storage, &mut state, h8, 256)
    println(state[5])
    let h99 = r2_builder_handle(&state, 99)
    storage = r2_builder_unpack(storage, &mut state, h99)
    println(state[5])
    let rc = r2_builder_free(storage, &mut state)
    println(rc)
}
"#;

const ARENA_MAIN: &str = r#"
import "arena.gld"
fn main() {
    let mut state: [int; 8] = [0; 8]
    let mut storage = r2_arena_init(300, 16, 2, &mut state)
    println(state[5])
    storage = r2_arena_alloc(storage, &mut state, 2)
    println(state[5])
    println(state[4])
    let h1 = r2_arena_handle(&state, state[4], 2)
    storage = r2_arena_set(storage, &mut state, h1, 0, 42)
    println(state[5])
    storage = r2_arena_alloc(storage, &mut state, 2)
    println(state[4])
    let h2 = r2_arena_handle(&state, state[4], 2)
    storage = r2_arena_set(storage, &mut state, h2, 0, 77)
    println(state[5])
    storage = r2_arena_get(storage, &mut state, h1, 0)
    println(state[5])
    println(state[4])
    let fh = R2ArenaHandle::{ owner: 300, revision: state[3], index: 0, words: 4 }
    storage = r2_arena_get(storage, &mut state, fh, 2)
    println(state[5])
    println(state[4])
    let fu = R2ArenaHandle::{ owner: 300, revision: state[3], index: 1, words: 2 }
    storage = r2_arena_get(storage, &mut state, fu, 0)
    println(state[5])
    storage = r2_arena_clear(storage, &mut state)
    println(state[5])
    storage = r2_arena_get(storage, &mut state, h1, 0)
    println(state[5])
    storage = r2_arena_alloc(storage, &mut state, 17)
    println(state[5])
    println(r2_arena_used(&state))
    let rc = r2_arena_free(storage, &mut state)
    println(rc)
}
"#;

const INTERNER_MAIN: &str = r#"
import "interner.gld"
fn view_byte(r: Result[StringView, int]) -> int {
    return match r { Ok(v) => v.data[0], Err(e) => -1000 + e }
}
fn main() {
    let mut storage: [u8; 16] = [u8(0); 16]
    let mut state: [int; 12] = [0; 12]
    println(init(&mut state, 7))
    let ab: [u8; 2] = [u8(97), u8(98)]
    let ac: [u8; 2] = [u8(97), u8(99)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern((&mut storage).slice(0, 16), &mut state, &ab, root0)
    println(id_error(a))
    let aid = a.unwrap_or(fallback_id())
    println(aid.index)
    let root1 = root_handle(&state).unwrap_or(fallback_handle())
    let a2 = intern((&mut storage).slice(0, 16), &mut state, &ab, root1)
    println(id_error(a2))
    println(state[3])
    let root2 = root_handle(&state).unwrap_or(fallback_handle())
    let b = intern((&mut storage).slice(0, 16), &mut state, &ac, root2)
    println(id_error(b))
    let bid = b.unwrap_or(fallback_id())
    println(bid.index)
    let stale_root = intern((&mut storage).slice(0, 16), &mut state, &ab, root2)
    println(id_error(stale_root))
}
"#;

// Interner part A2 (resolve/forge/raw-view); part A1 above carries
// init/dedup/stale-root. Split because one main exceeds the O2
// memory-place budget (E0901, measured). Setup is replayed.
const INTERNER_MAIN_A2: &str = r#"
import "interner.gld"
fn view_byte(r: Result[StringView, int]) -> int {
    return match r { Ok(v) => v.data[0], Err(e) => -1000 + e }
}
fn main() {
    let mut storage: [u8; 16] = [u8(0); 16]
    let mut state: [int; 12] = [0; 12]
    println(init(&mut state, 7))
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern((&mut storage).slice(0, 16), &mut state, &ab, root0)
    println(id_error(a))
    let aid = a.unwrap_or(fallback_id())
    println(view_byte(resolve_id(&storage, &state, aid)))
    let fh = StringHandle::{ owner_id: 7, revision: state[1], index: 0 }
    println(view_byte(resolve(&storage, &state, fh)))
    let foreign = Id::{ owner_id: 8, index: 0 }
    println(view_byte(resolve_id(&storage, &state, foreign)))
    let oob = Id::{ owner_id: 7, index: 9 }
    println(view_byte(resolve_id(&storage, &state, oob)))
}
"#;

// Interner part A3 (raw-view mutation): separate program for the
// O2 memory-place budget (measured E0901 at 127 objects).
const INTERNER_MAIN_A3: &str = r#"
import "interner.gld"
fn view_byte(r: Result[StringView, int]) -> int {
    return match r { Ok(v) => v.data[0], Err(e) => -1000 + e }
}
fn main() {
    let mut storage: [u8; 16] = [u8(0); 16]
    let mut state: [int; 12] = [0; 12]
    println(init(&mut state, 7))
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern((&mut storage).slice(0, 16), &mut state, &ab, root0)
    println(id_error(a))
    let aid = a.unwrap_or(fallback_id())
    let v = resolve_id(&storage, &state, aid)
    storage[0] = u8(122)
    println(view_byte(v))
}
"#;

// Interner part B (reinit ABA + revision overflow) is a separate
// program: the single-main driver exceeds the O2 memory-place
// budget (E0901, 127 objects -- measured). Setup is replayed.
const INTERNER_MAIN_B: &str = r#"
import "interner.gld"
fn view_byte(r: Result[StringView, int]) -> int {
    return match r { Ok(v) => v.data[0], Err(e) => -1000 + e }
}
fn main() {
    let mut storage: [u8; 16] = [u8(0); 16]
    let mut state: [int; 12] = [0; 12]
    println(init(&mut state, 7))
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern((&mut storage).slice(0, 16), &mut state, &ab, root0)
    println(id_error(a))
    let aid = a.unwrap_or(fallback_id())
    println(init(&mut state, 7))
    let xy: [u8; 2] = [u8(120), u8(121)]
    let root3 = root_handle(&state).unwrap_or(fallback_handle())
    let b2 = intern((&mut storage).slice(0, 16), &mut state, &xy, root3)
    println(id_error(b2))
    println(view_byte(resolve_id(&storage, &state, aid)))
    state[1] = 9223372036854775807
    let cd: [u8; 2] = [u8(99), u8(100)]
    let root4 = root_handle(&state).unwrap_or(fallback_handle())
    let c = intern((&mut storage).slice(0, 16), &mut state, &cd, root4)
    println(id_error(c))
    println(state[3])
}
"#;

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// Native differential traces: core behavior is pinned exactly;
/// per-line expected-per-model verdicts are in comments. Diverge
/// rows (model != core) are marked DIVERGE.
#[test]
fn native_traces_match_measured_core() {
    let stage = Stage::new();
    for tier in [OptTier::O0, OptTier::O2] {
        // --- Vector main: growth stale (C11 agree), write-through
        // current handle non-structural (agree), forged wrong-rev
        // stale (agree), OOB bounds (agree), forged correct-rev
        // accepted (behavior agree with model validate(); REQ-C5
        // unmet by both -- handle is plain public data).
        let got = native_trace(&stage, "vec_main", VEC_MAIN, tier);
        let want = strings(&[
            "0",  // init ok
            "0",  // push 42 (in capacity)
            "0", "42", // get h0
            "0",  // push 43 (len=cap)
            "0",  // push 44 (growth -> revision bump)
            "-61", // get pre-growth h0: STALE (C11 agree)
            "0", "44", // fresh handle(2) reads new element
            "0",  // set via current handle (non-structural)
            "0", "42", // handle(0) still valid after write (agree)
            "-61", // forged wrong revision: STALE (agree)
            "-22", // handle(99): BOUNDS (agree)
            "0", "43", // forged correct-rev struct literal accepted (C5)
            "0",  // free rc
            "0",  // reinit ok
            "0",  // free rc2
        ]);
        assert_eq!(got, want, "vec_main {tier:?}");

        // --- Vector free/reinit (C2/C1): access after free is
        // -61 (core conflates retired with stale; model class
        // RetiredOwner -- verdict agree, class C9 partial).
        // Reinit bumps revision (state[3]=2): old handle stays
        // rejected (ABA agree).
        let got = native_trace(&stage, "vec_main2", VEC_MAIN2, tier);
        let want = strings(&[
            "0", // init
            "0", "44", // get h2 before free
            "0", // free rc
            "0", // reinit ok
            "2", // revision after reinit (free did not bump; init did)
            "-61", // old h2 after reinit: STALE (ABA agree)
            "0", // push 7
            "0", "7", // fresh handle reads
            "0", // free rc2
        ]);
        assert_eq!(got, want, "vec_main2 {tier:?}");

        // --- Vector revision overflow (C10): -75, len and revision
        // unchanged, BUT lifecycle retired (state[6]=2) and later
        // access stale. Model: RevisionOverflow with state fully
        // unchanged (owner still live, seeded-rev view still Ok).
        // DIVERGE (lifecycle bit + subsequent access).
        let got = native_trace(&stage, "vec_ovf", VEC_OVF, tier);
        let want = strings(&["0", "0", "-75", "1", "9223372036854775807", "2", "-61", "0"]);
        assert_eq!(got, want, "vec_ovf {tier:?}");

        // --- Builder: in-capacity pushes do NOT bump (h0 stays
        // valid: model push always bumps -> DIVERGE vs model,
        // core matches REQ-C11 growth wording); crossing capacity
        // bumps (stale agree); pack 256 bounds; idx99 bounds.
        let got = native_trace(&stage, "builder_main", BUILDER_MAIN, tier);
        let want = strings(&[
            "0", // init
            "0", "65", // unpack h0 after in-capacity pushes: OK (DIVERGE vs model push)
            "0", // push 73 (growth)
            "-61", // unpack pre-growth h0: STALE (agree)
            "0", "73", // fresh h8
            "-22", // pack 256: BOUNDS (agree C8)
            "-22", // unpack idx99: BOUNDS (agree)
            "0", // free rc
        ]);
        assert_eq!(got, want, "builder_main {tier:?}");

        // --- Arena: alloc does not bump (agree: no resize op);
        // forged overlapping handle READS the other allocation
        // (REQ-C6 DIVERGE: no disjointness/provenance); unaligned
        // forged handle rejected by alignment fact; clear bumps
        // (C4 agree); exhausted alloc -12 with used unchanged (C8).
        let got = native_trace(&stage, "arena_main", ARENA_MAIN, tier);
        let want = strings(&[
            "0", // init
            "0", "0", // alloc ok, offset 0
            "0", // set h1
            "2", // alloc2 offset 2
            "0", // set h2
            "0", "42", // get h1 after alloc2: still valid (agree)
            "0", "77", // forged overlap handle reads h2 word (C6 DIVERGE)
            "-22", // unaligned forged handle: BOUNDS (alignment fact agree)
            "0", // clear ok
            "-61", // get h1 after clear: STALE (C4 agree)
            "-12", // alloc 17 > cap: NOMEM (agree C8)
            "0", // used unchanged
            "0", // free rc
        ]);
        assert_eq!(got, want, "arena_main {tier:?}");

        // --- Interner: dedup keeps revision/count (agree); new
        // entry bumps revision -> old root stale -116 (C11 agree);
        // resolve_id stable across growth (agree); forged correct-
        // rev handle accepted (C5); foreign -18 / oob -22 explicit
        // (C8 agree); raw StringView.data MUTATES after resolve
        // (122='z': C5/D3 DIVERGE, receipt-known limitation);
        // reinit resets revision to 0 with NO tombstone: old Id
        // resolves the NEW string "xy" (120='x') -- ABA
        // resurrection (C1/C2 DIVERGE); revision MAX -> -75 with
        // count unchanged (C10 agree).
        let got = native_trace(&stage, "interner_main", INTERNER_MAIN, tier);
        let want = strings(&[
            "0", // init
            "0", // intern ab ok
            "0", // aid.index
            "0", // intern ab again ok (dedup)
            "1", // count still 1
            "0", // intern ac ok
            "1", // bid.index
            "-116", // intern with pre-bump root: stale revision
        ]);
        assert_eq!(got, want, "interner_main {tier:?}");
        let got = native_trace(&stage, "interner_main_a2", INTERNER_MAIN_A2, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay)
            "97", // resolve aid: 'a' stable
            "97", // forged correct-rev handle resolves (C5)
            "-1018", // foreign owner: -1000 + (-18)
            "-1022", // oob index: -1000 + (-22)
        ]);
        assert_eq!(got, want, "interner_main_a2 {tier:?}");
        let got = native_trace(&stage, "interner_main_a3", INTERNER_MAIN_A3, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay)
            "122", // raw view after storage mutation: 'z' (C5 DIVERGE)
        ]);
        assert_eq!(got, want, "interner_main_a3 {tier:?}");
        let got = native_trace(&stage, "interner_main_b", INTERNER_MAIN_B, tier);
        let want = strings(&[
            "0", // init
            "0", // intern ab ok
            "0", // reinit (no free/tombstone in interner API)
            "0", // intern xy ok
            "120", // OLD aid resolves NEW string 'x' (C1/C2 DIVERGE)
            "-75", // intern at revision MAX: overflow, no write
            "1", // count unchanged
        ]);
        assert_eq!(got, want, "interner_main_b {tier:?}");
    }
}

/// Model cross-check for the vector rows: the same op sequences run
/// through the Rust reference model; translated verdicts must equal
/// the core codes on agree rows and differ exactly on the pinned
/// diverge rows. Core code mapping (REQ-C9 measured): StaleRevision
/// and RetiredOwner both collapse to -61 in storage core;
/// OutOfBounds -> -22; RevisionOverflow -> -75.
#[test]
fn model_crosscheck_vector_rows() {
    let mut m = Model::new();
    let h = m.create(vec![42]).unwrap();
    // in-capacity push: model bumps on ANY push (fail-closed
    // over-approximation) -> pre-push view StaleRevision, whereas
    // core (trace above) keeps it valid. DIVERGE pinned.
    let v_pre = m.view(h, 0, 1, false, false).unwrap();
    let h = m.push(h, 43).unwrap();
    assert_eq!(
        m.read(v_pre, 0),
        Err(Err::StaleRevision),
        "model: push bumps revision (core: no bump within capacity -- DIVERGE)"
    );
    // growth push in core == structural in model: agree stale.
    let v_mid = m.view(h, 0, 1, false, false).unwrap();
    let h = m.push(h, 44).unwrap();
    assert_eq!(m.read(v_mid, 0), Err(Err::StaleRevision), "growth stale agree");
    // free: model RetiredOwner; core -61 (conflated). Verdict
    // (reject) agrees; class distinction collapsed (C9 partial).
    let v_post = m.view(h, 2, 1, false, false).unwrap();
    m.free_owner(h).unwrap();
    assert_eq!(m.read(v_post, 0), Err(Err::RetiredOwner), "model retired; core -61");
    // ABA: model mints a fresh owner id on create (old view
    // UnknownOwner); core reuses the logical owner id and bumps
    // revision (STALE). Both reject; class names differ.
    let h2 = m.create(vec![7]).unwrap();
    assert_eq!(m.read(v_post, 0), Err(Err::RetiredOwner), "ABA: old view never revives (model)");
    let v7 = m.view(h2, 0, 1, false, false).unwrap();
    assert_eq!(m.read(v7, 0), Ok(7), "fresh collection reads (core trace 7 agree)");
    // forged correct-revision view: model validate() passes on
    // owner+revision alone -- same acceptance as core (REQ-C5 is
    // unmet by both; pinned as agreement of behavior).
    let forged = model::View {
        owner: h2.owner,
        revision: h2.revision,
        start: 0,
        len: 1,
        mutable: false,
        opaque: false,
    };
    assert_eq!(m.read(forged, 0), Ok(7), "forged correct-rev accepted by model too (C5)");
}

/// Arith receipts (native): chk_* ok/value trace vs independent
/// checked/wrapping expectations (model verdict classes for
/// add/sub/mul/div/mod overflow: ok=false exactly on checked_*
/// failure -- C8/C10 agree). Engine legs for receipts are pinned
/// in engine_legs_not_runnable_struct_return below.
#[test]
fn arith_receipts_native_trace() {
    const MINV: i64 = i64::MIN;
    // (op, a, b)
    const CASES: &[(&str, i64, i64)] = &[
        ("div", 7, 2), ("div", -7, 2), ("div", 7, -2), ("div", -7, -2),
        ("div", 7, 0), ("div", MINV, -1), ("div", MINV, 1), ("div", MINV, 2),
        ("div", 5, -1), ("div", 0, -1), ("div", -1, -1),
        ("mod", 7, 2), ("mod", -7, 2), ("mod", 7, -2), ("mod", -7, -2),
        ("mod", 7, 0), ("mod", MINV, -1), ("mod", 5, -1), ("mod", MINV, 2),
        ("add", 2, 3), ("add", i64::MAX, 1), ("add", MINV, -1),
        ("sub", MINV, 1), ("sub", 2, 5),
        ("mul", i64::MAX, 2), ("mul", -3, 4), ("mul", 4294967296, 4294967296),
    ];
    let mut src = String::from("import \"arith.gld\"\n");
    for (k, (op, a, b)) in CASES.iter().enumerate() {
        src.push_str(&format!(
            "fn c{k}() {{\n    let r = chk_{op}({}, {})\n    println(r.ok)\n    println(r.value)\n}}\n",
            lit(*a),
            lit(*b)
        ));
    }
    src.push_str("fn main() {\n");
    for k in 0..CASES.len() {
        src.push_str(&format!("    c{k}()\n"));
    }
    src.push_str("}\n");
    let stage = Stage::new();
    let mut want: Vec<String> = Vec::new();
    for (op, a, b) in CASES {
        let (ok, value) = match *op {
            "add" => (a.checked_add(*b).is_some(), a.wrapping_add(*b)),
            "sub" => (a.checked_sub(*b).is_some(), a.wrapping_sub(*b)),
            "mul" => (a.checked_mul(*b).is_some(), a.wrapping_mul(*b)),
            "div" => {
                if *b == 0 || (*a == i64::MIN && *b == -1) {
                    (false, 0)
                } else {
                    (true, a / b)
                }
            }
            _ => {
                if *b == 0 || (*a == i64::MIN && *b == -1) {
                    (false, 0)
                } else {
                    (true, a % b)
                }
            }
        };
        want.push(ok.to_string());
        want.push(value.to_string());
    }
    for tier in [OptTier::O0, OptTier::O2] {
        let got = native_trace(&stage, "arith_main", &src, tier);
        assert_eq!(got, want, "arith receipts {tier:?}");
    }
}

/// Compile-diagnostic legs (REQ-C7/C8 at the language level):
/// linear owner discipline is enforced by the frontend with the
/// exact SPEC codes (D5 -> E0201/E0202), and unprovable state
/// bounds are rejected at compile time (E0102) rather than
/// trapping at runtime.
#[test]
fn compile_diagnostic_legs() {
    let stage = Stage::new();
    let double_free = r#"
import "vector.gld"
fn main() {
    let mut state: [int; 8] = [0; 8]
    let storage = r2_vec_init(100, 2, &mut state)
    let a = r2_vec_free(storage, &mut state)
    let b = r2_vec_free(storage, &mut state)
    println(a + b)
}
"#;
    let e = native_compile_err(&stage, "double_free", double_free);
    assert!(e.contains("E0201"), "double-free must be E0201, got: {e}");

    let use_after_free = r#"
import "vector.gld"
fn main() {
    let mut state: [int; 8] = [0; 8]
    let storage = r2_vec_init(100, 2, &mut state)
    let a = r2_vec_free(storage, &mut state)
    let storage2 = r2_vec_push(storage, &mut state, 1)
    println(a)
    let _ = r2_vec_free(storage2, &mut state)
}
"#;
    let e = native_compile_err(&stage, "use_after_free", use_after_free);
    assert!(e.contains("E0201"), "use-after-free must be E0201, got: {e}");

    let leak = r#"
import "vector.gld"
fn main() {
    let mut state: [int; 8] = [0; 8]
    let storage = r2_vec_init(100, 2, &mut state)
    println(state[5])
}
"#;
    let e = native_compile_err(&stage, "leak", leak);
    assert!(e.contains("E0202"), "leak must be E0202, got: {e}");

    let short_state = r#"
import "vector.gld"
fn main() {
    let mut state: [int; 4] = [0; 4]
    let mut storage = r2_vec_init(100, 2, &mut state)
    println(state[5])
    let rc = r2_vec_free(storage, &mut state)
    println(rc)
}
"#;
    let e = native_compile_err(&stage, "short_state", short_state);
    assert!(e.contains("E0102"), "short state must be E0102 (unprovable bounds), got: {e}");
}

/// Engine legs (reference_eval / oracle_vm / vm-replay) are NOT
/// runnable for storage/interner containers: measured
/// Err(Unsupported) in both engines (replay: bytes decode, execute
/// Unsupported). First unsupported forms (bisect-pinned below):
/// OwnedBuf lifecycle (empty_buf/buf_len/free_buf), &mut-[int]
/// slice parameters, struct literal/field values. Native traces
/// above are the differential legs for these containers.
#[test]
fn engine_legs_not_runnable_measured() {
    let vec_ret = flat_src(
        r#"
fn main() -> int {
    let mut state: [int; 8] = [0; 8]
    let mut storage = r2_vec_init(100, 2, &mut state)
    storage = r2_vec_push(storage, &mut state, 42)
    let h = r2_vec_handle(&state, 0)
    storage = r2_vec_get(storage, &mut state, h)
    let v = state[4]
    let rc = r2_vec_free(storage, &mut state)
    return v * 10 + rc
}
"#,
        &["storage.gld", "vector.gld"],
    );
    let (r, v, replay) = engine_main_outcomes(&vec_ret);
    assert_eq!(r, "Err(Unsupported)", "reference vec");
    assert_eq!(v, "Err(Unsupported)", "vm vec");
    assert_eq!(replay, "Err(Unsupported)", "vm replay vec (decode ok, execute Unsupported)");

    let builder = flat_src(
        r#"
fn main() -> int {
    let mut state: [int; 8] = [0; 8]
    let mut storage = r2_builder_init(200, 8, &mut state)
    storage = r2_builder_push(storage, &mut state, 65)
    let h = r2_builder_handle(&state, 0)
    storage = r2_builder_unpack(storage, &mut state, h)
    let v = state[4]
    let rc = r2_builder_free(storage, &mut state)
    return v + rc
}
"#,
        &["storage.gld", "byte_builder.gld"],
    );
    let (r, v, _) = engine_main_outcomes(&builder);
    assert_eq!(r, "Err(Unsupported)", "reference builder");
    assert_eq!(v, "Err(Unsupported)", "vm builder");

    let arena = flat_src(
        r#"
fn main() -> int {
    let mut state: [int; 8] = [0; 8]
    let mut storage = r2_arena_init(300, 16, 2, &mut state)
    storage = r2_arena_alloc(storage, &mut state, 2)
    let h = r2_arena_handle(&state, state[4], 2)
    storage = r2_arena_set(storage, &mut state, h, 0, 42)
    let rc = r2_arena_free(storage, &mut state)
    return state[4] + rc
}
"#,
        &["storage.gld", "arena.gld"],
    );
    let (r, v, _) = engine_main_outcomes(&arena);
    assert_eq!(r, "Err(Unsupported)", "reference arena");
    assert_eq!(v, "Err(Unsupported)", "vm arena");

    let interner = flat_src(
        r#"
fn main() -> int {
    let mut storage: [u8; 16] = [u8(0); 16]
    let mut state: [int; 12] = [0; 12]
    let rc = init(&mut state, 7)
    return rc + state[2]
}
"#,
        &["interner.gld"],
    );
    let (r, v, _) = engine_main_outcomes(&interner);
    assert_eq!(r, "Err(Unsupported)", "reference interner");
    assert_eq!(v, "Err(Unsupported)", "vm interner");

    // Bisect pins: the first unsupported forms themselves.
    let forms: Vec<(&str, &str)> = vec![
        (
            "empty_buf lifecycle",
            "fn main() -> int {\n    let b = empty_buf()\n    let n = buf_len(b)\n    free_buf(b)\n    return n\n}\n",
        ),
        (
            "&mut slice param",
            "fn bump(s: &mut [int]) -> int {\n    s[0] = s[0] + 1\n    return s[0]\n}\nfn main() -> int {\n    let mut state: [int; 8] = [0; 8]\n    return bump(&mut state)\n}\n",
        ),
        (
            "struct literal+field",
            "struct H { owner: int, revision: int, index: int }\nfn main() -> int {\n    let h = H::{ owner: 5, revision: 6, index: 7 }\n    return h.owner * 100 + h.revision * 10 + h.index\n}\n",
        ),
    ];
    for (label, src) in forms {
        let p = golda::compile_to_sir_with_tier(src, OptTier::O0).expect("form compile");
        let mut fuel = 4_000_000usize;
        assert_eq!(
            evaluate(&p, "main", &[], &mut fuel),
            Err(EvalError::Unsupported),
            "reference form {label}"
        );
        let mut f2 = 4_000_000usize;
        let vv = PreparedProgram::new(&p)
            .expect("prepare form")
            .execute("main", &[], &mut f2, &mut Scratch::default());
        assert_eq!(vv, Err(EvalError::Unsupported), "vm form {label}");
    }

    // Arith: direct struct-receipt entry is Unsupported in both
    // engines (struct-return gap, Phase A measurement); the scalar
    // @wrap kernel is spec in both (anchor re-pin).
    let arith = flat_src(
        r#"
fn main() -> int {
    let r = chk_add(2, 3)
    if r.ok { return r.value }
    return -1
}
"#,
        &["arith.gld"],
    );
    let (r, v, _) = engine_main_outcomes(&arith);
    assert_eq!(r, "Err(Unsupported)", "reference chk_add struct receipt");
    assert_eq!(v, "Err(Unsupported)", "vm chk_add struct receipt");

    let kernel_src = "fn f() -> int {\n    let a: int = @black_box(9223372036854775807)\n    let b: int = @black_box(1)\n    return @wrap_add(a, b)\n}\nfn main() -> int { return f() }\n";
    let p = golda::compile_to_sir_with_tier(kernel_src, OptTier::O0).expect("kernel compile");
    let mut fuel = 4_000_000usize;
    assert_eq!(
        evaluate(&p, "main", &[], &mut fuel),
        Ok(Value::Int(i64::MIN)),
        "reference @wrap_add kernel spec (MAX+1 wraps to MIN)"
    );
    let mut f2 = 4_000_000usize;
    let vv = PreparedProgram::new(&p)
        .expect("prepare kernel")
        .execute("main", &[], &mut f2, &mut Scratch::default());
    assert_eq!(vv, Ok(Value::Int(i64::MIN)), "vm @wrap_add kernel spec");
}
