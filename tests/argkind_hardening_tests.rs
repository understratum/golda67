#![forbid(unsafe_code)]
//! P1 slice: `ArgKind::NominalStruct` (SretBorrow) and `ArgKind::Scalar` (SharedBorrow).
//!
//! Before this slice both members accepted `ArgKind::Any`, and `sir_lifetime.rs`
//! had `unreachable!()` on the operand shape. Malformed SIR therefore panicked
//! instead of producing a named diagnostic. Every case below must return E0901.
//! None of these programs can be written in source: the frontend only builds
//! these borrows over struct/scalar locals.

use golda::ast::{CompiledProgram, Interval, LocalSlot, OptTier, SirExpr, SirStmt, Type};
use golda::intrinsic_contracts::ArgKind;
use golda::stdlib::StdFn;

fn base_with_struct() -> CompiledProgram {
    golda::compile_to_sir_with_tier(
        "struct P { a: int, b: int }\nfn main() -> int {\n    return 0\n}\n",
        OptTier::O0,
    )
    .expect("base program compiles")
}

/// `main` with the given locals and statements in front of `return 0`.
fn with_body(prefix: Vec<SirStmt>, locals: Vec<LocalSlot>) -> CompiledProgram {
    let mut p = base_with_struct();
    let mut body = prefix;
    body.push(SirStmt::Return(Some(SirExpr::Int(0))));
    p.funcs[0].locals = locals;
    p.funcs[0].body = body;
    p
}

fn int_local(name: &str) -> LocalSlot {
    LocalSlot { name: name.into(), ty: Type::Int(Interval::full_i64()), qword_count: 1 }
}

fn struct_local(name: &str) -> LocalSlot {
    LocalSlot { name: name.into(), ty: Type::Struct("P".into()), qword_count: 2 }
}

fn expect_e0901(p: &CompiledProgram, what: &str) {
    let e = golda::sir_verify::verify_program(p).expect_err(&format!("{what} must be rejected"));
    assert_eq!(e.code, "E0901", "{what}: {} ({})", e.title, e.code);
}

#[test]
fn sret_borrow_of_a_scalar_local_is_e0901_not_a_panic() {
    let p = with_body(
        vec![
            SirStmt::Let { slot: 0, init: SirExpr::Int(3) },
            SirStmt::Expr(SirExpr::StdCall { func: StdFn::SretBorrow, args: vec![SirExpr::Var(0)] }),
        ],
        vec![int_local("x")],
    );
    expect_e0901(&p, "SretBorrow of an int local");
}

#[test]
fn sret_borrow_of_a_literal_is_e0901_not_a_panic() {
    let p = with_body(
        vec![SirStmt::Expr(SirExpr::StdCall { func: StdFn::SretBorrow, args: vec![SirExpr::Int(1)] })],
        vec![],
    );
    expect_e0901(&p, "SretBorrow of a literal");
}

#[test]
fn shared_borrow_of_a_struct_local_is_e0901() {
    let p = with_body(
        vec![SirStmt::Expr(SirExpr::StdCall { func: StdFn::SharedBorrow, args: vec![SirExpr::Var(0)] })],
        vec![struct_local("s")],
    );
    expect_e0901(&p, "SharedBorrow of a struct local");
}

#[test]
fn shared_borrow_of_a_non_local_operand_is_e0901_not_a_panic() {
    let p = with_body(
        vec![SirStmt::Expr(SirExpr::StdCall { func: StdFn::SharedBorrow, args: vec![SirExpr::Int(1)] })],
        vec![],
    );
    expect_e0901(&p, "SharedBorrow of a literal");
}

#[test]
fn sret_borrow_of_a_string_local_is_e0901() {
    let p = with_body(
        vec![SirStmt::Expr(SirExpr::StdCall { func: StdFn::SretBorrow, args: vec![SirExpr::Var(0)] })],
        vec![LocalSlot { name: "s".into(), ty: Type::Str, qword_count: 2 }],
    );
    expect_e0901(&p, "SretBorrow of a str local");
}

#[test]
fn arg_kinds_match_the_frontend_domains() {
    assert!(ArgKind::NominalStruct.accepts_type(&Type::Struct("P".into())));
    assert!(!ArgKind::NominalStruct.accepts_type(&Type::Int(Interval::full_i64())));
    assert!(!ArgKind::NominalStruct.accepts_type(&Type::Str));

    assert!(ArgKind::Scalar.accepts_type(&Type::Int(Interval::full_i64())));
    assert!(ArgKind::Scalar.accepts_type(&Type::Bool));
    assert!(ArgKind::Scalar.accepts_type(&Type::float()));
    assert!(!ArgKind::Scalar.accepts_type(&Type::Struct("P".into())));
    assert!(!ArgKind::Scalar.accepts_type(&Type::Str));
}

#[test]
fn borrow_members_declare_the_new_operand_kinds() {
    assert_eq!(StdFn::SretBorrow.signature().arguments, &[ArgKind::NominalStruct]);
    assert_eq!(StdFn::SharedBorrow.signature().arguments, &[ArgKind::Scalar]);
    assert_eq!(StdFn::SretBorrow.group_schema().expect("member").operands, &[ArgKind::NominalStruct]);
    assert_eq!(StdFn::SharedBorrow.group_schema().expect("member").operands, &[ArgKind::Scalar]);
}
