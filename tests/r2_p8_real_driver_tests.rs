#![forbid(unsafe_code)]
//! R2 Phase B (Agent 4): P8 contour against the REAL core APIs
//! (storage/vector/byte_builder/arena #283, interner #287, arith
//! #278), replacing the slice-1 StubDriver placeholder. The Rust
//! reference model (tests/support/r2_p8_model.rs, from #279) stays
//! the oracle; parity is claimed only where a run below measured
//! it. Results per REQ-C1..C11 are in docs/GOLDA_R2_P8_CONTOUR.md
//! and the PR body; divergences are pinned factually here (core
//! behavior), with the expected-per-model verdict in comments --
//! src/ and selfhost/core are NOT touched in this slice.
//!
//! Legs (measured, probe-verified before pinning):
//! - native O0/O1/O2/O3: full differential traces below (agree/diverge).
//! - reference_eval / oracle_vm / vm-replay: NOT runnable for the
//!   storage/interner containers -- measured Err(Unsupported) at
//!   the first core forms (named per leg below: Assert StdCall in
//!   r2_require_state for vec/builder/arena; FieldAssign stmt for
//!   interner). The OwnedBuf lifecycle forms (empty_buf/alloc_buf/
//!   try_resize_buf/free_buf) and &mut-[int] slice parameters are
//!   exact since the buf-lifecycle slice
//!   (engine_buf_lifecycle_and_mut_slice_exact); struct VALUES are
//!   supported since the struct-return slice.
//! - arith receipts return structs: direct engine entry is exact
//!   since the struct-return slice (SRET materialization; full
//!   grid pins in tests/r2_arith_u64_tests.rs
//!   engine_receipt_pins); the scalar @wrap_* kernels are spec in
//!   both engines (Phase A / A2 flipped pins) and re-anchored here
//!   once.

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
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let ac: [u8; 2] = [u8(97), u8(99)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root0)
    println(a.error)
    println(a.id.index)
    let root1 = root_handle(&state).unwrap_or(fallback_handle())
    let a2 = intern(a.storage, &mut state, &ab, root1)
    println(a2.error)
    println(state[3])
    println(state[1])
    let root2 = root_handle(&state).unwrap_or(fallback_handle())
    let b = intern(a2.storage, &mut state, &ac, root2)
    println(b.error)
    println(b.id.index)
    println(state[1])
    let stale = intern(b.storage, &mut state, &ab, root2)
    println(stale.error)
    println(state[1])
    println(free_interner(stale.storage, &mut state))
}
"#;

// Interner part A2 (resolve/forge/foreign/oob on the #287 API);
// part A1 above carries init/dedup/stale-root. The resolve/view/free
// sequence is divided into resolve_view_trace so the native program stays
// below the O2/O3 memory-place budget without dropping the end-to-end pin.
// Owner chaining follows the core test idiom: fresh result bindings,
// .storage fields passed on (rebinding a consumed `storage` variable is
// E0201, measured).
const INTERNER_MAIN_A2: &str = r#"
import "interner.gld"
fn resolve_view_trace(storage: OwnedBuf, state: &mut [int], id: Id, at: int) -> int {
    let r = resolve_id(storage, state, id)
    println(r.error)
    let br = view_byte(r.storage, state, r.view, at)
    println(br.error)
    println(br.value)
    return free_interner(br.storage, state)
}
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root0)
    println(a.error)
    println(resolve_view_trace(a.storage, &mut state, a.id, 0))
}
"#;

// Interner part A2F (forged correct-revision handle, #287).
// A separate native program keeps resolve+forge below the O2/O3
// memory-place budget; the combined form measured E0901 at 127 objects.
const INTERNER_MAIN_A2F: &str = r#"
import "interner.gld"
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root0)
    println(a.error)
    let fh = StringHandle::{ owner_id: 7, revision: state[1], index: 0 }
    let r2 = resolve(a.storage, &mut state, fh)
    println(r2.error)
    let br2 = view_byte(r2.storage, &mut state, r2.view, 0)
    println(br2.error)
    println(br2.value)
    println(free_interner(br2.storage, &mut state))
}
"#;

// Interner part A2B (foreign/oob resolve codes, #287). A separate native
// program keeps the combined A2 form below the O2/O3 memory-place budget
// (measured E0901 at 127 objects on the #287 API). Setup replayed.
const INTERNER_MAIN_A2B: &str = r#"
import "interner.gld"
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root0)
    println(a.error)
    let foreign = Id::{ owner_id: 8, epoch: state[16], index: 0 }
    let r3 = resolve_id(a.storage, &mut state, foreign)
    println(r3.error)
    println(free_interner(r3.storage, &mut state))
}
"#;

