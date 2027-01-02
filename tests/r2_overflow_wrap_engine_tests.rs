#![forbid(unsafe_code)]
//! R2 / D-R2-ARITH-2 (journal `036be72`): spec-exact support for the
//! `@overflow_*` / `@wrap_*` intrinsics (catalog `src/std_catalog.rs`:
//! wrap_* = two's-complement wrapping i64 result; overflow_* = true
//! iff the signed i64 operation overflows; sat_* = saturating i64,
//! the StdFn component the overflow lowering is built from) in the
//! four evaluators. Precedent: #274 (runtime mulhi in all engines).
//!
//! Measured before this package (121-pair VALS grid, runtime shapes):
//! native O0/O2 spec-exact; trust spec-exact (StdFn::eval_comptime
//! fallback); reference_eval / oracle_vm / memory_oracle =
//! Unsupported on every runtime shape (source intrinsics lower to
//! StdCall{WrappingAdd,WrappingMul,SaturatingAdd,SaturatingSub,DivOr}
//! in the frontend; only the DivOr/branch shapes evaluated). After:
//! all four engines spec-Ok on the full grid in every layer below.
//! VM replay tags 18-21 are additive (v3); old blobs unchanged.
//! Arity/type/trap edges pin each engine's actual convention
//! (ref/vm strict Arity/Type; memory prefix-reads with
//! Invalid("intrinsic arity") on missing, Word-coerced Bool; trust
//! missing-arg Unsupported, Bool coerced 1/0).

use golda::ast::{
    BinOp, CompiledProgram, Interval, LocalSlot, OptTier, SirExpr, SirFunc, SirStmt,
    SuperoptReport, TargetOs, Type,
};
use golda::cpu::CpuFeatures;
use golda::memory_oracle::{execute as mem_execute, Limits, OracleError};
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{evaluate, EvalError, Value};
use golda::span::Span;
use golda::stdlib::StdFn;
use std::collections::HashMap;

const VALS: [i64; 11] = [
    0, 1, -1, 2, -2, i64::MAX, i64::MIN, 1 << 32, -(1 << 32), 3_037_000_499, 3_037_000_500,
];

fn spec(fn_name: &str, a: i64, b: i64) -> i64 {
    match fn_name {
        "wadd" | "wrap_add" | "WrappingAdd" => a.wrapping_add(b),
        "wsub" | "wrap_sub" => a.wrapping_sub(b),
        "wmul" | "wrap_mul" | "WrappingMul" => a.wrapping_mul(b),
        "sadd" | "sat_add" | "SaturatingAdd" => a.saturating_add(b),
        "ssub" | "sat_sub" | "SaturatingSub" => a.saturating_sub(b),
        "oadd" | "overflow_add" => i64::from(a.checked_add(b).is_none()),
        "osub" | "overflow_sub" => i64::from(a.checked_sub(b).is_none()),
        "omul" | "overflow_mul" => i64::from(a.checked_mul(b).is_none()),
        _ => unreachable!(),
    }
}

const SRC_HELPERS: &str = "\
fn wadd(a: int, b: int) -> int { return @wrap_add(a, b) }\n\
fn wsub(a: int, b: int) -> int { return @wrap_sub(a, b) }\n\
fn wmul(a: int, b: int) -> int { return @wrap_mul(a, b) }\n\
fn oadd(a: int, b: int) -> int { if @overflow_add(a, b) { return 1 } return 0 }\n\
fn osub(a: int, b: int) -> int { if @overflow_sub(a, b) { return 1 } return 0 }\n\
fn omul(a: int, b: int) -> int { if @overflow_mul(a, b) { return 1 } return 0 }\n\
fn sadd(a: int, b: int) -> int { return @sat_add(a, b) }\n\
fn ssub(a: int, b: int) -> int { return @sat_sub(a, b) }\n\
fn main() -> int { return wadd(0, 0) + wsub(0, 0) + wmul(0, 0) + oadd(0, 0) + osub(0, 0) + omul(0, 0) + sadd(0, 0) + ssub(0, 0) }\n";

const SRC_FN_NAMES: [&str; 8] = ["wadd", "wsub", "wmul", "oadd", "osub", "omul", "sadd", "ssub"];

