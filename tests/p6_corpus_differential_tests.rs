//! P6 corpus differential (integration packet, phase 2): deterministic
//! tree-oracle vs bytecode-VM comparison over generated case classes
//! (plan §7.3: 0, ±1, min/max, refinement boundaries, shifts
//! 0/width-1/width/negative under the fixed masking semantics
//! `wrapping_shl/shr(b & 63)`, empty/singleton arrays, boundary indices,
//! alias/overlap heap writes), plus a native O0/O3 leg where the program
//! is executable through the existing compile-and-run helper pattern.
//!
//! Every case compares the FULL ExecutionRecord (outcome, observation
//! stream, fuel_used). A mismatch fails with the minimal repro in the
//! assertion message (program tag, case index, args, both records).
//! Generation is deterministic: fixed class pools + a fixed-seed LCG;
//! no HashMap iteration anywhere.
#![forbid(unsafe_code)]

use golda::ast::{BinOp, Interval, OptTier, SirExpr, SirStmt, TargetOs, Type};
use golda::cpu::CpuFeatures;
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{self, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

const FUEL: usize = 1_000_000;
static CASES: AtomicUsize = AtomicUsize::new(0);
static NATIVE_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Fixed-seed LCG (Knuth MMIX constants). Deterministic across runs.
struct Lcg(u64);
impl Lcg {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 11
    }
    fn pick(&mut self, pool: &[i64]) -> i64 { pool[(self.next_u64() as usize) % pool.len()] }
    fn any_i64(&mut self) -> i64 { self.next_u64() as i64 }
}

/// §7.3 int classes: 0, ±1, small, powers/thresholds, refinement-edge
/// magnitudes, i32/i64 extremes.
const INT_POOL: &[i64] = &[
    0, 1, -1, 2, -2, 3, -3, 7, -7, 31, 32, 63, 64, 65, -63, -64, -65,
    100, -100, 127, 128, -128, 255, 256, 1000, -1000, 32767, 65535,
    1_000_003, i32::MAX as i64, i32::MIN as i64,
    i64::MAX, i64::MIN, i64::MAX - 1, i64::MIN + 1,
    1234567890123456789, -987654321,
];
/// Shift classes under fixed masking semantics (0, width-1=63, width=64,
/// beyond, negatives).
const SHIFT_POOL: &[i64] = &[0, 1, 2, 31, 32, 63, 64, 65, -1, -2, -63, -64, 100, -100];

fn sir(src: &str) -> golda::ast::CompiledProgram {
    golda::compile_to_sir_with_tier(src, OptTier::O0).unwrap()
}

fn arr4(vals: [i64; 4]) -> Value {
    Value::Array(vals.iter().map(|v| Value::Int(*v)).collect())
}

/// One differential case. Panics with minimal repro on mismatch.
fn case(p: &golda::ast::CompiledProgram, vm: &PreparedProgram, scratch: &mut Scratch,
        name: &str, args: &[Value], tag: &str, idx: usize) {
    let tree = reference_eval::evaluate_observed(p, name, args, &mut { FUEL });
    let replay = vm.replay_record(name, args, FUEL, scratch);
    assert_eq!(tree, replay,
        "corpus mismatch [{tag} case {idx}] {name}({args:?})\ntree={tree:?}\nvm  ={replay:?}");
    CASES.fetch_add(1, Ordering::Relaxed);
}

fn run_program(src: &str, tag: &str, argsets: Vec<Vec<Value>>) {
    let p = sir(src);
    let vm = PreparedProgram::new(&p).unwrap();
    let mut scratch = Scratch::default();
    for (i, args) in argsets.iter().enumerate() {
        case(&p, &vm, &mut scratch, "f", args, tag, i);
    }
}