// Interner part A2O (oob resolve code, #287). A separate native program
// keeps foreign+oob below the O2/O3 memory-place budget; the combined
// form hit the measured work limit. Setup replayed.
const INTERNER_MAIN_A2O: &str = r#"
import "interner.gld"
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root0)
    println(a.error)
    let oob = Id::{ owner_id: 7, epoch: state[16], index: 9 }
    let r4 = resolve_id(a.storage, &mut state, oob)
    println(r4.error)
    println(free_interner(r4.storage, &mut state))
}
"#;

// Interner part A3 (descriptor revalidation after structural
// mutation, #287): the old descriptor must fail closed after a
// new entry bumps the revision -- there is no raw slice to read a
// mutated byte through anymore. The resolve/view/free sequence is divided
// into a native helper to stay below the O2/O3 memory-place budget.
const INTERNER_MAIN_A3A: &str = r#"
import "interner.gld"
fn resolve_view_trace(storage: OwnedBuf, state: &mut [int], id: Id, at: int) -> int {
    let r = resolve_id(storage, state, id)
    println(r.error)
    let br = view_byte(r.storage, state, r.view, at)
    println(br.error)
    println(br.value)
    return free_interner(br.storage, state)
}
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root0)
    println(a.error)
    println(resolve_view_trace(a.storage, &mut state, a.id, 0))
}
"#;

// Interner part A3 (stale descriptor after structural mutation,
// #287): after a new entry bumps the revision, view_byte on the
// old descriptor fails closed (-116, value -1) -- there is no raw
// slice to read a mutated byte through anymore. A separate native program
// keeps the combined form below the O2/O3 memory-place budget; setup replayed.
const INTERNER_MAIN_A3: &str = r#"
import "interner.gld"
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let ac: [u8; 2] = [u8(97), u8(99)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root0)
    println(a.error)
    let view = StringView::{ owner_id: 7, revision: state[1], index: 0, offset: state[4], length: 2 }
    let root1 = root_handle(&state).unwrap_or(fallback_handle())
    let b = intern(a.storage, &mut state, &ac, root1)
    println(b.error)
    let br2 = view_byte(b.storage, &mut state, view, 0)
    println(br2.error)
    println(br2.value)
    println(free_interner(br2.storage, &mut state))
}
"#;

// Interner part A3C (fresh re-resolve after structural mutation):
// resolve_id mints a current descriptor again and reads fine.
const INTERNER_MAIN_A3C: &str = r#"
import "interner.gld"
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let ac: [u8; 2] = [u8(97), u8(99)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root0)
    println(a.error)
    let aid = a.id
    let root1 = root_handle(&state).unwrap_or(fallback_handle())
    let b = intern(a.storage, &mut state, &ac, root1)
    println(b.error)
    let r2 = resolve_id(b.storage, &mut state, aid)
    println(r2.error)
    println(r2.view.offset)
    println(r2.view.length)
    println(free_interner(r2.storage, &mut state))
}
"#;

// Interner part LIVE (init on a live state, #287): a second
// init_with_capacity on the same 17-word state is refused with
// -22 and leaves revision/count (and the live owner) untouched;
// the refused empty owner is consumed with free_buf. The resolve/view/free
// sequence is divided into a native helper for the O2/O3 budget.
const INTERNER_MAIN_LIVE: &str = r#"
import "interner.gld"
fn resolve_view_trace(storage: OwnedBuf, state: &mut [int], id: Id, at: int) -> int {
    let r = resolve_id(storage, state, id)
    println(r.error)
    let br = view_byte(r.storage, state, r.view, at)
    println(br.error)
    println(br.value)
    return free_interner(br.storage, state)
}
fn refused_init(state: &mut [int]) -> int {
    let r = init_with_capacity(state, 7, 16)
    let e = r.error
    free_buf(r.storage)
    return e
}
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root0)
    println(a.error)
    println(refused_init(&mut state))
    println(state[1])
    println(state[3])
    println(resolve_view_trace(a.storage, &mut state, a.id, 0))
}
"#;

