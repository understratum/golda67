//! P6 gate corpus: tree oracle vs bytecode VM vs native on the extended
//! oracle subset (fixed arrays + observations, Switch, ForRange, CfgGraph),
//! the finite FP equivalence matrix, and portable replay.
//! Records must match exactly, including observations and fuel_used.
#![forbid(unsafe_code)]
use golda::ast::{BinOp, Interval, OptTier, SirCfgBlock, SirCfgTerm, SirExpr, SirStmt, TargetOs, Type};
use golda::cpu::CpuFeatures;
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{self, EvalError, ExecutionRecord, Observation, ObservedComparison, Value};
use std::sync::atomic::{AtomicUsize, Ordering};

const FUEL: usize = 100_000;

fn sir(src: &str) -> golda::ast::CompiledProgram {
    golda::compile_to_sir_with_tier(src, OptTier::O0).unwrap()
}
fn tree_vm_agree(p: &golda::ast::CompiledProgram, name: &str, args: &[Value]) -> ExecutionRecord {
    let tree = reference_eval::evaluate_observed(p, name, args, &mut FUEL);
    let vm = PreparedProgram::new(p).unwrap();
    let replay = vm.replay_record(name, args, FUEL, &mut Scratch::default());
    assert_eq!(tree, replay, "tree/VM record mismatch for {name}({args:?})");
    tree
}
static COUNTER: AtomicUsize = AtomicUsize::new(0);
fn native_stdout(src: &str, tag: &str) -> String {
    let art = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O0, None).unwrap();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("golda-p6-{tag}-{}-{n}", std::process::id()));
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
                assert_eq!(out.status.code(), Some(0), "native_stdout program failed: {}", String::from_utf8_lossy(&out.stderr));
                return String::from_utf8_lossy(&out.stdout).trim().to_string();
            }
            Err(e) if e.raw_os_error() == Some(26) && attempt < 19 => std::thread::sleep(std::time::Duration::from_millis(2)),
            Err(e) => panic!("native_stdout spawn failed: {e}"),
        }
    }
    panic!("native_stdout: ETXTBSY retries exhausted");
}

