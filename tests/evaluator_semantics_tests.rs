#![forbid(unsafe_code)]
//! Evaluator slice 1 (audit `docs/coordinator_read_only_audit.md`
//! findings 2/4/5 + bounds/load table; decisions D2/D4/D5): one
//! semantics across the four evaluators -- trust (capsule oracle),
//! reference_eval (tree), memory_oracle (concrete machine), oracle_vm
//! (bytecode) -- for lazy Select/SafeGetOr, trapping Div/Rem with
//! total SafeDiv, exactly-once ForRange end, and bounds/load errors.
//!
//! Parity matrix (X = expected outcome per engine; U = Unsupported,
//! E = the trapped error class; memory Invalid is the E/U-distinct
//! concrete counterpart of reference Bounds/ZeroDivisor/Overflow):
//! all value rows agree exactly; all trapping rows error in every
//! engine that supports the form -- never a fabricated 0/no-op.
//! Documented remaining divergences (zone limits, not fabrications):
//! - SliceFromArray shapes: reference/VM have no such zone
//!   (Unsupported); AllocBuf/SliceFromBuf shapes: trust has no
//!   buffer heap (Unsupported via its CTFE fallback miss).
//! - StrByteAt with a non-StrId-literal base: reference/VM scalar
//!   zones hold no string values -> Unsupported (distinguishable
//!   from the total -1).
//! - VM ForRange head re-evaluates `end` per iteration (its
//!   pre-existing fuel-parity layout; slice 1 scoped the caching
//!   fix to reference/trust -- see the mutation pin below and the
//!   fuel pin in tests/p6_oracle_coverage_tests.rs).