// Interner part B (free -> reinit same owner id, #287): free
// retains the insertion revision, reinit bumps it, so the old root and old
// StringHandle go stale. The old Id carries its lifetime epoch and is also
// rejected; before a new entry, bounds deliberately precede epoch and B1
// remains -22. The driver body is divided into smaller native functions to
// avoid the O2/O3 memory-place budget; setup is replayed.
const INTERNER_MAIN_B1: &str = r#"
import "interner.gld"
fn b1_setup(state: &mut [int], input: &[u8]) -> InternResult {
    let initialized = init_with_capacity(state, 7, 16)
    println(initialized.error)
    let root = root_handle(state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, state, input, root)
    println(a.error)
    return a
}
fn b1_rotate(storage: OwnedBuf, state: &mut [int]) -> InitResult {
    let status = free_interner(storage, state)
    println(status)
    let reinitialized = init_with_capacity(state, 7, 16)
    println(reinitialized.error)
    return reinitialized
}
fn b1_stale_resolve(storage: OwnedBuf, state: &mut [int], id: Id, old_root: StringHandle, input: &[u8]) -> int {
    let stale = intern(storage, state, input, old_root)
    println(stale.error)
    let r = resolve_id(stale.storage, state, id)
    println(r.error)
    return free_interner(r.storage, state)
}
fn main() {
    let mut state: [int; 17] = [0; 17]
    let ab: [u8; 2] = [u8(97), u8(98)]
    let a = b1_setup(&mut state, &ab)
    let aid = a.id
    let old_root = root_handle(&state).unwrap_or(fallback_handle())
    let reinitialized = b1_rotate(a.storage, &mut state)
    println(state[1])
    println(b1_stale_resolve(reinitialized.storage, &mut state, aid, old_root, &ab))
}
"#;

// Interner part B2a (old Id against the new epoch, #287): after
// free+reinit and a fresh entry at index 0, the old Id's epoch is stale.
// Resolution returns -116 and a fallback view (length -1), closing the ABA.
// The driver is divided into setup/rotation/resolve functions for O2/O3.
const INTERNER_MAIN_B2A: &str = r#"
import "interner.gld"
fn b2a_setup(state: &mut [int], input: &[u8]) -> InternResult {
    let initialized = init_with_capacity(state, 7, 16)
    println(initialized.error)
    let root = root_handle(state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, state, input, root)
    println(a.error)
    return a
}
fn b2a_rotate_insert(storage: OwnedBuf, state: &mut [int], input: &[u8]) -> InternResult {
    let status = free_interner(storage, state)
    println(status)
    let reinitialized = init_with_capacity(state, 7, 16)
    println(reinitialized.error)
    let root = root_handle(state).unwrap_or(fallback_handle())
    let b = intern(reinitialized.storage, state, input, root)
    println(b.error)
    return b
}
fn b2a_resolve_and_free(storage: OwnedBuf, state: &mut [int], id: Id) -> int {
    let r = resolve_id(storage, state, id)
    println(r.error)
    println(r.view.length)
    return free_interner(r.storage, state)
}
fn main() {
    let mut state: [int; 17] = [0; 17]
    let ab: [u8; 2] = [u8(97), u8(98)]
    let xy: [u8; 3] = [u8(120), u8(121), u8(122)]
    let a = b2a_setup(&mut state, &ab)
    let aid = a.id
    let b2 = b2a_rotate_insert(a.storage, &mut state, &xy)
    println(b2a_resolve_and_free(b2.storage, &mut state, aid))
}
"#;

// Interner part B2b (old StringHandle against the new epoch,
// #287): the revision-carrying handle goes stale after
// free+reinit+entry. Setup/rotation/resolve are divided into native
// functions to stay below the O2/O3 memory-place budget.
const INTERNER_MAIN_B2B: &str = r#"
import "interner.gld"
fn b2b_setup(state: &mut [int], input: &[u8]) -> InternResult {
    let initialized = init_with_capacity(state, 7, 16)
    println(initialized.error)
    let root = root_handle(state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, state, input, root)
    println(a.error)
    return a
}
fn b2b_rotate_insert(storage: OwnedBuf, state: &mut [int], input: &[u8]) -> InternResult {
    let status = free_interner(storage, state)
    println(status)
    let reinitialized = init_with_capacity(state, 7, 16)
    println(reinitialized.error)
    let root = root_handle(state).unwrap_or(fallback_handle())
    let b = intern(reinitialized.storage, state, input, root)
    println(b.error)
    return b
}
fn b2b_resolve_and_free(storage: OwnedBuf, state: &mut [int], handle: StringHandle) -> int {
    let r = resolve(storage, state, handle)
    println(r.error)
    return free_interner(r.storage, state)
}
fn main() {
    let mut state: [int; 17] = [0; 17]
    let ab: [u8; 2] = [u8(97), u8(98)]
    let xy: [u8; 2] = [u8(120), u8(121)]
    let a = b2b_setup(&mut state, &ab)
    let old_handle = handle_for_id(&state, a.id).unwrap_or(fallback_handle())
    let b2 = b2b_rotate_insert(a.storage, &mut state, &xy)
    println(b2b_resolve_and_free(b2.storage, &mut state, old_handle))
}
"#;