fn native_exit(src: &str, tag: &str) -> i32 {
    let art = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, CpuFeatures::baseline(), OptTier::O0, None).unwrap();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("golda-p6-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("prog");
    std::fs::write(&exe, &art.bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // Bounded retry for sandbox ETXTBSY on just-written binaries.
    for attempt in 0..20 {
        match std::process::Command::new("timeout").arg("10").arg(&exe).output() {
            Ok(out) => return out.status.code().expect("native program killed"),
            Err(e) if e.raw_os_error() == Some(26) && attempt < 19 => std::thread::sleep(std::time::Duration::from_millis(2)),
            Err(e) => panic!("run native: {e}"),
        }
    }
    unreachable!()
}

// --- Memory model + observations ---

#[test]
fn p6_array_program_tree_vm_native_agree() {
    let src = "fn main() -> int { let mut a: [int; 3] = [10, 20, 30]\na[1] = 99\nreturn a[0] + a[1] + a[2] }";
    let p = sir(src);
    let rec = tree_vm_agree(&p, "main", &[]);
    assert_eq!(rec.outcome, Ok(Value::Int(139)));
    assert_eq!(rec.observations, vec![Observation::ArrayWrite { slot: 1, index: 1, value: Value::Int(99) }]);
    assert_eq!(native_exit(src, "array"), 139);
}

#[test]
fn p6_array_repeat_and_dynamic_index_agree() {
    let src = "fn main() -> int { let mut a: [int; 4] = [7; 4]\na[black_box(2)] = 5\nreturn a[2] * 10 + a[0] }";
    let p = sir(src);
    let rec = tree_vm_agree(&p, "main", &[]);
    assert_eq!(rec.outcome, Ok(Value::Int(57)));
    assert_eq!(native_exit(src, "arrayrep"), 57);
}

#[test]
fn p6_array_observation_mismatch_is_detected_not_agreed() {
    let src = "fn main() -> int { let mut a: [int; 2] = [0; 2]\na[0] = 41\na[1] = 42\nreturn a[0] + a[1] }";
    let base = sir(src);
    let mut candidate = base.clone();
    // Mutate the second stored value: same return shape, different memory effect.
    for stmt in &mut candidate.funcs[0].body {
        if let SirStmt::IndexAssign { idx: SirExpr::Int(1), val, .. } = stmt {
            *val = SirExpr::Int(43);
        }
    }
    let tree = reference_eval::compare_call_observed(&base, &candidate, "main", &[], FUEL);
    assert!(matches!(tree, ObservedComparison::Mismatch { .. }), "tree: {tree:?}");
    let vm = PreparedProgram::new(&base).unwrap();
    let vm2 = PreparedProgram::new(&candidate).unwrap();
    let via_vm = golda::oracle_vm::compare_call_observed(&vm, &vm2, "main", &[], FUEL);
    assert!(matches!(via_vm, ObservedComparison::Mismatch { .. }), "vm: {via_vm:?}");
    let same = reference_eval::compare_call_observed(&base, &base, "main", &[], FUEL);
    assert!(matches!(same, ObservedComparison::AgreeOnCase { .. }), "same: {same:?}");
}

#[test]
fn p6_array_out_of_bounds_traps_identically_in_both_engines() {
    // The frontend proves constant indices in-bounds at compile time, so the
    // out-of-bounds SIR is built by mutation (the oracle level is verifier-
    // independent raw SIR, exactly what a forged program would present).
    let mut p = sir("fn main() -> int { let mut a: [int; 3] = [10, 20, 30]\na[1] = 99\nreturn a[1] }");
    fn set_index99(e: &mut SirExpr) {
        match e {
            SirExpr::Index { idx, .. } => **idx = SirExpr::Int(99),
            SirExpr::Binary { lhs, rhs, .. } => { set_index99(lhs); set_index99(rhs); }
            _ => {}
        }
    }
    for stmt in &mut p.funcs[0].body {
        if let SirStmt::Return(Some(e)) = stmt { set_index99(e); }
    }
    let rec = tree_vm_agree(&p, "main", &[]);
    assert_eq!(rec.outcome, Err(EvalError::Bounds));
    // The write before the trap is still observed identically.
    assert_eq!(rec.observations.len(), 1);
    // Store side: mutate the index of the IndexAssign itself.
    let mut q = sir("fn main() -> int { let mut a: [int; 3] = [10, 20, 30]\na[1] = 99\nreturn a[0] }");
    for stmt in &mut q.funcs[0].body {
        if let SirStmt::IndexAssign { idx, .. } = stmt { *idx = SirExpr::Int(99); }
    }
    let rec2 = tree_vm_agree(&q, "main", &[]);
    assert_eq!(rec2.outcome, Err(EvalError::Bounds));
    assert!(rec2.observations.is_empty());
}

// --- Switch / ForRange / CfgGraph coverage ---

#[test]
fn p6_switch_handbuilt_tree_vm_agree_all_inputs() {
    let mut p = sir("pure fn f(x: int) -> int { return x }\nfn main() -> int { return f(0) }");
    p.funcs[0].body = vec![SirStmt::Switch {
        scrut: SirExpr::Var(0),
        cases: vec![
            (vec![1, 2], vec![SirStmt::Return(Some(SirExpr::Int(10)))]),
            (vec![3], vec![SirStmt::Return(Some(SirExpr::Int(30)))]),
        ],
        default_body: vec![SirStmt::Return(Some(SirExpr::Int(-7)))],
    }];
    for (x, want) in [(-7i64, -7i64), (0, -7), (1, 10), (2, 10), (3, 30), (4, -7)] {
        let rec = tree_vm_agree(&p, "f", &[Value::Int(x)]);
        assert_eq!(rec.outcome, Ok(Value::Int(want)), "x={x}");
    }
}

#[test]
fn p6_forrange_and_break_continue_tree_vm_native_agree() {
    let src = "fn main() -> int { let mut s = 0\nfor i in 0..10 { if i == 3 { continue } if i == 7 { break } s = s + i }\nreturn s }";
    let p = sir(src);
    let tree = reference_eval::evaluate_observed(&p, "main", &[], &mut FUEL);
    let vm = PreparedProgram::new(&p).unwrap();
    let replay = vm.replay_record("main", &[], FUEL, &mut Scratch::default());
    // Evaluator slice 1 (audit finding 4; decision: ForRange end evaluated
    // exactly once): the tree oracle caches `end` before the loop, while
    // the VM head still re-evaluates it on every check (i=0..7 -> 8 evals).
    // Outcome/observations agree exactly; fuel_used differs by exactly the
    // Fuel parity restored (measured: tree 94, VM 94): the VM now caches
    // the ForRange end in a hidden local, evaluating it once after start
    // like the tree evaluators. Slice 1 pinned the old +7 divergence
    // (VM re-evaluated the end literal per head check) and deferred the
    // VM leg; the corpus differential suite asserted full-record equality
    // throughout and stayed red on that pin until this fix.
    assert_eq!(tree.outcome, replay.outcome);
    assert_eq!(tree.observations, replay.observations);
    // 0+1+2+4+5+6 = 18 (3 skipped by continue, 7 stops via break)
    assert_eq!(tree.outcome, Ok(Value::Int(18)));
    assert_eq!(replay.fuel_used, tree.fuel_used, "VM caches the ForRange end in a hidden local; fuel parity with tree");
    assert_eq!(native_exit(src, "forrange"), 18);
}

#[test]
fn p6_cfggraph_loop_tree_vm_agree_including_fuel() {
    let mut p = sir("pure fn f(x: int) -> int { return x }\nfn main() -> int { return f(0) }");
    let gt0 = SirExpr::Binary { op: BinOp::Gt, lhs: Box::new(SirExpr::Var(0)), rhs: Box::new(SirExpr::Int(0)), lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64() };
    let dec = SirExpr::Binary { op: BinOp::Sub, lhs: Box::new(SirExpr::Var(0)), rhs: Box::new(SirExpr::Int(1)), lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64() };
    p.funcs[0].body = vec![
        SirStmt::CfgGraph { entry: 0, blocks: vec![
            SirCfgBlock { id: 0, stmts: vec![], term: SirCfgTerm::Branch { cond: gt0, then_bb: 1, else_bb: 2 } },
            SirCfgBlock { id: 1, stmts: vec![SirStmt::Assign { slot: 0, val: dec }], term: SirCfgTerm::Jump(0) },
            SirCfgBlock { id: 2, stmts: vec![], term: SirCfgTerm::ExitCfg },
        ]},
        SirStmt::Return(Some(SirExpr::Var(0))),
    ];
    for x in [-3i64, -1, 0, 1, 5, 40] {
        let rec = tree_vm_agree(&p, "f", &[Value::Int(x)]);
        assert_eq!(rec.outcome, Ok(Value::Int(x.min(0))), "x={x}");
    }
}

fn proj(bits: u64) -> i32 {
    let b = bits as i64;
    ((b ^ (b >> 8) ^ (b >> 16) ^ (b >> 24) ^ (b >> 32) ^ (b >> 40) ^ (b >> 48) ^ (b >> 56)) & 0xFF) as i32
}

// --- FP equivalence matrix ---

fn float_program(op: BinOp) -> golda::ast::CompiledProgram {
    let mut p = sir("fn f(a: float, b: float) -> float { return a }\nfn main() -> float { return f(1.5, 2.5) }");
    let is_cmp = matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge);
    p.funcs[0].ret_ty = if is_cmp { Type::Bool } else { Type::Float(0) };
    p.funcs[0].body = vec![SirStmt::Return(Some(SirExpr::FloatBin {
        op, lhs: Box::new(SirExpr::Var(0)), rhs: Box::new(SirExpr::Var(1)), fast_math: false,
    }))];
    p
}