#[test]
fn p6_corpus_tree_vm_differential() {
    // --- arithmetic: full pool cross-product + LCG full-range draws ---
    let mut sets: Vec<Vec<Value>> = Vec::new();
    for &a in INT_POOL { for &b in INT_POOL { sets.push(vec![Value::Int(a), Value::Int(b)]); } }
    let mut lcg = Lcg(0xC0FFEE);
    for _ in 0..200 { sets.push(vec![Value::Int(lcg.any_i64()), Value::Int(lcg.pick(INT_POOL))]); }
    run_program(
        "fn f(a: int, b: int) -> int { return a * 3 + b * 5 - (a - b) }\nfn main() -> int { return f(0, 0) }",
        "arith", sets);

    // --- shifts: masking semantics (b & 63), incl. negative/oversized ---
    let mut sets: Vec<Vec<Value>> = Vec::new();
    for &a in INT_POOL { for &s in SHIFT_POOL { sets.push(vec![Value::Int(a), Value::Int(s)]); } }
    run_program(
        "fn f(a: int, s: int) -> int { return (a << s) ^ (a >> s) }\nfn main() -> int { return f(0, 0) }",
        "shifts", sets);

    // --- div/mod: SafeDiv total; Rem traps on 0 / MIN%-1 (both engines
    //     must agree on the Err record, incl. any prior observations) ---
    let mut sets: Vec<Vec<Value>> = Vec::new();
    for &a in INT_POOL {
        for &b in &[0i64, 1, -1, 2, -2, 7, 997, 1000, 1001, -1000] {
            sets.push(vec![Value::Int(a), Value::Int(b)]);
        }
    }
    run_program(
        "fn f(a: int, b: int[1..1000]) -> int { let q = a /? b\nlet r = a % b\nreturn q * 1000003 + r }\nfn main() -> int { return f(0, 1) }",
        "divmod", sets);

    // --- comparisons / branch classes ---
    let mut sets: Vec<Vec<Value>> = Vec::new();
    for &a in &INT_POOL[..20] { for &b in &INT_POOL[..20] { sets.push(vec![Value::Int(a), Value::Int(b)]); } }
    run_program(
        "fn f(a: int, b: int) -> int { if a < b { return 1 } if a == b { return 2 } return 3 }\nfn main() -> int { return f(0, 0) }",
        "cmp", sets);

    // --- guarded array reads: boundary indices, empty/singleton arrays ---
    let arrays4 = [
        arr4([10, 20, 30, 40]), arr4([0, 0, 0, 0]),
        arr4([-1, -2, -3, -4]), arr4([i64::MAX, i64::MIN, 1, -1]),
    ];
    let mut sets: Vec<Vec<Value>> = Vec::new();
    for av in &arrays4 {
        for &i in &[-2i64, -1, 0, 1, 2, 3, 4, 5, 100] { sets.push(vec![Value::Int(i), av.clone()]); }
    }
    run_program(
        "fn f(i: int, arr: [int; 4]) -> int { if i >= 0 && i < 4 { return arr[i] * 2 + 1 } return -777 }\nfn main() -> int { return f(0, [0, 0, 0, 0]) }",
        "arr_guard", sets);
    {   // Empty-array class: the frontend rejects [int; 0] (E0107), so the
        // len-0 shape is produced by mutating the compiled singleton
        // program (type len 1 -> 0, guard bound 1 -> 0, slot qwords 1 -> 0).
        let mut p = sir(
            "fn f(i: int, arr: [int; 1]) -> int { if i >= 0 && i < 1 { return arr[i] * 2 + 1 } return -777 }\nfn main() -> int { return f(0, [9]) }");
        for f in &mut p.funcs {
            for l in &mut f.locals {
                if let Type::Array(_, n) = &mut l.ty { if *n == 1 { *n = 0; l.qword_count = 0; } }
            }
            fn shrink(stmts: &mut [SirStmt]) {
                for st in stmts.iter_mut() {
                    match st {
                        SirStmt::If { cond, then_body, else_body } => {
                            if let SirExpr::Binary { op: BinOp::Lt, rhs, .. } = cond {
                                if let SirExpr::Int(1) = &**rhs { **rhs = SirExpr::Int(0); }
                            }
                            shrink(then_body); shrink(else_body);
                        }
                        _ => {}
                    }
                }
            }
            shrink(&mut f.body);
        }
        let vm = PreparedProgram::new(&p).unwrap();
        let mut scratch = Scratch::default();
        for (i, &x) in [0i64, -1, 5].iter().enumerate() {
            case(&p, &vm, &mut scratch, "f", &[Value::Int(x), Value::Array(vec![])], "arr_empty", i);
        }
    }
    run_program(
        "fn f(i: int, arr: [int; 1]) -> int { if i >= 0 && i < 1 { return arr[i] * 2 + 1 } return -777 }\nfn main() -> int { return f(0, [9]) }",
        "arr_singleton", vec![
            vec![Value::Int(0), Value::Array(vec![Value::Int(41)])],
            vec![Value::Int(1), Value::Array(vec![Value::Int(41)])],
            vec![Value::Int(-1), Value::Array(vec![Value::Int(41)])],
        ]);

    // --- direct array reads: OOB indices must agree on the Err record ---
    let mut sets: Vec<Vec<Value>> = Vec::new();
    for av in &arrays4 {
        for i in -3i64..=8 { sets.push(vec![Value::Int(i), av.clone()]); }
    }
    run_program(
        "fn f(i: int[0..3], arr: [int; 4]) -> int { return arr[i] + arr[0] }\nfn main() -> int { return f(0, [0, 0, 0, 0]) }",
        "arr_direct", sets);

    // --- loop array writes: observation streams over param-bounded loops ---
    let sets: Vec<Vec<Value>> = [-2i64, -1, 0, 1, 2, 3, 7, 8, 9, 10, 100]
        .iter().map(|&n| vec![Value::Int(n)]).collect();
    run_program(
        "fn f(n: int) -> int { let mut a: [int; 8] = [0; 8]\nfor i in 0..n { if i < 8 { a[i] = i * 7 - 3 } }\nlet mut s = 0\nfor i in 0..8 { s = s + a[i] }\nreturn s }\nfn main() -> int { return f(0) }",
        "arr_loop", sets);

    // --- heap: alias/overlap writes, fallback reads, OOB errors ---
    let mut sets: Vec<Vec<Value>> = Vec::new();
    for &a in &INT_POOL[..21] {
        for &n in &[-1i64, 0, 1, 2, 3, 4, 100] { sets.push(vec![Value::Int(a), Value::Int(n)]); }
    }
    run_program(
        "fn f(a: int, n: int) -> int { let b = alloc_buf(3)\nbuf_write(b, 0, a)\nbuf_write(b, n, a + 1)\nlet r = buf_read(b, n, -55)\nfree_buf(b)\nreturn r }\nfn main() -> int { return f(0, 0) }",
        "heap", sets);

    // --- hand-built Switch (source form does not exist; p6 pattern) ---
    {
        let mut p = sir("pure fn f(x: int) -> int { return x }\nfn main() -> int { return f(0) }");
        p.funcs[0].body = vec![SirStmt::Switch {
            scrut: SirExpr::Var(0),
            cases: vec![
                (vec![1, 2], vec![SirStmt::Return(Some(SirExpr::Int(10)))]),
                (vec![3], vec![SirStmt::Return(Some(SirExpr::Int(30)))]),
            ],
            default_body: vec![SirStmt::Return(Some(SirExpr::Int(-7)))],
        }];
        let vm = PreparedProgram::new(&p).unwrap();
        let mut scratch = Scratch::default();
        for (i, &x) in INT_POOL.iter().enumerate() {
            case(&p, &vm, &mut scratch, "f", &[Value::Int(x)], "switch", i);
        }
    }

    // --- floats: finite pools only (NaN payload comparison is a known
    //     oracle gap; corpus must not manufacture NaNs) ---
    let fpool: &[f64] = &[0.0, -0.0, 1.0, -1.0, 1.5, -2.25, 0.1, 1e10, -1e-10, 123456.789];
    let mut sets: Vec<Vec<Value>> = Vec::new();
    for &x in fpool { for &y in fpool { sets.push(vec![Value::FloatBits(x.to_bits()), Value::FloatBits(y.to_bits())]); } }
    run_program(
        "fn f(x: float, y: float) -> float { return x * y + x - y }\nfn main() -> int { return 0 }",
        "float", sets);

    // --- while accumulation over param bounds (incl. negative => empty) ---
    let sets: Vec<Vec<Value>> = [-5i64, -1, 0, 1, 2, 5, 10, 100, 1000]
        .iter().map(|&n| vec![Value::Int(n)]).collect();
    run_program(
        "fn f(n: int) -> int { let mut t = 0\nlet mut i = 0\nwhile i < n { t = t + i * i\ni = i + 1 }\nreturn t }\nfn main() -> int { return f(0) }",
        "while_accum", sets);

    println!("p6 corpus tree/VM cases agreed: {}", CASES.load(Ordering::Relaxed));
}