/// Boundary pairs for the const-fold and O2 layers (superset of the
/// overflow edges: both operands 0/+-1/MAX/MIN, the sqrt(2^63)
/// mul boundaries, 2^32*2^32).
const BOUNDARY_PAIRS: [(i64, i64); 16] = [
    (0, 0),
    (i64::MAX, 1),
    (i64::MIN, -1),
    (i64::MIN, 1),
    (i64::MAX, -1),
    (0, i64::MIN),
    (-1, i64::MIN),
    (i64::MIN, i64::MIN),
    (i64::MAX, i64::MAX),
    (3_037_000_500, 3_037_000_500),
    (3_037_000_499, 3_037_000_499),
    (i64::MIN, 0),
    (5, 0),
    (1 << 32, 1 << 32),
    (-1, -1),
    (i64::MAX, 0),
];

// ----- raw-SIR builders (mirrors evaluator_semantics_tests) -----
fn iv() -> Interval {
    Interval::full_i64()
}
fn var(s: usize) -> SirExpr {
    SirExpr::Var(s)
}
fn int(v: i64) -> SirExpr {
    SirExpr::Int(v)
}
fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary { op, lhs: Box::new(l), rhs: Box::new(r), lhs_iv: iv(), rhs_iv: iv() }
}
fn let_stmt(slot: usize, init: SirExpr) -> SirStmt {
    SirStmt::Let { slot, init }
}
fn ret_stmt(e: SirExpr) -> SirStmt {
    SirStmt::Return(Some(e))
}
fn local_int(name: &str) -> LocalSlot {
    LocalSlot { name: name.to_string(), ty: Type::int(), qword_count: 1 }
}
fn func(name: &str, locals: Vec<LocalSlot>, body: Vec<SirStmt>) -> SirFunc {
    SirFunc {
        name: name.to_string(),
        params: Vec::new(),
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals,
        body,
        span: Span::default(),
    }
}
fn prog(funcs: Vec<SirFunc>) -> CompiledProgram {
    CompiledProgram {
        funcs,
        strings: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        report: SuperoptReport::default(),
    }
}
fn rt_prog(f: StdFn, a: i64, b: i64) -> CompiledProgram {
    prog(vec![func(
        "main",
        vec![local_int("a"), local_int("b")],
        vec![
            let_stmt(0, int(a)),
            let_stmt(1, int(b)),
            ret_stmt(SirExpr::StdCall { func: f, args: vec![var(0), var(1)] }),
        ],
    )])
}