#[test]
fn p6_fp_matrix_tree_vm_bit_exact() {
    let specials: [u64; 16] = [
        0,                       // +0
        0x8000_0000_0000_0000,   // -0
        1.0f64.to_bits(),        // 1
        (-1.0f64).to_bits(),     // -1
        0.5f64.to_bits(),
        1,                       // min subnormal
        0x000F_FFFF_FFFF_FFFF,   // max subnormal
        0x0010_0000_0000_0000,   // min normal
        0x7FEF_FFFF_FFFF_FFFF,   // max finite
        0x7FF0_0000_0000_0000,   // +inf
        0xFFF0_0000_0000_0000,   // -inf
        0x7FF8_0000_0000_0001,   // quiet NaN payload 1
        0x7FF0_0000_0000_0001,   // signaling NaN payload 1
        0.1f64.to_bits(),
        10.0f64.to_bits(),
        1e308f64.to_bits(),
    ];
    for op in [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::Eq, BinOp::Ne, BinOp::Lt, BinOp::Le, BinOp::Gt, BinOp::Ge] {
        let p = float_program(op);
        let vm = PreparedProgram::new(&p).unwrap();
        for &a in &specials {
            for &b in &specials {
                let args = [Value::FloatBits(a), Value::FloatBits(b)];
                let tree = reference_eval::evaluate(&p, "f", &args, &mut FUEL);
                let back = vm.execute("f", &args, &mut FUEL, &mut Scratch::default());
                assert_eq!(tree, back, "{op:?} a={a:#x} b={b:#x}");
            }
        }
    }
}