use golda::ast::{
    BinOp, CompiledProgram, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, Type,
};
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{self, EvalError, Value as RefValue};
use golda::span::Span;
use golda::stdlib::StdFn;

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
    SirExpr::Binary {
        op,
        lhs: Box::new(l),
        rhs: Box::new(r),
        lhs_iv: iv(),
        rhs_iv: iv(),
    }
}
fn let_stmt(slot: usize, init: SirExpr) -> SirStmt {
    SirStmt::Let { slot, init }
}
fn assign(slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::Assign { slot, val }
}
fn ret_stmt(e: SirExpr) -> SirStmt {
    SirStmt::Return(Some(e))
}
fn local_int(name: &str) -> LocalSlot {
    LocalSlot { name: name.to_string(), ty: Type::int(), qword_count: 1 }
}
fn local_arr(name: &str, n: usize) -> LocalSlot {
    LocalSlot {
        name: name.to_string(),
        ty: Type::Array(Box::new(Type::int()), n),
        qword_count: n,
    }
}
fn local_slice(name: &str) -> LocalSlot {
    LocalSlot {
        name: name.to_string(),
        ty: Type::Slice { elem: Box::new(Type::int()), mutable: true },
        qword_count: 2,
    }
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
fn prog(funcs: Vec<SirFunc>, strings: Vec<String>) -> CompiledProgram {
    CompiledProgram {
        funcs,
        strings,
        structs: Vec::new(),
        enums: Vec::new(),
        report: SuperoptReport::default(),
    }
}
fn expr_prog(e: SirExpr) -> CompiledProgram {
    prog(vec![func("main", Vec::new(), vec![ret_stmt(e)])], Vec::new())
}
fn arr_lit(slot: usize) -> SirExpr {
    SirExpr::ArrayLit { slot, elems: vec![int(10), int(20), int(30)] }
}
fn arr_prog(tail: Vec<SirStmt>) -> CompiledProgram {
    let mut body = vec![let_stmt(0, arr_lit(0))];
    body.extend(tail);
    prog(vec![func("main", vec![local_arr("a", 3)], body)], Vec::new())
}
fn slice_get(base: SirExpr, idx: SirExpr) -> SirExpr {
    SirExpr::StdCall {
        func: StdFn::SliceGet { elem_size: 8, signed: true, bits: 64, is_f32: false },
        args: vec![base, idx],
    }
}
fn slice_set(base: SirExpr, idx: SirExpr, val: SirExpr) -> SirStmt {
    SirStmt::Expr(SirExpr::StdCall {
        func: StdFn::SliceSet { elem_size: 8, is_f32: false },
        args: vec![base, idx, val],
    })
}
/// Shape A (trust/memory zone): slice from a stack array slot.
fn slice_a_prog(tail: Vec<SirStmt>) -> CompiledProgram {
    let mut body = vec![
        let_stmt(0, arr_lit(0)),
        let_stmt(
            1,
            SirExpr::StdCall {
                func: StdFn::SliceFromArray,
                args: vec![var(0), int(3)],
            },
        ),
    ];
    body.extend(tail);
    prog(
        vec![func("main", vec![local_arr("a", 3), local_slice("s")], body)],
        Vec::new(),
    )
}
/// Shape B (reference/VM/memory zone): slice from an owned buffer.
fn slice_b_prog(tail: Vec<SirStmt>) -> CompiledProgram {
    let mut body = vec![
        let_stmt(0, SirExpr::StdCall { func: StdFn::AllocBuf, args: vec![int(3)] }),
        let_stmt(
            1,
            SirExpr::StdCall { func: StdFn::SliceFromBuf, args: vec![var(0), int(3)] },
        ),
    ];
    body.extend(tail);
    prog(
        vec![func(
            "main",
            vec![
                LocalSlot { name: "b".to_string(), ty: Type::OwnedBuf, qword_count: 1 },
                local_slice("s"),
                local_int("r"),
            ],
            body,
        )],
        Vec::new(),
    )
}
fn strbyte_prog(idx: i64, via_var: bool) -> CompiledProgram {
    if via_var {
        prog(
            vec![func(
                "main",
                vec![LocalSlot {
                    name: "s".to_string(),
                    ty: Type::Str,
                    qword_count: 2,
                }],
                vec![
                    let_stmt(0, SirExpr::StrId(0)),
                    ret_stmt(SirExpr::StdCall {
                        func: StdFn::StrByteAt,
                        args: vec![var(0), int(idx)],
                    }),
                ],
            )],
            vec!["abc".to_string()],
        )
    } else {
        prog(
            vec![func(
                "main",
                Vec::new(),
                vec![ret_stmt(SirExpr::StdCall {
                    func: StdFn::StrByteAt,
                    args: vec![SirExpr::StrId(0), int(idx)],
                })],
            )],
            vec!["abc".to_string()],
        )
    }
}

/// Expected outcome class for one engine. For memory, `E` means
/// `OracleError::Invalid` (its concrete bounds/divisor vocabulary)
/// and `U` means `OracleError::Unsupported`.
#[derive(Debug, Clone)]
enum X {
    V(i64),
    E(EvalError),
    U,
}
use EvalError::{Bounds, Overflow, Unsupported, ZeroDivisor};
use X::{E, U, V};

fn check_row(label: &str, p: &CompiledProgram, t: X, r: X, m: X, v: X) {
    let out = golda::trust::eval_sir_program(p, 1_000_000);
    match t {
        V(x) => {
            assert_eq!(out.error, None, "{label}: trust error {:?}", out.error);
            assert_eq!(out.return_code, x, "{label}: trust rc");
        }
        E(e) => assert_eq!(out.error, Some(e), "{label}: trust error"),
        U => assert_eq!(out.error, Some(Unsupported), "{label}: trust unsupported"),
    }
    let rr = reference_eval::evaluate(p, "main", &[], &mut 1_000_000);
    match r {
        V(x) => assert_eq!(rr, Ok(RefValue::Int(x)), "{label}: reference"),
        E(e) => assert_eq!(rr, Err(e), "{label}: reference"),
        U => assert_eq!(rr, Err(Unsupported), "{label}: reference unsupported"),
    }
    let mm = golda::memory_oracle::execute(p, &[], golda::memory_oracle::Limits::default());
    match m {
        V(x) => assert_eq!(mm.map(|e| e.return_code), Ok(x), "{label}: memory"),
        E(_) => assert!(
            matches!(mm, Err(golda::memory_oracle::OracleError::Invalid(_))),
            "{label}: memory invalid, got {mm:?}"
        ),
        U => assert!(
            matches!(mm, Err(golda::memory_oracle::OracleError::Unsupported(_))),
            "{label}: memory unsupported, got {mm:?}"
        ),
    }
    let prep = PreparedProgram::new(p);
    let vv = prep.and_then(|pp| pp.execute("main", &[], &mut 1_000_000, &mut Scratch::default()));
    match v {
        V(x) => assert_eq!(vv, Ok(RefValue::Int(x)), "{label}: vm"),
        E(e) => assert_eq!(vv, Err(e), "{label}: vm"),
        U => assert_eq!(vv, Err(Unsupported), "{label}: vm unsupported"),
    }
}

#[test]
fn parity_matrix() {
    let zero = int(0);
    // Item 2: Div/Rem trap, SafeDiv total on both edges.
    check_row("div_zero", &expr_prog(bin(BinOp::Div, int(6), zero.clone())), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor));
    check_row("div_min_neg1", &expr_prog(bin(BinOp::Div, int(i64::MIN), int(-1))), E(Overflow), E(Overflow), E(Overflow), E(Overflow));
    check_row("rem_zero", &expr_prog(bin(BinOp::Rem, int(6), zero.clone())), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor));
    check_row("rem_min_neg1", &expr_prog(bin(BinOp::Rem, int(i64::MIN), int(-1))), E(Overflow), E(Overflow), E(Overflow), E(Overflow));
    check_row("safediv_zero", &expr_prog(bin(BinOp::SafeDiv, int(6), zero.clone())), V(0), V(0), V(0), V(0));
    check_row("safediv_min_neg1", &expr_prog(bin(BinOp::SafeDiv, int(i64::MIN), int(-1))), V(0), V(0), V(0), V(0));
    check_row("div_normal", &expr_prog(bin(BinOp::Div, int(-7), int(2))), V(-3), V(-3), V(-3), V(-3));
    check_row("rem_normal", &expr_prog(bin(BinOp::Rem, int(-7), int(2))), V(-1), V(-1), V(-1), V(-1));

    // Item 1: Select lazy -- untaken div-by-zero is NOT an error.
    let sel = |cond: bool| SirExpr::Select {
        cond: Box::new(SirExpr::Bool(cond)),
        then_val: Box::new(int(7)),
        else_val: Box::new(bin(BinOp::Div, int(1), int(0))),
    };
    check_row("select_untaken_div0", &expr_prog(sel(true)), V(7), V(7), V(7), V(7));
    check_row("select_taken_else_div0", &expr_prog(sel(false)), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor));
    // SafeGetOr lazy fallback.
    let sgo = |idx: i64| SirExpr::SafeGetOr {
        base_slot: 0,
        len: 3,
        idx: Box::new(int(idx)),
        fallback: Box::new(bin(BinOp::Div, int(1), int(0))),
    };
    check_row("safegator_hit_fallback_div0_skipped", &arr_prog(vec![ret_stmt(sgo(1))]), V(20), V(20), V(20), V(20));
    check_row("safegator_miss_fallback_div0_errors", &arr_prog(vec![ret_stmt(sgo(9))]), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor));

    // Item 4: Index bounds (expr + assign).
    let idxe = |i: i64| SirExpr::Index { base_slot: 0, idx: Box::new(int(i)), elem_size: 8 };
    check_row("index_ok", &arr_prog(vec![ret_stmt(idxe(1))]), V(20), V(20), V(20), V(20));
    check_row("index_oob_hi", &arr_prog(vec![ret_stmt(idxe(5))]), E(Bounds), E(Bounds), E(Bounds), E(Bounds));
    check_row("index_oob_neg", &arr_prog(vec![ret_stmt(idxe(-1))]), E(Bounds), E(Bounds), E(Bounds), E(Bounds));
    check_row(
        "indexassign_oob",
        &arr_prog(vec![
            SirStmt::IndexAssign { base_slot: 0, idx: int(5), val: int(99) },
            ret_stmt(int(10)),
        ]),
        E(Bounds), E(Bounds), E(Bounds), E(Bounds),
    );
    check_row(
        "indexassign_ok",
        &arr_prog(vec![
            SirStmt::IndexAssign { base_slot: 0, idx: int(1), val: int(99) },
            ret_stmt(idxe(1)),
        ]),
        V(99), V(99), V(99), V(99),
    );

    // Item 4: SliceGet/SliceSet bounds, shape A (SliceFromArray zone:
    // trust+memory; reference/VM Unsupported -- no such zone there).
    check_row("sliceggetA_ok", &slice_a_prog(vec![ret_stmt(slice_get(var(1), int(1)))]), V(20), U, V(20), U);
    check_row("sliceggetA_oob", &slice_a_prog(vec![ret_stmt(slice_get(var(1), int(5)))]), E(Bounds), U, E(Bounds), U);
    check_row(
        "slicesetA_ok",
        &slice_a_prog(vec![
            slice_set(var(1), int(1), int(99)),
            ret_stmt(slice_get(var(1), int(1))),
        ]),
        V(99), U, V(99), U,
    );
    check_row(
        "slicesetA_oob",
        &slice_a_prog(vec![
            slice_set(var(1), int(5), int(99)),
            ret_stmt(int(0)),
        ]),
        E(Bounds), U, E(Bounds), U,
    );

    // Shape B (AllocBuf/SliceFromBuf zone: reference+VM+memory;
    // trust has no buffer heap -> Unsupported).
    let free_and_ret = |get_idx: i64| {
        vec![
            let_stmt(2, slice_get(var(1), int(get_idx))),
            SirStmt::Expr(SirExpr::StdCall { func: StdFn::FreeBuf, args: vec![var(0)] }),
            ret_stmt(var(2)),
        ]
    };
    check_row(
        "sliceggetB_ok",
        &slice_b_prog({
            let mut t = vec![slice_set(var(1), int(1), int(42))];
            t.extend(free_and_ret(1));
            t
        }),
        U, V(42), V(42), V(42),
    );
    check_row("sliceggetB_oob", &slice_b_prog(free_and_ret(3)), U, E(Bounds), E(Bounds), E(Bounds));
    check_row(
        "slicesetB_oob",
        &slice_b_prog({
            let mut t = vec![slice_set(var(1), int(3), int(42))];
            t.extend(free_and_ret(0));
            t
        }),
        U, E(Bounds), E(Bounds), E(Bounds),
    );

    // Item 4: StrByteAt total -1 (literal base: all engines; var base:
    // trust+memory only -- reference/VM Unsupported, distinguishable).
    check_row("strbyte_literal_ok", &strbyte_prog(1, false), V(98), V(98), V(98), V(98));
    check_row("strbyte_literal_oob", &strbyte_prog(5, false), V(-1), V(-1), V(-1), V(-1));
    check_row("strbyte_literal_neg", &strbyte_prog(-1, false), V(-1), V(-1), V(-1), V(-1));
    check_row("strbyte_var_ok", &strbyte_prog(1, true), V(98), U, V(98), U);
    check_row("strbyte_var_oob", &strbyte_prog(9, true), V(-1), U, V(-1), U);
}