// Interner part C (revision overflow, #287): at revision MAX a new
// entry fails with -75 before any write; count/used/revision are
// unchanged and the owner stays usable (free returns 0).
const INTERNER_MAIN_C: &str = r#"
import "interner.gld"
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let one: [u8; 1] = [u8(65)]
    let two: [u8; 1] = [u8(66)]
    let root0 = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &one, root0)
    println(a.error)
    println(state[3])
    println(state[2])
    state[1] = 9223372036854775807
    let root1 = root_handle(&state).unwrap_or(fallback_handle())
    let f = intern(a.storage, &mut state, &two, root1)
    println(f.error)
    println(state[3])
    println(state[2])
    println(state[1])
    println(free_interner(f.storage, &mut state))
}
"#;

// Interner epoch overflow: a live reinitialization at epoch MAX returns
// -75 before changing metadata. The refused empty owner is consumed, and
// the original owner remains live and freeable.
const INTERNER_MAIN_EPOCH_OVERFLOW: &str = r#"
import "interner.gld"
fn refused_epoch_init(state: &mut [int]) -> int {
    let refused = init_with_capacity(state, 7, 16)
    let error = refused.error
    free_buf(refused.storage)
    return error
}
fn main() {
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    println(initialized.error)
    let one: [u8; 1] = [u8(65)]
    let root = root_handle(&state).unwrap_or(fallback_handle())
    let inserted = intern(initialized.storage, &mut state, &one, root)
    println(inserted.error)
    state[1] = 9223372036854775807
    state[16] = 9223372036854775807
    println(refused_epoch_init(&mut state))
    println(state[7])
    println(state[14])
    println(state[16])
    println(state[1])
    println(state[2])
    println(state[3])
    println(free_interner(inserted.storage, &mut state))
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
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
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
        // entry bumps revision -> old root stale -116 (C11 agree,
        // #287 result API); dedup keeps revision/count (agree).
        let got = native_trace(&stage, "interner_main", INTERNER_MAIN, tier);
        let want = strings(&[
            "0", // init_with_capacity ok
            "0", // intern ab ok
            "0", // aid.index
            "0", // intern ab again ok (dedup)
            "1", // count still 1
            "1", // revision still 1 (dedup does not bump)
            "0", // intern ac ok (new entry)
            "1", // bid.index
            "2", // revision bumped by new entry
            "-116", // intern with pre-bump root: stale revision
            "2", // revision unchanged by failed intern
            "0", // free_interner rc
        ]);
        assert_eq!(got, want, "interner_main {tier:?}");
        let got = native_trace(&stage, "interner_main_a2", INTERNER_MAIN_A2, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay)
            "0", // resolve_id ok
            "0", "97", // view_byte: 'a' stable across growth
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_a2 {tier:?}");
        let got = native_trace(&stage, "interner_main_a2f", INTERNER_MAIN_A2F, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay)
            "0", // forged correct-revision resolve ok
            "0", "97", // forged handle reads (C5: public struct fields)
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_a2f {tier:?}");
        let got = native_trace(&stage, "interner_main_a2b", INTERNER_MAIN_A2B, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay)
            "-18", // foreign owner Id: explicit foreign code
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_a2b {tier:?}");
        let got = native_trace(&stage, "interner_main_a2o", INTERNER_MAIN_A2O, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay)
            "-22", // oob index Id: bounds code
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_a2o {tier:?}");
        // Descriptor after structural mutation (#287): no raw
        // slice exists; the stale descriptor fails closed (-116)
        // instead of observing a mutated byte. Re-resolving via
        // the stable Id mints a current descriptor again (agree).
        let got = native_trace(&stage, "interner_main_a3a", INTERNER_MAIN_A3A, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay)
            "0", // resolve_id ok
            "0", "97", // view_byte before mutation: 'a'
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_a3a {tier:?}");
        let got = native_trace(&stage, "interner_main_a3", INTERNER_MAIN_A3, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay; descriptor fields mirror resolve_id output)
            "0", // intern ac ok (structural append, revision bump)
            "-116", "-1", // pre-mutation descriptor view_byte: STALE, no byte
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_a3 {tier:?}");
        let got = native_trace(&stage, "interner_main_a3c", INTERNER_MAIN_A3C, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay)
            "0", // intern ac ok (structural append)
            "0", // resolve_id again ok (fresh descriptor minted)
            "8", // descriptor offset (first record payload)
            "2", // descriptor length
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_a3c {tier:?}");
        // Init on LIVE state (#287): refused -22, revision/count
        // unchanged, original owner still resolves (agree C8).
        let got = native_trace(&stage, "interner_main_live", INTERNER_MAIN_LIVE, tier);
        let want = strings(&[
            "0", // init ok
            "0", // intern ab ok
            "-22", // second init_with_capacity on LIVE state: refused
            "1", // revision unchanged
            "1", // count unchanged
            "0", // resolve_id still ok on the original owner
            "0", "97", // view_byte still reads 'a'
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_live {tier:?}");
        // Free -> reinit same owner id (#287): reinit bumps the
        // retained insertion revision, so old root and old StringHandle go
        // stale (-116: agree C1/C2 for handles). The old Id carries its
        // lifetime epoch. Before any new entry, owner then bounds precede
        // epoch validation, so B1 remains -22 (count=0); after a fresh
        // index-0 entry, B2A below returns -116 and the ABA is closed.
        let got = native_trace(&stage, "interner_main_b1", INTERNER_MAIN_B1, tier);
        let want = strings(&[
            "0", // init
            "0", // intern ab ok
            "0", // free_interner rc
            "0", // reinit same owner id ok
            "2", // revision after reinit (free retained 1, init bumped)
            "-116", // old root intern: STALE (agree #287)
            "-22", // old Id resolve before new entry: count=0 bounds
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_b1 {tier:?}");
        // B2A is divided into setup/rotation/resolve functions so every
        // native tier stays below the memory-place budget. The old Id is
        // rejected after the fresh index-0 entry; the ABA is closed.
        let got = native_trace(&stage, "interner_main_b2a", INTERNER_MAIN_B2A, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay, length 2)
            "0", // free rc
            "0", // reinit same owner id ok
            "0", // intern xy ok (new epoch, length 3)
            "-116", // old Id epoch is stale after free/reinit: ABA closed
            "-1", // fallback view length; no new record is exposed
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_b2a {tier:?}");
        let got = native_trace(&stage, "interner_main_b2b", INTERNER_MAIN_B2B, tier);
        let want = strings(&[
            "0", // init (setup replay)
            "0", // intern ab ok (setup replay)
            "0", // free rc (setup replay)
            "0", // reinit same owner id ok (setup replay)
            "0", // intern xy ok (new epoch)
            "-116", // old StringHandle resolve: STALE (agree #287)
            "0", // free rc
        ]);
        assert_eq!(got, want, "interner_main_b2b {tier:?}");
        // Revision overflow (#287): -75 before any write; count,
        // used and revision unchanged (agree C10).
        let got = native_trace(&stage, "interner_main_c", INTERNER_MAIN_C, tier);
        let want = strings(&[
            "0", // init
            "0", // intern one ok
            "1", // count
            "9", // used bytes (8 header + 1 payload)
            "-75", // intern at revision MAX: overflow, no write
            "1", // count unchanged
            "9", // used unchanged
            "9223372036854775807", // revision unchanged (MAX)
            "0", // free rc (owner still usable)
        ]);
        assert_eq!(got, want, "interner_main_c {tier:?}");
        // Epoch overflow (#slice-6): checked reinitialization returns -75
        // before metadata writes; both lifecycles and the original owner
        // remain intact and freeable.
        let got = native_trace(&stage, "interner_main_epoch_overflow", INTERNER_MAIN_EPOCH_OVERFLOW, tier);
        let want = strings(&[
            "0", // init
            "0", // intern one ok
            "-75", // epoch overflow before the LIVE refusal
            "1", // interner lifecycle remains LIVE
            "1", // builder lifecycle remains LIVE
            "9223372036854775807", // epoch unchanged
            "9223372036854775807", // revision unchanged
            "9", // used bytes unchanged
            "1", // entry count unchanged
            "0", // original owner remains freeable
        ]);
        assert_eq!(got, want, "interner_main_epoch_overflow {tier:?}");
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
/// in engine_legs_not_runnable_measured below.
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
/// Unsupported). First unsupported forms per leg (bisect-pinned
/// below): StdCall Assert in r2_require_state (storage.gld) for
/// vec/builder/arena; SirStmt FieldAssign in the interner main
/// (unwrap_or lowering). The lifecycle/slice/struct-literal forms
/// themselves are exact since their slices. Native traces above
/// are the differential legs for these containers.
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
    // First unsupported form here: StdCall Assert in r2_require_state
    // (storage.gld), the first statement r2_init_storage executes.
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
    let mut state: [int; 17] = [0; 17]
    let initialized = init_with_capacity(&mut state, 7, 16)
    let ab: [u8; 2] = [u8(97), u8(98)]
    let root = root_handle(&state).unwrap_or(fallback_handle())
    let a = intern(initialized.storage, &mut state, &ab, root)
    let r = resolve_id(a.storage, &mut state, a.id)
    let br = view_byte(r.storage, &mut state, r.view, 0)
    let v = br.value + br.error + a.error + initialized.error
    let rc = free_interner(br.storage, &mut state)
    return v + rc
}
"#,
        &["storage.gld", "byte_builder.gld", "interner.gld"],
    );
    // First unsupported form here: SirStmt FieldAssign in main
    // (unwrap_or lowering). init_with_capacity/root_handle/
    // fallback_handle execute exact on all engines before it.
    let (r, v, _) = engine_main_outcomes(&interner);
    assert_eq!(r, "Err(Unsupported)", "reference interner");
    assert_eq!(v, "Err(Unsupported)", "vm interner");

    // Bisect forms: exact since the buf-lifecycle slice (values are
    // the native-measured outcomes; memory_oracle agrees on the &mut
    // form and rejects EmptyBuf outright).
    let forms: Vec<(&str, &str, i64)> = vec![
        (
            "empty_buf lifecycle",
            "fn main() -> int {\n    let b = empty_buf()\n    let n = buf_len(b)\n    free_buf(b)\n    return n\n}\n",
            0,
        ),
        (
            "&mut slice param",
            "fn bump(s: &mut [int]) -> int {\n    s[0] = s[0] + 1\n    return s[0]\n}\nfn main() -> int {\n    let mut state: [int; 8] = [0; 8]\n    return bump(&mut state)\n}\n",
            1,
        ),
    ];
    for (label, src, want) in forms {
        let p = golda::compile_to_sir_with_tier(src, OptTier::O0).expect("form compile");
        let mut fuel = 4_000_000usize;
        assert_eq!(
            evaluate(&p, "main", &[], &mut fuel),
            Ok(Value::Int(want)),
            "reference form {label}"
        );
        let vm = PreparedProgram::new(&p).expect("prepare form");
        let mut f2 = 4_000_000usize;
        assert_eq!(vm.execute("main", &[], &mut f2, &mut Scratch::default()), Ok(Value::Int(want)), "vm form {label}");
        let replay_vm = PreparedProgram::from_bytes(&vm.to_bytes()).expect("replay form");
        let mut f3 = 4_000_000usize;
        assert_eq!(replay_vm.execute("main", &[], &mut f3, &mut Scratch::default()), Ok(Value::Int(want)), "replay form {label}");
    }

    // Struct literal+field: exact since the struct-return slice
    // (SretBorrow/SretStore/StructLit/FieldLoad support in both engines;
    // replay covered by the same ops + Ty::Struct/Sret tags).
    {
        let src = "struct H { owner: int, revision: int, index: int }\nfn main() -> int {\n    let h = H::{ owner: 5, revision: 6, index: 7 }\n    return h.owner * 100 + h.revision * 10 + h.index\n}\n";
        let p = golda::compile_to_sir_with_tier(src, OptTier::O0).expect("form compile");
        let mut fuel = 4_000_000usize;
        assert_eq!(evaluate(&p, "main", &[], &mut fuel), Ok(Value::Int(567)), "reference form struct literal+field");
        let vm = PreparedProgram::new(&p).expect("prepare form");
        let mut f2 = 4_000_000usize;
        assert_eq!(vm.execute("main", &[], &mut f2, &mut Scratch::default()), Ok(Value::Int(567)), "vm form struct literal+field");
        let replay_vm = PreparedProgram::from_bytes(&vm.to_bytes()).expect("replay form");
        let mut f3 = 4_000_000usize;
        assert_eq!(replay_vm.execute("main", &[], &mut f3, &mut Scratch::default()), Ok(Value::Int(567)), "replay form struct literal+field");
    }

    // Arith: direct struct-receipt entry is exact in both engines since
    // the struct-return slice (chk_add(2, 3) -> ok=true, value=5); the
    // scalar @wrap kernel remains spec in both (anchor re-pin).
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
    assert_eq!(r, "Ok(Int(5))", "reference chk_add struct receipt");
    assert_eq!(v, "Ok(Int(5))", "vm chk_add struct receipt");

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

/// Buf-lifecycle slice (Agent 4): OwnedBuf lifecycle forms and
/// &mut-[int] slice parameters are exact on reference_eval /
/// oracle_vm / replay. Expected values are the native-measured
/// outcomes (memory_oracle agrees on the &mut forms and is itself
/// Unsupported on EmptyBuf/TryResizeBuf: its intrinsic dispatch
/// has no arms for them). Remaining named gaps are pinned at the
/// end with their causes.
#[test]
fn engine_buf_lifecycle_and_mut_slice_exact() {
    let cases: &[(&str, &str, i64)] = &[
        ("E1 alloc_buf(1) control", "fn probe() -> int {\n    let b = alloc_buf(1)\n    let n = buf_len(b)\n    free_buf(b)\n    return n\n}\n", 1),
        ("E2 empty_buf lifecycle", "fn probe() -> int {\n    let b = empty_buf()\n    let n = buf_len(b)\n    free_buf(b)\n    return n\n}\n", 0),
        ("E3 empty -> resize(3)", "fn probe() -> int {\n    let mut st: [int; 1] = [0]\n    let b = empty_buf()\n    let nb = try_resize_buf(b, 3, &mut st)\n    let n = buf_len(nb)\n    buf_write(nb, 2, 7)\n    let v = buf_read(nb, 2, -1)\n    free_buf(nb)\n    return st[0] * 10000 + n * 100 + v\n}\n", 307),
        ("E4 alloc(3) -> resize(8)", "fn probe() -> int {\n    let mut st: [int; 1] = [0]\n    let b = alloc_buf(3)\n    buf_write(b, 0, 11)\n    buf_write(b, 1, 12)\n    let nb = try_resize_buf(b, 8, &mut st)\n    let n = buf_len(nb)\n    let w0 = buf_read(nb, 0, -1)\n    let w1 = buf_read(nb, 1, -1)\n    let w7 = buf_read(nb, 7, -1)\n    free_buf(nb)\n    return n * 100000 + w0 * 1000 + w1 * 10 + w7 + st[0] * 10000000\n}\n", 811120),
        ("E4neg resize(-1)", "fn probe() -> int {\n    let mut st: [int; 1] = [0]\n    let b = alloc_buf(3)\n    buf_write(b, 0, 11)\n    let nb = try_resize_buf(b, -1, &mut st)\n    let n = buf_len(nb)\n    let w0 = buf_read(nb, 0, -1)\n    free_buf(nb)\n    return n * 100 + w0 + (st[0] + 100) * 10000\n}\n", 780311),
        ("E4z resize(0)", "fn probe() -> int {\n    let mut st: [int; 1] = [0]\n    let b = alloc_buf(3)\n    buf_write(b, 0, 11)\n    let nb = try_resize_buf(b, 0, &mut st)\n    let n = buf_len(nb)\n    free_buf(nb)\n    return n * 100 + (st[0] + 100) * 10000\n}\n", 780300),
        ("E5 resize overflow", "fn probe() -> int {\n    let mut st: [int; 1] = [0]\n    let b = alloc_buf(2)\n    buf_write(b, 0, 5)\n    let nb = try_resize_buf(b, 4611686018427387904, &mut st)\n    let n = buf_len(nb)\n    let w0 = buf_read(nb, 0, -1)\n    free_buf(nb)\n    return n * 100 + w0 + (st[0] + 100) * 10000\n}\n", 250205),
        ("E6 resize shrink 8->3", "fn probe() -> int {\n    let mut st: [int; 1] = [0]\n    let b = alloc_buf(8)\n    buf_write(b, 0, 11)\n    buf_write(b, 2, 13)\n    buf_write(b, 7, 17)\n    let nb = try_resize_buf(b, 3, &mut st)\n    let n = buf_len(nb)\n    let w0 = buf_read(nb, 0, -1)\n    let w2 = buf_read(nb, 2, -1)\n    free_buf(nb)\n    return n * 10000 + w0 * 100 + w2 * 10 + st[0]\n}\n", 31230),
        ("S1 &mut param read", "fn rd(s: &mut [int]) -> int { return s[0] + s[1] }\nfn probe() -> int {\n    let mut a: [int; 2] = [3, 4]\n    return rd(&mut a)\n}\n", 7),
        ("S2 &mut param write", "fn wr(s: &mut [int]) -> int { s[0] = 9; return s[0] }\nfn probe() -> int {\n    let mut a: [int; 2] = [3, 4]\n    let r = wr(&mut a)\n    return r * 10 + a[0]\n}\n", 99),
        ("S3 &mut param nested", "fn inner(s: &mut [int]) -> int { s[1] = s[1] + 1; return s[1] }\nfn outer(s: &mut [int]) -> int { return inner(s) }\nfn probe() -> int {\n    let mut a: [int; 2] = [3, 4]\n    let r = outer(&mut a)\n    return r * 10 + a[1]\n}\n", 55),
    ];
    for (label, body, want) in cases {
        let src = format!("{body}fn main() {{ println(probe()) }}\n");
        let p = golda::compile_to_sir_with_tier(&src, OptTier::O0)
            .unwrap_or_else(|e| panic!("{label} compile: {}", e.replace('\u{1b}', "")));
        let mut fuel = 4_000_000usize;
        assert_eq!(evaluate(&p, "probe", &[], &mut fuel), Ok(Value::Int(*want)), "reference {label}");
        let vm = PreparedProgram::new(&p).expect("prepare form");
        let mut f2 = 4_000_000usize;
        assert_eq!(vm.execute("probe", &[], &mut f2, &mut Scratch::default()), Ok(Value::Int(*want)), "vm {label}");
        let replay_vm = PreparedProgram::from_bytes(&vm.to_bytes()).expect("replay form");
        let mut f3 = 4_000_000usize;
        assert_eq!(replay_vm.execute("probe", &[], &mut f3, &mut Scratch::default()), Ok(Value::Int(*want)), "replay {label}");
    }

    // Ordinal parity: empty_buf consumes a zero-word heap ordinal in
    // both engines (allocations emit no observation; memory_oracle
    // rejects EmptyBuf outright so no cross-engine sequence exists
    // to match). The observable HeapWrite stream must agree exactly.
    {
        let src = "fn probe() -> int {\n    let e = empty_buf()\n    let b = alloc_buf(2)\n    buf_write(b, 0, 5)\n    free_buf(b)\n    free_buf(e)\n    return 0\n}\nfn main() { println(probe()) }\n";
        let p = golda::compile_to_sir_with_tier(src, OptTier::O0).expect("ordinal compile");
        let mut fuel = 4_000_000usize;
        let rec_ref = golda::reference_eval::evaluate_observed(&p, "probe", &[], &mut fuel);
        let vm = PreparedProgram::new(&p).expect("prepare ordinal");
        let mut f2 = 4_000_000usize;
        let (out_vm, obs_vm) = vm.execute_observed("probe", &[], &mut f2, &mut Scratch::default());
        assert_eq!(rec_ref.outcome, Ok(Value::Int(0)), "ordinal ref outcome");
        assert_eq!(out_vm, rec_ref.outcome, "ordinal vm outcome parity");
        assert_eq!(obs_vm, rec_ref.observations, "ordinal observation parity");
        assert!(!rec_ref.observations.is_empty(), "expected a HeapWrite observation");
    }

    // Remaining named gaps (measured Unsupported on all three engines):
    // - Assert StdCall: no engine arm. memory_oracle models
    //   true->Void, false->Invalid("assertion failed"); native false
    //   aborts. The engine error class for a failed assert is a
    //   separate slice's decision -- pinned Unsupported, not modeled.
    //   First unsupported form on the vec/builder/arena legs
    //   (r2_require_state, storage.gld, first statement there).
    // - FieldAssign stmt: no statements()/Builder arm. First
    //   unsupported form on the interner leg (main unwrap_or lowering;
    //   init/root_handle/fallback_handle execute exact before it).
    let gaps: &[(&str, &str)] = &[
        ("assert", "fn probe() -> int {\n    assert(1 == 1)\n    return 7\n}\n"),
        ("field assign", "struct H { a: int, b: int }\nfn probe() -> int {\n    let mut h = H::{a: 1, b: 2}\n    h.a = 5\n    return h.a * 10 + h.b\n}\n"),
    ];
    for (label, body) in gaps {
        let src = format!("{body}fn main() {{ println(probe()) }}\n");
        let p = golda::compile_to_sir_with_tier(&src, OptTier::O0)
            .unwrap_or_else(|e| panic!("gap {label} compile: {}", e.replace('\u{1b}', "")));
        let mut fuel = 4_000_000usize;
        assert_eq!(evaluate(&p, "probe", &[], &mut fuel), Err(EvalError::Unsupported), "reference gap {label}");
        let vm = PreparedProgram::new(&p).expect("gap vm");
        let mut f2 = 4_000_000usize;
        assert_eq!(vm.execute("probe", &[], &mut f2, &mut Scratch::default()), Err(EvalError::Unsupported), "vm gap {label}");
        let replay_vm = PreparedProgram::from_bytes(&vm.to_bytes()).expect("gap replay");
        let mut f3 = 4_000_000usize;
        assert_eq!(replay_vm.execute("probe", &[], &mut f3, &mut Scratch::default()), Err(EvalError::Unsupported), "replay gap {label}");
    }
}