#[test]
fn p6_fp_matrix_native_projection_matches() {
    let cases: [(u64, u64); 6] = [
        (0, 0x8000_0000_0000_0000),
        (1.0f64.to_bits(), (-1.0f64).to_bits()),
        (0x000F_FFFF_FFFF_FFFF, 1),
        (0x7FEF_FFFF_FFFF_FFFF, 0x7FEF_FFFF_FFFF_FFFF),
        (0.1f64.to_bits(), 0.2f64.to_bits()),
        (1e308f64.to_bits(), 10.0f64.to_bits()),
    ];
    for (opname, op) in [("+", BinOp::Add), ("-", BinOp::Sub), ("*", BinOp::Mul), ("/", BinOp::Div)] {
        let p = float_program(op);
        for &(a, b) in &cases {
            let args = [Value::FloatBits(a), Value::FloatBits(b)];
            let Ok(tree) = reference_eval::evaluate(&p, "f", &args, &mut FUEL) else { continue }; // NaN results are Unsupported in both oracle engines; native legs cover non-NaN cells
            let Value::FloatBits(bits) = tree else { continue };
            // Full-value comparison via stdout (an exit code only carries
            // the low byte: 332 % 256 == 76). History: this file once
            // recorded `4503599627370496 % 997` returning 76 natively --
            // 76 is 332 mod 256, i.e. the low byte of the correct
            // truncating remainder, not the remainder itself. Agent 2's
            // magic gate (PR #174, benchmarks/magic_mod_gate.md) found no
            // mismatch on current main, and agent 4's verbatim re-probe
            // below (this commit) confirms 332 at every tier:
            //   fn main() -> int { println(4503599627370496 % 997)
            //   return 0 }
            //   O0/O1/O2/O3 stdout: 332 (control 4503599627370497 % 997
            //   prints 333, so the channel distinguishes neighbours).
            // The old XOR-fold projection (&255) could not tell 76 from
            // 332; it is replaced by the full value.
            let src = format!("fn main() -> int {{ let b = float_to_bits(bits_to_float(0x{:x}) {opname} bits_to_float(0x{:x}))\nprintln(b)\nreturn 0 }}", a, b);
            let text = native_stdout(&src, "fpmat");
            let got: i64 = text.parse().unwrap_or_else(|_| panic!("{opname} a={a:#x} b={b:#x}: unparsable stdout {text:?}"));
            assert_eq!(got as u64, bits, "{opname} a={a:#x} b={b:#x} bits={bits:#x} stdout={text:?}");
        }
    }
}