/// Item 3: ForRange `end` is evaluated exactly once (after start,
/// cached) in trust/reference/memory. Mutation pin: the body writes
/// the bound slot to 100; a re-evaluating loop would run 100 times,
/// the cached loop runs exactly the initial 3. The VM head still
/// re-evaluates per check (documented divergence, slice-1 scope
/// names reference/trust): it runs 100 -- pinned here so the matrix
/// stays honest instead of silently agreeing.
#[test]
fn forrange_end_evaluated_once_mutation_pin() {
    let body = vec![
        let_stmt(0, int(3)),  // bound B
        let_stmt(1, int(0)),  // acc A
        SirStmt::ForRange {
            iter_slot: 2,
            start: int(0),
            end: var(0),
            body: vec![
                assign(1, bin(BinOp::Add, var(1), int(1))),
                assign(0, int(100)),
            ],
            is_parallel: false,
        },
        ret_stmt(var(1)),
    ];
    let p = prog(
        vec![func("main", vec![local_int("b"), local_int("a"), local_int("i")], body)],
        Vec::new(),
    );
    let out = golda::trust::eval_sir_program(&p, 1_000_000);
    assert_eq!((out.return_code, out.error), (3, None), "trust caches end");
    assert_eq!(
        reference_eval::evaluate(&p, "main", &[], &mut 1_000_000),
        Ok(RefValue::Int(3)),
        "reference caches end"
    );
    let mm = golda::memory_oracle::execute(&p, &[], golda::memory_oracle::Limits::default());
    assert_eq!(mm.map(|e| e.return_code), Ok(3), "memory caches end");
    let vv = PreparedProgram::new(&p)
        .and_then(|pp| pp.execute("main", &[], &mut 1_000_000, &mut Scratch::default()));
    assert_eq!(
        vv,
        Ok(RefValue::Int(100)),
        "VM re-evaluates end per head check (known VM-leg divergence)"
    );
}

