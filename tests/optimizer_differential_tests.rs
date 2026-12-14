#![forbid(unsafe_code)]
//! Cross-tier and cross-target optimized SIR vs the unoptimized reference evaluator.
use golda::ast::{BinOp, Interval, OptTier, SirExpr, SirStmt, TargetOs};
use golda::cpu::CpuFeatures;
use golda::reference_eval::{self, Value};

// The independent scalar oracle does not yet implement LEA, which the backend
// pipeline introduces. Lower this test-only clone to wrapping scalar arithmetic;
// the actual optimized SIR is verified before normalization.
fn binary(op: BinOp, a: SirExpr, b: SirExpr) -> SirExpr {
    SirExpr::Binary { op, lhs: Box::new(a), rhs: Box::new(b), lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64() }
}
fn lower_expr(e: &mut SirExpr) {
    match e {
        SirExpr::Unary { expr, .. } => lower_expr(expr),
        SirExpr::Binary { lhs, rhs, .. } => { lower_expr(lhs); lower_expr(rhs); }
        SirExpr::Select { cond, then_val, else_val } => { lower_expr(cond); lower_expr(then_val); lower_expr(else_val); }
        SirExpr::Lea { base, index, scale, disp } => {
            if let Some(base) = base { lower_expr(base); }
            lower_expr(index);
            let scaled = binary(BinOp::Mul, (**index).clone(), SirExpr::Int(*scale as i64));
            let sum = if let Some(base) = base { binary(BinOp::Add, (**base).clone(), scaled) } else { scaled };
            *e = binary(BinOp::Add, sum, SirExpr::Int(*disp as i64));
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => for a in args { lower_expr(a); },
        _ => {}
    }
}
fn lower_stmts(stmts: &mut [SirStmt]) {
    for stmt in stmts {
        match stmt {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init) | SirStmt::Return(Some(init)) => lower_expr(init),
            SirStmt::If { cond, then_body, else_body } => { lower_expr(cond); lower_stmts(then_body); lower_stmts(else_body); }
            SirStmt::While { cond, body } => { lower_expr(cond); lower_stmts(body); }
            _ => {}
        }
    }
}

#[test]
fn optimized_sir_agrees_with_unoptimized_reference_on_scalar_inputs() {
    let programs = [
        "pure fn f(a: int, b: int) -> int { let x = (a + 7) * (b + 3); let y = (b + 3) * (a + 7); return x + y + (a - b) } fn main() -> int { return f(5, 2) }",
        "pure fn f(a: int, b: int) -> int { let x = (a * 5) + b; let y = (b + (a * 5)); return (x ^ y) + ((a & b) | (a ^ b)) } fn main() -> int { return f(5, 2) }",
        "pure fn f(a: int, b: int) -> int { let mut x = a; let mut i = 0; while i < 4 { x = x + b + i; i += 1 } return x } fn main() -> int { return f(5, 2) }",
        "pure fn f(a: int, b: int) -> int { if a > b { return ((a + b) * 3) - b } else { return ((b + a) * 3) - a } } fn main() -> int { return f(5, 2) }",
    ];
    let tiers = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];
    let targets = [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64];
    for (case, src) in programs.iter().enumerate() {
        for target in targets {
            let before = golda::frontend::SinglePassCompiler::new(src, target).compile_unoptimized().unwrap();
            golda::sir_verify::verify_program(&before).unwrap();
            golda::sir_verify::verify_target(&before, target).unwrap();
            for tier in tiers {
                let after = golda::compile_source_with_options(src, target, CpuFeatures::baseline(), tier, None)
                    .unwrap_or_else(|e| panic!("case {case}, {target:?} {tier:?}: {} {}", e.code, e.title));
                golda::sir_verify::verify_program(&after.program).unwrap();
                golda::sir_verify::verify_target(&after.program, target).unwrap();
                let mut oracle_view = after.program.clone();
                for function in &mut oracle_view.funcs { lower_stmts(&mut function.body); }
                for a in [-10, -1, 0, 1, 5, 10] { for b in [-5, -1, 0, 2, 7] {
                    let args = [Value::Int(a), Value::Int(b)];
                    let expected = reference_eval::evaluate(&before, "f", &args, &mut 10000);
                    let actual = reference_eval::evaluate(&oracle_view, "f", &args, &mut 10000);
                    assert!(expected.is_ok(), "unsupported oracle: {case} {a} {b} {expected:?}");
                    assert_eq!(expected, actual, "case {case} {target:?} {tier:?} inputs {a}, {b}");
                }}
            }
        }
    }
}

#[test]
fn baremetal_uart_helper_has_correct_register_encodings_and_empty_write_guard() {
    let src = "fn main() -> int { print(\"\"); println(\"ok\"); return 0 }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, TargetOs::BareMetalX86_64, CpuFeatures::baseline(), tier, None).unwrap();
        golda::sir_verify::verify_program(&artifact.program).unwrap();
        golda::sir_verify::verify_target(&artifact.program, TargetOs::BareMetalX86_64).unwrap();
        let code = &artifact.bytes;
        assert!(code.windows(12).any(|w| w == [0x49,0x89,0xf4, 0x49,0x89,0xd5, 0x4d,0x85,0xed, 0x74,0x1d, 0x66]), "missing UART pointer/length setup or empty guard for {tier:?}");
        assert!(code.windows(4).any(|w| w == [0x41,0x8a,0x04,0x24]), "missing UART r12 byte load for {tier:?}");
        assert!(code.windows(3).any(|w| w == [0x4d,0x85,0xed]), "missing UART r13 length test for {tier:?}");
    }
}