// --- native leg (existing helper pattern from p6_oracle_coverage_tests) ---

fn native_stdout(src: &str, tier: OptTier, tag: &str) -> String {
    let art = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None).unwrap();
    let n = NATIVE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("golda-p6corpus-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("prog");
    std::fs::write(&exe, &art.bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    for attempt in 0..20 {
        match std::process::Command::new("timeout").arg("10").arg(&exe).output() {
            Ok(out) => {
                assert_eq!(out.status.code(), Some(0), "native_stdout {tier:?} [{tag}] failed: {}", String::from_utf8_lossy(&out.stderr));
                return String::from_utf8_lossy(&out.stdout).trim().to_string();
            }
            Err(e) if e.raw_os_error() == Some(26) && attempt < 19 => std::thread::sleep(std::time::Duration::from_millis(2)),
            Err(e) => panic!("run native_stdout: {e}"),
        }
    }
    panic!("native_stdout: ETXTBSY retries exhausted");
}

fn native_exit(src: &str, tier: OptTier, tag: &str) -> i32 {
    let art = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), tier, None).unwrap();
    let n = NATIVE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("golda-p6corpus-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("prog");
    std::fs::write(&exe, &art.bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    for attempt in 0..20 {
        match std::process::Command::new("timeout").arg("10").arg(&exe).output() {
            Ok(out) => return out.status.code().expect("native program killed"),
            Err(e) if e.raw_os_error() == Some(26) && attempt < 19 => std::thread::sleep(std::time::Duration::from_millis(2)),
            Err(e) => panic!("run native: {e}"),
        }
    }
    unreachable!()
}

/// Native O0 and O3 exit codes (low byte) must match the tree oracle.
/// Programs are chosen from the tree/VM corpus classes that are
/// executable through the existing helpers. `%` joined the native set
/// in phase 5 (agent 4, after agent 2's magic gate PR #174): the
/// original probe datum 4503599627370496 % 997 == 332 is checked
/// full-value via stdout, because the exit-code leg only sees
/// 332 & 255 == 76 (the historical "76" was the low byte, not a wrong
/// remainder -- see tests/p6_oracle_coverage_tests.rs). Heap programs
/// have no native leg (no existing native helper coverage for
/// alloc_buf in the p6 set).
#[test]
fn p6_corpus_native_o0_o3_agree() {
    let cases: &[(&str, &str)] = &[
        ("arith", "fn main() -> int { let a = 1234567890123\nlet b = -555\nreturn a * 3 + b * 5 - (a - b) }"),
        ("shifts", "fn main() -> int { let a = -123456789\nreturn (a << 13) ^ (a >> 63) }"),
        ("safediv", "fn main() -> int { let a = 987654321\nlet b = 12345\nreturn a /? b }"),
        ("safediv0", "fn main() -> int { let b = 0\nreturn 100 /? b }"),
        ("arr_guard", "fn main() -> int { let arr: [int; 4] = [10, 20, 30, 40]\nlet i = 2\nif i >= 0 && i < 4 { return arr[i] * 2 + 1 } return -777 }"),
        ("arr_guard_oob", "fn g(i: int) -> int { let arr: [int; 4] = [10, 20, 30, 40]\nif i >= 0 && i < 4 { return arr[i] * 2 + 1 } return -777 }\nfn main() -> int { return g(9) }"),
        ("arr_loop", "fn main() -> int { let mut a: [int; 8] = [0; 8]\nfor i in 0..5 { if i < 8 { a[i] = i * 7 - 3 } }\nlet mut s = 0\nfor i in 0..8 { s = s + a[i] }\nreturn s }"),
        ("cmp", "fn main() -> int { let a = -7\nlet b = 9\nif a < b { return 1 } if a == b { return 2 } return 3 }"),
        ("while_accum", "fn main() -> int { let mut t = 0\nlet mut i = 0\nwhile i < 10 { t = t + i * i\ni = i + 1 }\nreturn t }"),
        ("min_edge", "fn main() -> int { let a = 0 - 9223372036854775807 - 1\nreturn a + 1 }"),
        ("rem_small", "fn main() -> int { let a = 100\nlet b = 7\nreturn a % b }"),
        ("rem_neg", "fn main() -> int { let a = 0 - 100\nlet b = 7\nreturn a % b }"),
        ("rem_bigdivisor", "fn main() -> int { let a = 1234567890123\nlet b = 1000003\nreturn a % b }"),
        ("rem_probe", "fn main() -> int { return 4503599627370496 % 997 }"),
    ];
    for &(tag, src) in cases {
        let p = sir(src);
        let rec = reference_eval::evaluate_observed(&p, "main", &[], &mut { FUEL });
        let want = match rec.outcome {
            Ok(Value::Int(v)) => (v & 0xFF) as i32,
            other => panic!("native case {tag}: tree outcome not an int: {other:?}"),
        };
        for tier in [OptTier::O0, OptTier::O3] {
            let got = native_exit(src, tier, tag);
            assert_eq!(got, want, "native {tier:?} mismatch [{tag}]: exit={got}, want low byte {want}");
        }
    }
    // Full-value Rem probe (phase 5): the original datum through stdout
    // at both tiers -- 332, not its low byte 76.
    for tier in [OptTier::O0, OptTier::O3] {
        let out = native_stdout("fn main() -> int { println(4503599627370496 % 997)\nreturn 0 }", tier, "rem_probe_stdout");
        assert_eq!(out, "332", "native {tier:?} rem probe stdout");
        let out = native_stdout("fn main() -> int { println((0 - 4503599627370496) % 997)\nreturn 0 }", tier, "rem_probe_neg");
        assert_eq!(out, "-332", "native {tier:?} rem probe (negative) stdout");
    }
}

// --- hand-mutated mid-stream trap: observations before the trap must
//     match exactly between engines (p6 pattern, corpus-sized loop) ---

#[test]
fn p6_corpus_midstream_trap_observations_match() {
    let mut p = sir("fn f(n: int) -> int { let mut a: [int; 8] = [0; 8]\nfor i in 0..n { if i < 8 { a[i] = i * 7 - 3 } }\nreturn a[0] }\nfn main() -> int { return f(0) }");
    // for-range index is prover-bounded in source; force the third write
    // out of bounds by hand (index 99) — engines must agree on the
    // partial ArrayWrite stream before the Bounds error.
    let f = &mut p.funcs.iter_mut().find(|f| f.name == "f").unwrap();
    fn poison(stmts: &mut [SirStmt]) -> bool {
        for s in stmts.iter_mut() {
            match s {
                SirStmt::IndexAssign { idx, .. } => {
                    let old = idx.clone();
                    *idx = SirExpr::Binary { op: BinOp::Add, lhs: Box::new(old), rhs: Box::new(SirExpr::Int(7)), lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64() };
                    return true;
                }
                SirStmt::ForRange { body, .. } => { if poison(body) { return true; } }
                SirStmt::If { then_body, else_body, .. } => {
                    if poison(then_body) || poison(else_body) { return true; }
                }
                _ => {}
            }
        }
        false
    }
    assert!(poison(&mut f.body), "expected an IndexAssign to poison");
    let vm = PreparedProgram::new(&p).unwrap();
    let mut scratch = Scratch::default();
    let ns = [-1i64, 0, 1, 3, 8];
    for (i, &n) in ns.iter().enumerate() {
        case(&p, &vm, &mut scratch, "f", &[Value::Int(n)], "midstream_trap", i);
    }
}

// --- Phase 3: fuel parity across the exhaustion boundary ---

#[test]
fn p6_fuel_parity_sweep_mid_observation_stream() {
    use golda::reference_eval::EvalError;
    let src = "fn f(n: int) -> int { let mut a: [int; 8] = [0; 8]\nfor i in 0..n { if i < 8 { a[i] = i * 7 - 3 } }\nlet b = alloc_buf(2)\nbuf_write(b, 0, 41)\nbuf_write(b, 1, 42)\nlet r = buf_read(b, 1, -1)\nfree_buf(b)\nreturn r + a[0] }\nfn main() -> int { return f(0) }";
    let p = sir(src);
    let vm = PreparedProgram::new(&p).unwrap();
    let mut scratch = Scratch::default();
    let args = [Value::Int(6)];
    let full = reference_eval::evaluate_observed(&p, "f", &args, &mut { FUEL });
    assert!(full.outcome.is_ok(), "full-budget run must succeed: {full:?}");
    let f_full = full.fuel_used;
    assert!(f_full > 10, "program too small to sweep: {f_full}");
    for budget in 0..=f_full {
        let tree = reference_eval::evaluate_observed(&p, "f", &args, &mut { budget });
        let replay = vm.replay_record("f", &args, budget, &mut scratch);
        // Both-or-neither completion: exhaustion is never one-sided.
        assert_eq!(tree.outcome.is_ok(), replay.outcome.is_ok(),
            "budget {budget}: tree={:?} vm={:?}", tree.outcome, replay.outcome);
        if budget < f_full {
            assert_eq!(tree.outcome, Err(EvalError::Fuel), "budget {budget} tree");
            assert_eq!(replay.outcome, Err(EvalError::Fuel), "budget {budget} vm");
        }
        // Identical partial observation streams at every budget.
        assert_eq!(tree.observations, replay.observations,
            "budget {budget}: observation prefix divergence\ntree={:?}\nvm  ={:?}",
            tree.observations, replay.observations);
        // Identical fuel accounting: full consumption on exhaustion,
        // exact cost on completion.
        assert_eq!(tree.fuel_used, replay.fuel_used, "budget {budget}: fuel_used");
        if budget < f_full { assert_eq!(tree.fuel_used, budget, "budget {budget} fully consumed"); }
    }
    println!("fuel parity sweep: budgets 0..={f_full} all agree ({} observations at full run)", full.observations.len());
}

#[test]
fn p6_fuel_exhaustion_case_is_capsule_inconclusive_not_agree() {
    use golda::trust::{check_function_capsule, CapsuleCase, CapsuleVerdict, FunctionCapsuleWitness};
    let src = "fn f(n: int) -> int { let mut a: [int; 8] = [0; 8]\nfor i in 0..n { if i < 8 { a[i] = i * 7 - 3 } }\nreturn a[0] + a[7] }\nfn main() -> int { return f(0) }";
    let p = sir(src);
    let full = reference_eval::evaluate_observed(&p, "f", &[Value::Int(8)], &mut { FUEL });
    let mid = full.fuel_used / 2;
    assert!(mid > 0 && mid < full.fuel_used);
    // Identical baseline/candidate, but the only case is fuel-starved
    // mid-stream: verdict must be Inconclusive, never Accept/Agree.
    let w = FunctionCapsuleWitness {
        baseline: sir(src), candidate: sir(src), function: "f".to_string(),
        cases: vec![CapsuleCase { arguments: vec![Value::Int(8)], fuel: mid }],
    };
    assert_eq!(check_function_capsule(&w),
        CapsuleVerdict::Deny(golda::trust::CapsuleDeny::CaseInconclusive { case: 0 }));
}