enum X {
    V(i64),
    E(EvalError),
    U,
    MI(&'static str),
}

/// One main-entry row across all four engines (cf. check_row in
/// evaluator_semantics_tests): trust, reference, memory, vm.
fn row(label: &str, p: &CompiledProgram, t: X, r: X, m: X, v: X) {
    let out = golda::trust::eval_sir_program(p, 1_000_000);
    match t {
        X::V(x) => {
            assert_eq!(out.error, None, "{label}: trust error {:?}", out.error);
            assert_eq!(out.return_code, x, "{label}: trust rc");
        }
        X::E(e) => assert_eq!(out.error, Some(e), "{label}: trust error"),
        X::U => assert_eq!(out.error, Some(EvalError::Unsupported), "{label}: trust unsupported"),
        X::MI(_) => panic!("{label}: MI not applicable to trust"),
    }
    let mut fuel = 1_000_000usize;
    let rr = evaluate(p, "main", &[], &mut fuel);
    match r {
        X::V(x) => assert_eq!(rr, Ok(Value::Int(x)), "{label}: reference"),
        X::E(e) => assert_eq!(rr, Err(e), "{label}: reference"),
        X::U => assert_eq!(rr, Err(EvalError::Unsupported), "{label}: reference unsupported"),
        X::MI(_) => panic!("{label}: MI not applicable to reference"),
    }
    let mm = mem_execute(p, &[], Limits::default());
    match m {
        X::V(x) => assert_eq!(mm.map(|e| e.return_code), Ok(x), "{label}: memory"),
        X::MI(s) => assert!(
            matches!(&mm, Err(OracleError::Invalid(msg)) if msg == s),
            "{label}: memory invalid({s:?}), got {mm:?}"
        ),
        X::U => assert!(
            matches!(mm, Err(OracleError::Unsupported(_))),
            "{label}: memory unsupported, got {mm:?}"
        ),
        X::E(_) => assert!(
            matches!(mm, Err(OracleError::Invalid(_))),
            "{label}: memory invalid, got {mm:?}"
        ),
    }
    let vv = PreparedProgram::new(p).and_then(|pp| {
        let mut fu = 1_000_000usize;
        pp.execute("main", &[], &mut fu, &mut Scratch::default())
    });
    match v {
        X::V(x) => assert_eq!(vv, Ok(Value::Int(x)), "{label}: vm"),
        X::E(e) => assert_eq!(vv, Err(e), "{label}: vm"),
        X::U => assert_eq!(vv, Err(EvalError::Unsupported), "{label}: vm unsupported"),
        X::MI(_) => panic!("{label}: MI not applicable to vm"),
    }
}

/// Raw StdFn runtime matrix: the four StdCall forms the source
/// intrinsics lower to, full 121-pair grid, all four engines.
#[test]
fn raw_std_fn_runtime_matrix_spec_exact() {
    for (fname, f) in [
        ("WrappingAdd", StdFn::WrappingAdd),
        ("WrappingMul", StdFn::WrappingMul),
        ("SaturatingAdd", StdFn::SaturatingAdd),
        ("SaturatingSub", StdFn::SaturatingSub),
    ] {
        for &a in &VALS {
            for &b in &VALS {
                let want = spec(fname, a, b);
                let label = format!("raw_{fname}_{a}_{b}");
                row(&label, &rt_prog(f, a, b), X::V(want), X::V(want), X::V(want), X::V(want));
            }
        }
    }
}

/// Arity/type/trap edges on raw WrappingAdd — actual per-engine
/// conventions (measured; cf. r1_mulhi_runtime_parity):
/// ref/vm strict Arity/Type, trap propagates ZeroDivisor;
/// memory prefix-reads (extra ignored; missing =
/// Invalid("intrinsic arity"); Bool Word-coerced; trap arg =
/// Invalid("division by zero")); trust missing-arg =
/// Unsupported, Bool coerced to 1, trap = ZeroDivisor.
#[test]
fn arity_type_trap_edges_pinned_actual() {
    let mk = |e: SirExpr| prog(vec![func("main", Vec::new(), vec![ret_stmt(e)])]);
    let arity1 = mk(SirExpr::StdCall { func: StdFn::WrappingAdd, args: vec![int(5)] });
    row("ovw_arity1", &arity1, X::U, X::E(EvalError::Arity), X::MI("intrinsic arity"), X::E(EvalError::Arity));
    let arity3 = mk(SirExpr::StdCall {
        func: StdFn::WrappingAdd,
        args: vec![int(5), int(6), int(7)],
    });
    row("ovw_arity3", &arity3, X::U, X::E(EvalError::Arity), X::V(11), X::E(EvalError::Arity));
    let bool_arg = mk(SirExpr::StdCall {
        func: StdFn::WrappingAdd,
        args: vec![SirExpr::Bool(true), int(2)],
    });
    row("ovw_bool_arg", &bool_arg, X::V(3), X::E(EvalError::Type), X::V(3), X::E(EvalError::Type));
    let trap = mk(SirExpr::StdCall {
        func: StdFn::WrappingAdd,
        args: vec![bin(BinOp::Div, int(1), int(0)), int(2)],
    });
    row(
        "ovw_trap_arg",
        &trap,
        X::E(EvalError::ZeroDivisor),
        X::E(EvalError::ZeroDivisor),
        X::MI("division by zero"),
        X::E(EvalError::ZeroDivisor),
    );
}

/// Source-level runtime matrix: @wrap_*/@overflow_*/@sat_* helpers
/// entered with runtime args (no frontend fold), full grid, at O0
/// (O2 inlines the helpers away -- see the O2 black-box layer below;
/// precedent #274 pins engine runtime shapes at O0, native O0-O3).
/// Reference/vm by named entry; trust via eval_pure_sir_func;
/// memory via per-intrinsic `main(a, b)` programs (its entry is main).
#[test]
fn source_intrinsic_runtime_matrix_spec_exact() {
    for tier in [OptTier::O0] {
        let p = golda::compile_to_sir_with_tier(SRC_HELPERS, tier)
            .unwrap_or_else(|e| panic!("compile helpers {tier:?}: {}", e.replace('\u{1b}', "")));
        let vm = PreparedProgram::new(&p).expect("prepare helpers");
        let fmap: HashMap<&str, &SirFunc> =
            p.funcs.iter().map(|f| (f.name.as_str(), f)).collect();
        // Memory entry is main(a, b): one compiled program per helper.
        let src_of = |name: &str| -> String {
            let (intr, is_ovf) = match name {
                "wadd" => ("@wrap_add", false),
                "wsub" => ("@wrap_sub", false),
                "wmul" => ("@wrap_mul", false),
                "sadd" => ("@sat_add", false),
                "ssub" => ("@sat_sub", false),
                "oadd" => ("@overflow_add", true),
                "osub" => ("@overflow_sub", true),
                "omul" => ("@overflow_mul", true),
                _ => unreachable!(),
            };
            if is_ovf {
                format!("fn main(a: int, b: int) -> int {{ if {intr}(a, b) {{ return 1 }} return 0 }}")
            } else {
                format!("fn main(a: int, b: int) -> int {{ return {intr}(a, b) }}")
            }
        };
        let mut mem_progs: HashMap<&str, CompiledProgram> = HashMap::new();
        for name in SRC_FN_NAMES {
            mem_progs.insert(
                name,
                golda::compile_to_sir_with_tier(&src_of(name), tier)
                    .unwrap_or_else(|e| panic!("compile mem main {name}: {}", e.replace('\u{1b}', ""))),
            );
        }
        for name in SRC_FN_NAMES {
            for &a in &VALS {
                for &b in &VALS {
                    let want = spec(name, a, b);
                    let label = format!("src_{tier:?}_{name}_{a}_{b}");
                    let mut fuel = 1_000_000usize;
                    let rr = evaluate(&p, name, &[Value::Int(a), Value::Int(b)], &mut fuel);
                    assert_eq!(rr, Ok(Value::Int(want)), "{label}: reference");
                    let mut fuel2 = 1_000_000usize;
                    let vv = vm.execute(
                        name,
                        &[Value::Int(a), Value::Int(b)],
                        &mut fuel2,
                        &mut Scratch::default(),
                    );
                    assert_eq!(vv, Ok(Value::Int(want)), "{label}: vm");
                    let tt = golda::trust::eval_pure_sir_func(
                        fmap[name],
                        &[a, b],
                        &fmap,
                        1_000_000,
                    );
                    assert_eq!(tt, Some(want), "{label}: trust");
                    let mm = mem_execute(&mem_progs[name], &[a, b], Limits::default());
                    assert_eq!(
                        mm.map(|e| e.return_code),
                        Ok(want),
                        "{label}: memory"
                    );
                }
            }
        }
    }
}

/// O2 engine layer: per-case black-box programs entered at main.
/// O2 inlines the named helpers away (the O0 named-entry shape does
/// not survive), so main-entry with @black_box operands is the
/// honest O2 runtime shape for the engines; the full-grid native
/// O2 side is pinned in native_black_box_runtime_o0_o2_spec.
#[test]
fn source_o2_black_box_main_entry_boundary() {
    for name in SRC_FN_NAMES {
        let (intr, is_ovf) = match name {
            "wadd" => ("@wrap_add", false),
            "wsub" => ("@wrap_sub", false),
            "wmul" => ("@wrap_mul", false),
            "sadd" => ("@sat_add", false),
            "ssub" => ("@sat_sub", false),
            "oadd" => ("@overflow_add", true),
            "osub" => ("@overflow_sub", true),
            _ => ("@overflow_mul", true),
        };
        for &(a, b) in &BOUNDARY_PAIRS {
            let body = if is_ovf {
                format!("if {intr}(a, b) {{ return 1 }} return 0")
            } else {
                format!("return {intr}(a, b)")
            };
            let src = format!(
                "fn main() -> int {{\n    let a: int = @black_box({})\n    let b: int = @black_box({})\n    {body}\n}}\n",
                lit(a),
                lit(b)
            );
            let p = golda::compile_to_sir_with_tier(&src, OptTier::O2)
                .unwrap_or_else(|e| panic!("o2 compile {name}: {}", e.replace('\u{1b}', "")));
            let want = spec(name, a, b);
            let label = format!("o2bb_{name}_{a}_{b}");
            row(&label, &p, X::V(want), X::V(want), X::V(want), X::V(want));
        }
    }
}

fn lit(v: i64) -> String {
    if v == i64::MIN {
        "-9223372036854775807 - 1".to_string()
    } else {
        v.to_string()
    }
}

/// Const-fold layer: literal operands (no @black_box). The frontend
/// folds @overflow_* to a Bool literal; @wrap_*/@sat_* reach the
/// engines as literal StdCalls (or folded values). Boundary pairs.
#[test]
fn source_const_fold_matrix_spec() {
    let pairs = &BOUNDARY_PAIRS;
    for name in SRC_FN_NAMES {
        let intr = match name {
            "wadd" => "@wrap_add",
            "wsub" => "@wrap_sub",
            "wmul" => "@wrap_mul",
            "sadd" => "@sat_add",
            "ssub" => "@sat_sub",
            "oadd" => "@overflow_add",
            "osub" => "@overflow_sub",
            "omul" => "@overflow_mul",
            _ => unreachable!(),
        };
        let is_ovf = name.starts_with('o');
        // One program of literal-arg fns for reference/vm/trust.
        let mut src = String::new();
        for (i, &(a, b)) in pairs.iter().enumerate() {
            if is_ovf {
                src.push_str(&format!(
                    "fn c{i}() -> int {{ if {intr}({}, {}) {{ return 1 }} return 0 }}\n",
                    lit(a),
                    lit(b)
                ));
            } else {
                src.push_str(&format!(
                    "fn c{i}() -> int {{ return {}({}, {}) }}\n",
                    intr,
                    lit(a),
                    lit(b)
                ));
            }
        }
        // println references keep every helper alive in the SIR
        // (unreferenced helpers are dropped); engines enter helpers
        // directly below, main itself is never evaluated here.
        src.push_str("fn main() {\n");
        for i in 0..pairs.len() {
            src.push_str(&format!("    println(c{i}())\n"));
        }
        src.push_str("}\n");
        // Helpers are entered directly below (memory uses per-case mains).
        let p = golda::compile_to_sir_with_tier(&src, OptTier::O0)
            .unwrap_or_else(|e| panic!("const compile {name}: {}", e.replace('\u{1b}', "")));
        let vm = PreparedProgram::new(&p).expect("prepare const");
        let fmap: HashMap<&str, &SirFunc> = p.funcs.iter().map(|f| (f.name.as_str(), f)).collect();
        for (i, &(a, b)) in pairs.iter().enumerate() {
            let want = spec(name, a, b);
            let label = format!("const_{name}_{a}_{b}");
            let fname = format!("c{i}");
            let mut fuel = 1_000_000usize;
            assert_eq!(
                evaluate(&p, &fname, &[], &mut fuel),
                Ok(Value::Int(want)),
                "{label}: reference"
            );
            let mut fuel2 = 1_000_000usize;
            assert_eq!(
                vm.execute(&fname, &[], &mut fuel2, &mut Scratch::default()),
                Ok(Value::Int(want)),
                "{label}: vm"
            );
            let tt = golda::trust::eval_pure_sir_func(fmap[fname.as_str()], &[], &fmap, 1_000_000);
            assert_eq!(tt, Some(want), "{label}: trust");
            // Memory: per-case main with literal operands.
            let msrc = if is_ovf {
                format!("fn main() -> int {{ if {intr}({}, {}) {{ return 1 }} return 0 }}", lit(a), lit(b))
            } else {
                format!("fn main() -> int {{ return {}({}, {}) }}", intr, lit(a), lit(b))
            };
            let mp = golda::compile_to_sir_with_tier(&msrc, OptTier::O0)
                .unwrap_or_else(|e| panic!("const mem compile {label}: {}", e.replace('\u{1b}', "")));
            assert_eq!(
                mem_execute(&mp, &[], Limits::default()).map(|e| e.return_code),
                Ok(want),
                "{label}: memory"
            );
        }
    }
}

/// Native runtime layer (@black_box defeats the frontend fold):
/// full grid vs spec at O0 and O2 for all eight source intrinsics.
#[test]
fn native_black_box_runtime_o0_o2_spec() {
    let pairs: Vec<(i64, i64)> =
        VALS.iter().flat_map(|&a| VALS.iter().map(move |&b| (a, b))).collect();
    for name in ["wrap_add", "wrap_sub", "wrap_mul", "overflow_add", "overflow_sub", "overflow_mul", "sat_add", "sat_sub"] {
        let intr = format!("@{name}");
        let is_ovf = name.starts_with("overflow");
        let mut src = String::new();
        let mut expected: Vec<String> = Vec::new();
        for (i, &(a, b)) in pairs.iter().enumerate() {
            if is_ovf {
                src.push_str(&format!(
                    "fn f{i}() -> int {{\n    let a: int = @black_box({})\n    let b: int = @black_box({})\n    if {intr}(a, b) {{ return 1 }} return 0\n}}\n",
                    lit(a),
                    lit(b)
                ));
            } else {
                src.push_str(&format!(
                    "fn f{i}() -> int {{\n    let a: int = @black_box({})\n    let b: int = @black_box({})\n    return {intr}(a, b)\n}}\n",
                    lit(a),
                    lit(b)
                ));
            }
            expected.push(spec(name, a, b).to_string());
        }
        src.push_str("fn main() {\n");
        for i in 0..pairs.len() {
            src.push_str(&format!("    println(f{i}())\n"));
        }
        src.push_str("}\n");
        for tier in [OptTier::O0, OptTier::O2] {
            let tag = format!("ovw_{name}_{tier:?}_{}", std::process::id());
            let dir = std::env::temp_dir();
            let sp = dir.join(format!("{tag}.gld"));
            let bp = dir.join(format!("{tag}.bin"));
            std::fs::write(&sp, &src).expect("write native src");
            golda::compile_file_to_path_with_options(
                &sp,
                &bp,
                TargetOs::LinuxX86_64,
                CpuFeatures::baseline(),
                tier,
                None,
            )
            .unwrap_or_else(|e| panic!("native compile {name} {tier:?}: {}", e.replace('\u{1b}', "")));
            let mut attempt = 0;
            let out = loop {
                match std::process::Command::new(&bp).output() {
                    Ok(o) => break o,
                    Err(e) if e.raw_os_error() == Some(26) && attempt < 50 => {
                        attempt += 1;
                        std::thread::sleep(std::time::Duration::from_millis(20));
                    }
                    Err(e) => panic!("native run {name} {tier:?}: {e}"),
                }
            };
            let _ = std::fs::remove_file(&sp);
            let _ = std::fs::remove_file(&bp);
            assert!(out.status.success(), "native {name} {tier:?} exit {:?}", out.status.code());
            let lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(|s| s.trim().to_string())
                .collect();
            assert_eq!(lines, expected, "native {name} {tier:?}");
        }
    }
}

/// VM replay: the new FpIntrinsic tags 18-21 are additive in the v3
/// byte format (precedent #274 tags 16/17). A prepared program using
/// the wrapping/saturating forms round-trips through to_bytes /
/// from_bytes and replays identically; truncated input is rejected.
#[test]
fn vm_replay_roundtrip_new_tags() {
    let p = golda::compile_to_sir_with_tier(SRC_HELPERS, OptTier::O0)
        .unwrap_or_else(|e| panic!("compile helpers: {}", e.replace('\u{1b}', "")));
    let prep = PreparedProgram::new(&p).expect("prepare");
    let bytes = prep.to_bytes();
    let back = PreparedProgram::from_bytes(&bytes).expect("decode replay bytes");
    for (name, a, b) in [
        ("wadd", i64::MAX, 1),
        ("wsub", i64::MIN, 1),
        ("wmul", i64::MIN, -1),
        ("oadd", i64::MIN, -1),
        ("osub", 0, i64::MIN),
        ("omul", i64::MIN, -1),
        ("sadd", i64::MAX, i64::MAX),
        ("ssub", i64::MIN, 1),
    ] {
        let want = spec(name, a, b);
        let mut f1 = 1_000_000usize;
        let direct = prep.execute(name, &[Value::Int(a), Value::Int(b)], &mut f1, &mut Scratch::default());
        let mut f2 = 1_000_000usize;
        let replayed = back.execute(name, &[Value::Int(a), Value::Int(b)], &mut f2, &mut Scratch::default());
        assert_eq!(direct, Ok(Value::Int(want)), "replay direct {name}({a},{b})");
        assert_eq!(replayed, direct, "replay roundtrip {name}({a},{b})");
    }
    assert!(PreparedProgram::from_bytes(&[]).is_err(), "empty replay rejected");
    assert!(PreparedProgram::from_bytes(&bytes[..4]).is_err(), "truncated replay rejected");
}