#[test]
fn p6_fma_exact_vs_mul_add_divergence_both_engines() {
    // a=b=2^27+1: a*b exact is 2^54+2^28+1, which rounds (spacing 4) to
    // 2^54+2^28. With c=-(2^54+2^28): separate Mul+Add -> 0, exact FMA -> 1.
    let a_val = 134217729.0f64;
    let c_val = -(2f64.powi(54) + 2f64.powi(28));
    let mut p = sir("fn f(a: float, b: float, c: float) -> float { return a }\nfn main() -> float { return f(1.5, 2.5, 0.5) }");
    let f = &mut p.funcs[0];
    f.body = vec![SirStmt::Return(Some(SirExpr::Fma {
        a: Box::new(SirExpr::Var(0)), b: Box::new(SirExpr::Var(1)), c: Box::new(SirExpr::Var(2)),
    }))];
    let args = [Value::FloatBits(a_val.to_bits()), Value::FloatBits(a_val.to_bits()), Value::FloatBits(c_val.to_bits())];
    let rec = tree_vm_agree(&p, "f", &args);
    assert_eq!(rec.outcome, Ok(Value::FloatBits(1.0f64.to_bits())), "exact FMA must be 1.0");
    // Separate rounding form in both engines:
    let mul_add = SirExpr::FloatBin { op: BinOp::Add, fast_math: false,
        lhs: Box::new(SirExpr::FloatBin { op: BinOp::Mul, fast_math: false, lhs: Box::new(SirExpr::Var(0)), rhs: Box::new(SirExpr::Var(1)) }),
        rhs: Box::new(SirExpr::Var(2)) };
    p.funcs[0].body = vec![SirStmt::Return(Some(mul_add))];
    let rec = tree_vm_agree(&p, "f", &args);
    assert_eq!(rec.outcome, Ok(Value::FloatBits(0.0f64.to_bits())), "separate Mul+Add must round to 0.0");
    // Native leg for exact FMA via the std.math.fma source form.
    let src = format!("fn main() -> int {{ let b = float_to_bits(std.math.fma(bits_to_float(0x{:x}), bits_to_float(0x{:x}), bits_to_float(0x{:x})))\nreturn (b ^ (b >> 8) ^ (b >> 16) ^ (b >> 24) ^ (b >> 32) ^ (b >> 40) ^ (b >> 48) ^ (b >> 56)) & 255 }}",
        a_val.to_bits(), a_val.to_bits(), c_val.to_bits());
    let got = native_exit(&src, "fma");
    let want = proj(1.0f64.to_bits());
    assert_eq!(got, want);
}

// --- Portable replay ---

#[test]
fn p6_portable_replay_roundtrip_and_corruption() {
    let src = "fn main() -> int { let mut a: [int; 4] = [7; 4]\nlet mut s = 0\nfor i in 0..4 { a[i] = i * 3\ns = s + a[i] }\nreturn s }";
    let p = sir(src);
    let vm = PreparedProgram::new(&p).unwrap();
    let bytes = vm.to_bytes();
    let restored = PreparedProgram::from_bytes(&bytes).expect("roundtrip decode");
    assert_eq!(restored.to_bytes(), bytes, "re-serialization must be byte-identical");
    let direct = vm.replay_record("main", &[], FUEL, &mut Scratch::default());
    let replayed = restored.replay_record("main", &[], FUEL, &mut Scratch::default());
    assert_eq!(direct, replayed);
    assert_eq!(direct.outcome, Ok(Value::Int(18)));
    assert_eq!(direct.observations.len(), 4);
    // Corruption is an Err, never a panic.
    assert!(PreparedProgram::from_bytes(&[]).is_err());
    assert!(PreparedProgram::from_bytes(&bytes[..bytes.len() / 2]).is_err());
    let mut bad_magic = bytes.clone();
    bad_magic[0] ^= 0xFF;
    assert!(PreparedProgram::from_bytes(&bad_magic).is_err());
    let mut bad_version = bytes.clone();
    bad_version[4] = 99;
    assert!(PreparedProgram::from_bytes(&bad_version).is_err());
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert!(PreparedProgram::from_bytes(&trailing).is_err());
    // A flipped byte inside the first function header must either decode to a
    // program whose replay is still checked by execution, or be rejected;
    // it must never panic. (We only assert termination with a Result.)
    for i in (5..bytes.len()).step_by(37) {
        let mut mutated = bytes.clone();
        mutated[i] ^= 0xFF;
        let _ = PreparedProgram::from_bytes(&mutated);
    }
}