/// Item 3, effect-order pin (trust stdout channel): start evaluates
/// before end, each exactly once -- including on an empty range.
/// Print-class calls are Unsupported in reference/memory/VM (scalar
/// zone), pinned as Unsupported there rather than silently skipped.
#[test]
fn forrange_start_then_end_once_effect_pin() {
    let mk = |end_ret: i64| {
        let p_s = func(
            "p_s",
            Vec::new(),
            vec![
                SirStmt::Expr(SirExpr::StdCall {
                    func: StdFn::Println,
                    args: vec![int(1), SirExpr::StrId(0)],
                }),
                ret_stmt(int(0)),
            ],
        );
        let p_e = func(
            "p_e",
            Vec::new(),
            vec![
                SirStmt::Expr(SirExpr::StdCall {
                    func: StdFn::Println,
                    args: vec![int(1), SirExpr::StrId(1)],
                }),
                ret_stmt(int(end_ret)),
            ],
        );
        let main = func(
            "main",
            vec![local_int("a"), local_int("i")],
            vec![
                let_stmt(0, int(0)),
                SirStmt::ForRange {
                    iter_slot: 1,
                    start: SirExpr::Call { func_name: "p_s".to_string(), args: vec![] },
                    end: SirExpr::Call { func_name: "p_e".to_string(), args: vec![] },
                    body: vec![assign(0, bin(BinOp::Add, var(0), int(1)))],
                    is_parallel: false,
                },
                ret_stmt(var(0)),
            ],
        );
        prog(vec![main, p_s, p_e], vec!["S".to_string(), "E".to_string()])
    };
    // Non-empty: S once, E once (cached), acc = 2.
    let p = mk(2);
    let out = golda::trust::eval_sir_program(&p, 1_000_000);
    assert_eq!(out.error, None);
    assert_eq!(out.return_code, 2);
    assert_eq!(out.stdout, "S\nE\n", "start->end order, end evaluated once");
    assert_eq!(
        reference_eval::evaluate(&p, "main", &[], &mut 1_000_000),
        Err(Unsupported),
        "reference: print-class calls are Unsupported in the scalar zone"
    );
    // Empty range: end still evaluated exactly once before the loop.
    let p0 = mk(0);
    let out0 = golda::trust::eval_sir_program(&p0, 1_000_000);
    assert_eq!(out0.error, None);
    assert_eq!(out0.return_code, 0);
    assert_eq!(out0.stdout, "S\nE\n", "end evaluated once even on empty range");
}
