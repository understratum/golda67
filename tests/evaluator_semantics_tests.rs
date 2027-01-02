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
//! - DivOr/ModOr (slice 2 + theme B): total+lazy in all four
//!   engines -- the fallback evaluates only on the trapping
//!   edges (b == 0, MIN/-1). Trust was eager-CTFE (pinned
//!   divergence: trapping fallback on a valid divisor errored
//!   in trust only); theme B made the trust delegate lazy.
//!   Wrong arity: Arity in all four engines (residuals package
//!   T4; was trust Unsupported via the CTFE delegate -- measured
//!   on the arity-2 row `divor_arity2`/`modor_arity2` below).
//! - VM ForRange head re-evaluates `end` per iteration (its
//!   pre-existing fuel-parity layout; slice 1 scoped the caching
//!   fix to reference/trust -- see the mutation pin below and the
//!   fuel pin in tests/p6_oracle_coverage_tests.rs).

use golda::ast::{
    BinOp, CompiledProgram, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, Type,
};
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{self, EvalError, Observation, Value as RefValue};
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
    /// R1/C2: explicit resource-limit class (reference/VM
    /// EvalError::ResourceLimit; memory OracleError::ResourceLimit;
    /// trust error Some(ResourceLimit)).
    RL,
}
use EvalError::{Bounds, Overflow, Unsupported, ZeroDivisor};
use X::{E, RL, U, V};

fn check_row(label: &str, p: &CompiledProgram, t: X, r: X, m: X, v: X) {
    let out = golda::trust::eval_sir_program(p, 1_000_000);
    match t {
        V(x) => {
            assert_eq!(out.error, None, "{label}: trust error {:?}", out.error);
            assert_eq!(out.return_code, x, "{label}: trust rc");
        }
        E(e) => assert_eq!(out.error, Some(e), "{label}: trust error"),
        U => assert_eq!(out.error, Some(Unsupported), "{label}: trust unsupported"),
        RL => assert_eq!(out.error, Some(EvalError::ResourceLimit), "{label}: trust resource limit"),
    }
    let rr = reference_eval::evaluate(p, "main", &[], &mut 1_000_000);
    match r {
        V(x) => assert_eq!(rr, Ok(RefValue::Int(x)), "{label}: reference"),
        E(e) => assert_eq!(rr, Err(e), "{label}: reference"),
        U => assert_eq!(rr, Err(Unsupported), "{label}: reference unsupported"),
        RL => assert_eq!(rr, Err(EvalError::ResourceLimit), "{label}: reference resource limit"),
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
        RL => assert!(
            matches!(mm, Err(golda::memory_oracle::OracleError::ResourceLimit)),
            "{label}: memory resource limit, got {mm:?}"
        ),
    }
    let prep = PreparedProgram::new(p);
    let vv = prep.and_then(|pp| pp.execute("main", &[], &mut 1_000_000, &mut Scratch::default()));
    match v {
        V(x) => assert_eq!(vv, Ok(RefValue::Int(x)), "{label}: vm"),
        E(e) => assert_eq!(vv, Err(e), "{label}: vm"),
        U => assert_eq!(vv, Err(Unsupported), "{label}: vm unsupported"),
        RL => assert_eq!(vv, Err(EvalError::ResourceLimit), "{label}: vm resource limit"),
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

    // Slice 2 (audit finding 5): DivOr/ModOr total with LAZY
    // fallback. Theme B: trust is lazy too (its CTFE delegate
    // path no longer evaluates the fallback on a valid
    // divisor). Pin shift measured before updating: with the
    // lazy special-case in trust::eval_expr, the two
    // *_valid_fb_div0_not_executed rows flipped trust
    // ZeroDivisor -> V(5)/V(1) (probe assertion left=None,
    // right=Some(ZeroDivisor)); the edge rows stay
    // ZeroDivisor everywhere (fallback taken and trapping).
    let div_or = |a: SirExpr, b: SirExpr, fb: SirExpr| SirExpr::StdCall {
        func: StdFn::DivOr,
        args: vec![a, b, fb],
    };
    let mod_or = |a: SirExpr, b: SirExpr, fb: SirExpr| SirExpr::StdCall {
        func: StdFn::ModOr,
        args: vec![a, b, fb],
    };
    let div0 = || bin(BinOp::Div, int(1), int(0));
    check_row("divor_zero_fb42", &expr_prog(div_or(int(10), int(0), int(42))), V(42), V(42), V(42), V(42));
    check_row("divor_min_neg1_fb42", &expr_prog(div_or(int(i64::MIN), int(-1), int(42))), V(42), V(42), V(42), V(42));
    check_row("divor_valid_fb42", &expr_prog(div_or(int(10), int(2), int(42))), V(5), V(5), V(5), V(5));
    check_row("divor_valid_fb_div0_not_executed", &expr_prog(div_or(int(10), int(2), div0())), V(5), V(5), V(5), V(5));
    check_row("divor_zero_fb_div0_taken", &expr_prog(div_or(int(10), int(0), div0())), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor));
    check_row("divor_min_fb_div0_taken", &expr_prog(div_or(int(i64::MIN), int(-1), div0())), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor));
    check_row("modor_zero_fb42", &expr_prog(mod_or(int(10), int(0), int(42))), V(42), V(42), V(42), V(42));
    check_row("modor_min_neg1_fb42", &expr_prog(mod_or(int(i64::MIN), int(-1), int(42))), V(42), V(42), V(42), V(42));
    check_row("modor_valid_fb42", &expr_prog(mod_or(int(10), int(3), int(42))), V(1), V(1), V(1), V(1));
    check_row("modor_valid_fb_div0_not_executed", &expr_prog(mod_or(int(10), int(3), div0())), V(1), V(1), V(1), V(1));
    check_row("modor_zero_fb_div0_taken", &expr_prog(mod_or(int(10), int(0), div0())), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor), E(ZeroDivisor));
    // T4 (residuals package): trust arity != 3 measured as
    // Unsupported (CTFE delegate fall-through, rc=-1 path) while
    // reference/memory/VM return Arity. The trust special-case
    // now returns EvalError::Arity before the eager sweep, so
    // all four engines agree.
    check_row(
        "divor_arity2",
        &expr_prog(SirExpr::StdCall { func: StdFn::DivOr, args: vec![int(10), int(0)] }),
        E(EvalError::Arity), E(EvalError::Arity), E(EvalError::Arity), E(EvalError::Arity),
    );
    check_row(
        "modor_arity2",
        &expr_prog(SirExpr::StdCall { func: StdFn::ModOr, args: vec![int(10), int(0)] }),
        E(EvalError::Arity), E(EvalError::Arity), E(EvalError::Arity), E(EvalError::Arity),
    );
    check_row(
        "divor_arity4",
        &expr_prog(SirExpr::StdCall { func: StdFn::DivOr, args: vec![int(10), int(2), int(42), int(1)] }),
        E(EvalError::Arity), E(EvalError::Arity), E(EvalError::Arity), E(EvalError::Arity),
    );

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
    // all four engines since the buf-lifecycle slice; slice writes
    // copy back into the caller array slot).
    check_row("sliceggetA_ok", &slice_a_prog(vec![ret_stmt(slice_get(var(1), int(1)))]), V(20), V(20), V(20), V(20));
    check_row("sliceggetA_oob", &slice_a_prog(vec![ret_stmt(slice_get(var(1), int(5)))]), E(Bounds), E(Bounds), E(Bounds), E(Bounds));
    check_row(
        "slicesetA_ok",
        &slice_a_prog(vec![
            slice_set(var(1), int(1), int(99)),
            ret_stmt(slice_get(var(1), int(1))),
        ]),
        V(99), V(99), V(99), V(99),
    );
    check_row(
        "slicesetA_oob",
        &slice_a_prog(vec![
            slice_set(var(1), int(5), int(99)),
            ret_stmt(int(0)),
        ]),
        E(Bounds), E(Bounds), E(Bounds), E(Bounds),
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

    // P8: valid free-after-last-use control (the probe's c2) -- every
    // value engine returns the stored word (trust is Shape-B
    // Unsupported: no buffer heap model).
    check_row(
        "p8_free_after_last_use_ok",
        &slice_b_prog(vec![
            slice_set(var(1), int(0), int(42)),
            let_stmt(2, slice_get(var(1), int(0))),
            SirStmt::Expr(SirExpr::StdCall { func: StdFn::FreeBuf, args: vec![var(0)] }),
            ret_stmt(var(2)),
        ]),
        U, V(42), V(42), V(42),
    );
    // P8: use-after-free of a plain VALUE after its owner freed --
    // the value still propagates everywhere (no heap deref), so
    // the result is the stored word. Documents: invalidation is
    // at heap accesses, not a provenance poison on values.
    check_row(
        "p8_plain_value_after_free_ok",
        &slice_b_prog(vec![
            slice_set(var(1), int(0), int(42)),
            let_stmt(2, slice_get(var(1), int(0))),
            SirStmt::Expr(SirExpr::StdCall { func: StdFn::FreeBuf, args: vec![var(0)] }),
            ret_stmt(var(2)),
        ]),
        U, V(42), V(42), V(42),
    );
    // Item 4: StrByteAt total -1 (literal base: all engines; var base:
    // trust+memory only -- reference/VM Unsupported, distinguishable).
    check_row("strbyte_literal_ok", &strbyte_prog(1, false), V(98), V(98), V(98), V(98));
    check_row("strbyte_literal_oob", &strbyte_prog(5, false), V(-1), V(-1), V(-1), V(-1));
    check_row("strbyte_literal_neg", &strbyte_prog(-1, false), V(-1), V(-1), V(-1), V(-1));
    check_row("strbyte_var_ok", &strbyte_prog(1, true), V(98), U, V(98), U);
    check_row("strbyte_var_oob", &strbyte_prog(9, true), V(-1), U, V(-1), U);
}

/// P8: prologue where the owner is freed BEFORE the tail runs
/// (use-after-free matrix); the tail dereferences/sub-slices the
/// dangling view or misuses the heap handle.
fn slice_b_freed_prog(tail: Vec<SirStmt>) -> CompiledProgram {
    let mut body = vec![
        let_stmt(0, SirExpr::StdCall { func: StdFn::AllocBuf, args: vec![int(3)] }),
        let_stmt(
            1,
            SirExpr::StdCall { func: StdFn::SliceFromBuf, args: vec![var(0), int(3)] },
        ),
        slice_set(var(1), int(0), int(42)),
        SirStmt::Expr(SirExpr::StdCall { func: StdFn::FreeBuf, args: vec![var(0)] }),
    ];
    body.extend(tail);
    prog(
        vec![func(
            "main",
            vec![
                LocalSlot { name: "b".to_string(), ty: Type::OwnedBuf, qword_count: 1 },
                local_slice("s"),
                local_int("r"),
                local_int("q"),
                local_int("z"),
            ],
            body,
        )],
        Vec::new(),
    )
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
        Ok(RefValue::Int(3)),
        "VM caches end in a hidden local (evaluated once, like the other engines)"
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

fn array_writes(obs: &[Observation]) -> Vec<i64> {
    obs.iter()
        .filter_map(|o| match o {
            Observation::ArrayWrite { value: RefValue::Int(x), .. } => Some(*x),
            _ => None,
        })
        .collect()
}

/// DivOr lazy-fallback effect order (slice 2): a and b evaluate
/// left-to-right; the fallback (a call writing a marker through an
/// array observation) executes iff the divisor is an edge (0 here),
/// and never on a valid divisor. Pinned via ArrayWrite observation
/// sequences in reference/memory/VM; trust cannot enter this shape
/// (array-by-value zone limit, Type before DivOr -- re-measured
/// unchanged under theme B), so trust laziness is pinned by the
/// scalar-fallback matrix rows instead.
#[test]
fn divor_lazy_fallback_effect_order() {
    let bump = SirFunc {
        name: "bump".to_string(),
        params: vec![
            ("a".to_string(), Type::Array(Box::new(Type::int()), 1), 0),
            ("v".to_string(), Type::int(), 1),
        ],
        ret_ty: Type::int(),
        is_pure: false,
        is_async: false,
        locals: vec![local_arr("a", 1), local_int("v")],
        body: vec![
            SirStmt::IndexAssign { base_slot: 0, idx: int(0), val: var(1) },
            ret_stmt(var(1)),
        ],
        span: Span::default(),
    };
    let call_bump = |v: i64| SirExpr::Call {
        func_name: "bump".to_string(),
        args: vec![var(0), int(v)],
    };
    let mk = |bval: i64| {
        let main = func(
            "main",
            vec![local_arr("a", 1), local_int("x"), local_int("y"), local_int("r")],
            vec![
                let_stmt(0, SirExpr::ArrayLit { slot: 0, elems: vec![int(0)] }),
                let_stmt(1, call_bump(10)),
                let_stmt(2, call_bump(bval)),
                let_stmt(
                    3,
                    SirExpr::StdCall {
                        func: StdFn::DivOr,
                        args: vec![var(1), var(2), call_bump(42)],
                    },
                ),
                ret_stmt(var(3)),
            ],
        );
        prog(vec![main, bump.clone()], Vec::new())
    };
    // Edge (b == 0): fallback executes last -> writes [10, 0, 42], value 42.
    let p = mk(0);
    let rec = reference_eval::evaluate_observed(&p, "main", &[], &mut 1_000_000);
    assert_eq!(rec.outcome, Ok(RefValue::Int(42)), "reference edge outcome");
    assert_eq!(array_writes(&rec.observations), vec![10, 0, 42], "reference edge order");
    let mm = golda::memory_oracle::execute(&p, &[], golda::memory_oracle::Limits::default())
        .expect("memory edge");
    assert_eq!(mm.return_code, 42, "memory edge outcome");
    assert_eq!(array_writes(&mm.observations), vec![10, 0, 42], "memory edge order");
    let prep = PreparedProgram::new(&p).expect("vm prepare");
    let (vv, vobs) = prep.execute_observed("main", &[], &mut 1_000_000, &mut Scratch::default());
    assert_eq!(vv, Ok(RefValue::Int(42)), "vm edge outcome");
    assert_eq!(array_writes(&vobs), vec![10, 0, 42], "vm edge order");
    let out = golda::trust::eval_sir_program(&p, 1_000_000);
    // Trust zone limit (not DivOr), re-measured after theme B:
    // Call arguments scalarize array Vars (first element), so the
    // FIRST bump call already hits a Scalar slot -> Type error,
    // before the DivOr is ever evaluated. The pin is unchanged
    // (-1, Type); trust's DivOr laziness is pinned by the matrix
    // rows above (scalar trapping fallback on a valid divisor).
    assert_eq!((out.return_code, out.error), (-1, Some(EvalError::Type)), "trust zone: no array-by-value calls (precedes DivOr)");
    // Valid divisor (b == 2): fallback NOT executed -> writes [10, 2], value 5.
    let p2 = mk(2);
    let rec2 = reference_eval::evaluate_observed(&p2, "main", &[], &mut 1_000_000);
    assert_eq!(rec2.outcome, Ok(RefValue::Int(5)), "reference valid outcome");
    assert_eq!(array_writes(&rec2.observations), vec![10, 2], "reference: fallback skipped");
    let mm2 = golda::memory_oracle::execute(&p2, &[], golda::memory_oracle::Limits::default())
        .expect("memory valid");
    assert_eq!(mm2.return_code, 5, "memory valid outcome");
    assert_eq!(array_writes(&mm2.observations), vec![10, 2], "memory: fallback skipped");
    let prep2 = PreparedProgram::new(&p2).expect("vm prepare valid");
    let (vv2, vobs2) =
        prep2.execute_observed("main", &[], &mut 1_000_000, &mut Scratch::default());
    assert_eq!(vv2, Ok(RefValue::Int(5)), "vm valid outcome");
    assert_eq!(array_writes(&vobs2), vec![10, 2], "vm: fallback skipped");
    let out2 = golda::trust::eval_sir_program(&p2, 1_000_000);
    assert_eq!((out2.return_code, out2.error), (-1, Some(EvalError::Type)), "trust zone: same Type limit (precedes DivOr)");
}

/// Residuals package T3 (audit finding 5 residual): overflow
/// intrinsics parity. The runtime lowering was rewritten after
/// the audit (operands snapshotted exactly once; mul branched
/// around b==0 and MIN/-1). Measured parity across all four
/// engines on the runtime path (helper params, no comptime
/// fold), plus the constant path via the a6 native matrix.
/// Pins lock it; no divergence found, no code change.
#[test]
fn overflow_intrinsic_parity() {
    use golda::ast::OptTier;
    let helpers = "fn om(a: int, b: int) -> int { if @overflow_mul(a, b) { return 1 } return 0 }\nfn oa(a: int, b: int) -> int { if @overflow_add(a, b) { return 1 } return 0 }\nfn os(a: int, b: int) -> int { if @overflow_sub(a, b) { return 1 } return 0 }\n";
    let cases: Vec<(&str, i64)> = vec![
        ("om(5, 0)", 0),
        ("om(MAX_I64, 2)", 1),
        ("om(MIN_I64, -1)", 1),
        ("om(-3, 4)", 0),
        ("om(MIN_I64, 1)", 0),
        ("om(MAX_I64, 1)", 0),
        ("oa(MAX_I64, 1)", 1),
        ("oa(5, 3)", 0),
        ("oa(MIN_I64, -1)", 1),
        ("oa(MIN_I64, 0)", 0),
        ("os(MIN_I64, 1)", 1),
        ("os(5, 3)", 0),
        ("os(-1, MIN_I64)", 0),
        ("os(MAX_I64, -1)", 1),
    ];
    for (call, want) in cases {
        let src = format!("{helpers}fn main() -> int {{ return {call} }}");
        let p = golda::compile_to_sir_with_tier(&src, OptTier::O0)
            .unwrap_or_else(|e| panic!("{call}: compile failed: {e}"));
        check_row(&format!("overflow_{call}"), &p, V(want), V(want), V(want), V(want));
    }
    // Effectful operands evaluate exactly once (snapshot
    // lowering): two noisy prints, result false -> 0.
    let src = format!(
        "{helpers}fn noisy(x: int) -> int {{ println(x); return x }}\nfn main() -> int {{ if @overflow_mul(noisy(5), noisy(0)) {{ return 1 }} return 0 }}"
    );
    let p = golda::compile_to_sir_with_tier(&src, OptTier::O0).unwrap();
    // Trust stdout observes the prints (reference zone: host
    // println is Unsupported there -- measured; native
    // exactly-once order is pinned in a6_frontend_lowering_tests).
    let out = golda::trust::eval_sir_program(&p, 1_000_000);
    assert_eq!(out.error, None, "overflow effect shape: trust error");
    assert_eq!(out.return_code, 0, "overflow effect shape result");
    assert_eq!(out.stdout, "5\n0\n", "operands evaluated exactly once, in order");
}

/// P8 defense-in-depth matrix: raw SIR with an invalidated heap
/// view (owner freed / double-free / wrong-kind free / use after
/// free of the owner itself) must produce an explicit error in
/// every engine -- no panic, no silent success carrying a stale
/// value, no UB read. Was (pre-P8 probe): SliceSubslice on a
/// freed view returned Ok(sub-view) in reference/VM (fabricated
/// from a dead owner) -- now Type in both, matching memory's
/// retired-generation rejection. SliceLen on a freed view stays
/// Ok(3) in reference/VM/memory (metadata read, no deref --
/// reference arm matches Value::Slice len without a heap check;
/// was->now unchanged, pinned as actual). TryResizeBuf stays
/// Unsupported in all value engines (memory names it
/// "intrinsic TryResizeBuf" -- class asserted here,
/// exact text pinned in memory_oracle_tests).
#[test]
fn p8_use_after_free_stays_explicit() {
    // Every row: trust is Shape-B Unsupported (no buffer model);
    // memory Invalid is the E arm (class assertion; exact texts
    // pinned in memory_oracle_tests); reference/VM raise Type on
    // the dead heap entry. check_row runs each engine once; a
    // panic in any engine would fail the test (no catch_unwind
    // needed -- the row simply does not complete).
    let ty = || E(EvalError::Type);
    let subslice = |slot: usize| {
        let_stmt(
            slot,
            SirExpr::StdCall {
                func: StdFn::SliceSubslice { elem_size: 8 },
                args: vec![var(1), int(1), int(3)],
            },
        )
    };
    // SliceGet on freed owner.
    check_row(
        "p8_uaf_slice_get",
        &slice_b_freed_prog(vec![
            let_stmt(2, slice_get(var(1), int(0))),
            ret_stmt(var(2)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // SliceSet on freed owner.
    check_row(
        "p8_uaf_slice_set",
        &slice_b_freed_prog(vec![
            slice_set(var(1), int(0), int(43)),
            ret_stmt(var(2)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // Subslice then deref at a valid relative index.
    check_row(
        "p8_uaf_subslice_get",
        &slice_b_freed_prog(vec![
            subslice(5),
            let_stmt(2, slice_get(var(5), int(0))),
            ret_stmt(var(2)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // Subslice ONLY (no deref) -- THE P8 FIX SHAPE: pre-fix this
    // returned Ok(Int(0)) silently in reference/VM.
    check_row(
        "p8_uaf_subslice_only",
        &slice_b_freed_prog(vec![
            subslice(3),
            ret_stmt(var(3)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // SliceFromBuf on the freed owner (no deref).
    check_row(
        "p8_uaf_frombuf",
        &slice_b_freed_prog(vec![
            let_stmt(3, SirExpr::StdCall { func: StdFn::SliceFromBuf, args: vec![var(0), int(3)] }),
            ret_stmt(var(3)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // Double-free of the owner.
    check_row(
        "p8_double_free",
        &slice_b_freed_prog(vec![
            SirStmt::Expr(SirExpr::StdCall { func: StdFn::FreeBuf, args: vec![var(0)] }),
            ret_stmt(int(0)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // BufRead after free: the fallback (77) must NOT be returned --
    // invalidation precedes the bounds fallback (memory: retired
    // generation; ref/vm: Type on the dead entry -- read_word
    // checks liveness before the OOB arm).
    check_row(
        "p8_uaf_buf_read",
        &slice_b_freed_prog(vec![
            let_stmt(2, SirExpr::StdCall { func: StdFn::BufRead, args: vec![var(0), int(0), int(77)] }),
            ret_stmt(var(2)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // BufWrite after free.
    check_row(
        "p8_uaf_buf_write",
        &slice_b_freed_prog(vec![
            let_stmt(2, SirExpr::StdCall { func: StdFn::BufWrite, args: vec![var(0), int(0), int(43)] }),
            ret_stmt(var(2)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // BufLen after free.
    check_row(
        "p8_uaf_buf_len",
        &slice_b_freed_prog(vec![
            let_stmt(2, SirExpr::StdCall { func: StdFn::BufLen, args: vec![var(0)] }),
            ret_stmt(var(2)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // Wrong-kind free of the (already freed) owner slot: explicit
    // error everywhere (DmaFree on a Buffer-kind entry).
    check_row(
        "p8_wrong_kind_free",
        &slice_b_freed_prog(vec![
            SirStmt::Expr(SirExpr::StdCall { func: StdFn::DmaFree, args: vec![var(0)] }),
            ret_stmt(int(0)),
        ]),
        U, ty(), E(EvalError::Type), ty(),
    );
    // SliceLen on a freed view: metadata only, no deref -- stays
    // Ok(3) in all value engines (was->now: unchanged by the P8
    // subslice fix; pinned as actual; memory agrees).
    check_row(
        "p8_uaf_slice_len_metadata",
        &slice_b_freed_prog(vec![
            let_stmt(2, SirExpr::StdCall { func: StdFn::SliceLen, args: vec![var(1)] }),
            ret_stmt(var(2)),
        ]),
        U, V(3), V(3), V(3),
    );
    // TryResizeBuf on a freed owner (real 3-arg shape): explicit
    // error in the value engines -- no fabricated resized buffer,
    // no silently-kept old view. reference/vm: Type (dead entry,
    // the same class as freed BufLen above); memory names the
    // intrinsic Unsupported (class asserted here; exact text
    // pinned in memory_oracle_tests); trust Unsupported.
    check_row(
        "p8_resize_freed_owner",
        &prog(
            vec![func(
                "main",
                vec![
                    LocalSlot { name: "b".to_string(), ty: Type::OwnedBuf, qword_count: 1 },
                    local_slice("s"),
                    local_arr("st", 1),
                    local_slice("sts"),
                    local_int("r"),
                ],
                vec![
                    let_stmt(0, SirExpr::StdCall { func: StdFn::AllocBuf, args: vec![int(3)] }),
                    let_stmt(1, SirExpr::StdCall { func: StdFn::SliceFromBuf, args: vec![var(0), int(3)] }),
                    slice_set(var(1), int(0), int(42)),
                    SirStmt::Expr(SirExpr::StdCall { func: StdFn::FreeBuf, args: vec![var(0)] }),
                    let_stmt(2, SirExpr::ArrayLit { slot: 2, elems: vec![int(0)] }),
                    let_stmt(3, SirExpr::StdCall { func: StdFn::SliceFromArray, args: vec![var(2), int(1)] }),
                    let_stmt(4, SirExpr::StdCall { func: StdFn::TryResizeBuf, args: vec![var(0), int(6), var(3)] }),
                    ret_stmt(var(4)),
                ],
            )],
            Vec::new(),
        ),
        U, ty(), U, ty(),
    );
}

/// R1 (C5 oracle side + C2 limits): host primitives and
/// large-input/limit shapes have an explicit outcome in every
/// engine -- value, or the A2 error class -- never a panic, a
/// silent success, or an OOB fallback after invalidation.
/// A2 class map (was->now where R1 changed behavior):
/// - host prims (GetPid/FileExists/FileSize/ClockNs/Host*):
///   Unsupported in all four engines (memory names the
///   intrinsic). Arg traps inside an unsupported call differ
///   by engine (pinned actual): reference/VM short-circuit to
///   Unsupported without evaluating args; trust evaluates via
///   its delegate (ZeroDivisor surfaces); memory evaluates
///   args onto its stack first (Invalid surfaces).
/// - AllocBuf negative: Type (ref/vm) / Invalid (mem) -- the
///   established Type<->Invalid pair. Per-alloc cap 1M words
///   (ref/vm) vs memory bytes model: the window
///   (1M, 1Mi] words is ResourceLimit in ref/vm, Ok in memory
///   -- pinned actual. Cumulative total-ever cap 1,048,576
///   words (ref/vm HeapState, R1) == memory 8MiB used_bytes
///   (freeing does not refund either side): alloc-free-alloc
///   600k+600k is ResourceLimit everywhere (was: ref/vm Ok --
///   unbounded cumulative growth). AllocBuf(i64::MAX) is
///   ResourceLimit everywhere (was: memory Invalid
///   "allocation extent overflow").
/// - fuel: Fuel (ref/vm) / FuelExhausted (mem) / trust
///   halted_by_fuel=true with error None (its documented
///   inconclusive encoding; rc reads 0 -- callers must check
///   the flag).
/// - call depth: ResourceLimit (ref/vm/mem) vs Fuel (trust
///   CALL_DEPTH guard) -- pinned actual.
/// - expr/stmt nesting: ceilings differ (ref 64; mem/vm/trust
///   256 after R1). Was: trust/mem recursed unbounded --
///   100k-deep nesting aborted the host process (SIGABRT);
///   now explicit ResourceLimit. Nesting 200 pins the ref
///   ceiling divergence as actual.
#[test]
fn r1_host_primitives_and_limits() {
    let zero = SirExpr::Int(0);
    let _ = zero;
    // ---- host primitives: Unsupported everywhere ----
    let trap = bin(BinOp::Div, int(1), int(0));
    check_row("r1_host_getpid0", &expr_prog(call_of(StdFn::GetPid, vec![])), U, U, U, U);
    check_row("r1_host_getpid_arg", &expr_prog(call_of(StdFn::GetPid, vec![int(42)])), U, U, U, U);
    // Arg-trap order divergence (pinned actual, see header).
    check_row(
        "r1_host_getpid_trap_arg",
        &expr_prog(call_of(StdFn::GetPid, vec![trap])),
        E(ZeroDivisor), U, E(EvalError::Type), U,
    );
    let str_arg = |f: StdFn| {
        prog(
            vec![func("main", Vec::new(), vec![ret_stmt(call_of(f, vec![SirExpr::StrId(0)]))])],
            vec!["x".to_string()],
        )
    };
    check_row("r1_host_fileexists", &str_arg(StdFn::FileExists), U, U, U, U);
    check_row("r1_host_filesize", &str_arg(StdFn::FileSize), U, U, U, U);
    check_row("r1_host_clockns", &expr_prog(call_of(StdFn::ClockNs, vec![])), U, U, U, U);
    check_row("r1_host_socketopen", &expr_prog(call_of(StdFn::HostSocketOpen, vec![])), U, U, U, U);
    check_row("r1_host_nanosleep0", &expr_prog(call_of(StdFn::HostNanosleep, vec![int(0)])), U, U, U, U);

    // ---- alloc limits ----
    check_row("r1_alloc_neg", &r1_alloc_prog(-1, None, false), U, E(EvalError::Type), E(EvalError::Type), E(EvalError::Type));
    check_row("r1_alloc_zero", &r1_alloc_prog(0, None, false), U, V(0), V(0), V(0));
    check_row("r1_alloc_1m_ok", &r1_alloc_prog(1_000_000, None, false), U, V(1_000_000), V(1_000_000), V(1_000_000));
    // Per-alloc window (1M, 1Mi]: ref/vm ResourceLimit, memory Ok
    // (pinned actual -- memory's budget is bytes incl. locals).
    check_row("r1_alloc_1000001_window", &r1_alloc_prog(1_000_001, None, false), U, RL, V(1_000_001), RL);
    check_row("r1_alloc_1048577", &r1_alloc_prog(1_048_577, None, false), U, RL, RL, RL);
    check_row("r1_alloc_max", &r1_alloc_prog(i64::MAX, None, false), U, RL, RL, RL);
    // Cumulative total-ever cap, no refund on free (R1 fix shape;
    // was Ok in ref/vm).
    check_row("r1_alloc_cumulative_no_refund", &r1_alloc_prog(600_000, Some(600_000), true), U, RL, RL, RL);

    // ---- fuel (custom budgets; check_row fixes 1M) ----
    let tiny = expr_prog(bin(BinOp::Add, int(1), int(2)));
    assert_eq!(reference_eval::evaluate(&tiny, "main", &[], &mut 1usize), Err(EvalError::Fuel), "r1 fuel ref");
    let prep = PreparedProgram::new(&tiny).unwrap();
    assert_eq!(prep.execute("main", &[], &mut 1usize, &mut Scratch::default()), Err(EvalError::Fuel), "r1 fuel vm");
    assert_eq!(
        golda::memory_oracle::execute(&tiny, &[], golda::memory_oracle::Limits { steps: 1, bytes: 8 * 1024 * 1024, frames: 256 }),
        Err(golda::memory_oracle::OracleError::FuelExhausted),
        "r1 fuel mem"
    );
    let tout = golda::trust::eval_sir_program(&tiny, 1);
    assert!(tout.halted_by_fuel && tout.error.is_none(), "r1 fuel trust inconclusive encoding: {tout:?}");
    let loop_prog = prog(vec![func("main", vec![local_int("i"), local_int("s")], vec![
        let_stmt(1, int(0)),
        SirStmt::ForRange { iter_slot: 0, start: int(0), end: int(i64::MAX), body: vec![let_stmt(1, bin(BinOp::Add, var(1), int(1)))], is_parallel: false },
        ret_stmt(var(1)),
    ])], Vec::new());
    assert_eq!(reference_eval::evaluate(&loop_prog, "main", &[], &mut 1000usize), Err(EvalError::Fuel), "r1 loop fuel ref");
    assert_eq!(
        golda::memory_oracle::execute(&loop_prog, &[], golda::memory_oracle::Limits { steps: 1000, bytes: 8 * 1024 * 1024, frames: 256 }),
        Err(golda::memory_oracle::OracleError::FuelExhausted),
        "r1 loop fuel mem"
    );
    let tout = golda::trust::eval_sir_program(&loop_prog, 1000);
    assert!(tout.halted_by_fuel && tout.error.is_none(), "r1 loop fuel trust: {tout:?}");

    // ---- depth shapes (1M fuel via check_row) ----
    let rec = prog(vec![
        func("main", Vec::new(), vec![ret_stmt(SirExpr::Call { func_name: "f".into(), args: vec![] })]),
        func("f", Vec::new(), vec![ret_stmt(SirExpr::Call { func_name: "f".into(), args: vec![] })]),
    ], Vec::new());
    // trust CALL_DEPTH guard reports Fuel (pinned actual).
    check_row("r1_call_recursion_depth", &rec, E(EvalError::Fuel), RL, RL, RL);
    let nest = |n: usize| {
        let mut e = int(1);
        for _ in 0..n { e = bin(BinOp::Add, e, int(1)); }
        expr_prog(e)
    };
    // D2 (Agent-4): was RL in reference (ceiling 64, pinned
    // actual pre-D2); depth guards aligned to canon 256, so
    // nesting-200 now computes in ALL engines. Flip enumerated
    // in the D2 PR body.
    check_row("r1_nest200_now_value", &nest(200), V(201), V(201), V(201), V(201));
    // Beyond every ceiling: explicit ResourceLimit everywhere
    // (was: trust/mem unbounded recursion -> SIGABRT at 100k).
    check_row("r1_nest600", &nest(600), RL, RL, RL, RL);
    let mut body = vec![ret_stmt(int(42))];
    for _ in 0..600 {
        body = vec![SirStmt::If { cond: SirExpr::Bool(true), then_body: body, else_body: Vec::new() }];
    }
    let block_prog = prog(vec![func("main", Vec::new(), body)], Vec::new());
    check_row("r1_block600", &block_prog, RL, RL, RL, RL);
}

fn call_of(func: StdFn, args: Vec<SirExpr>) -> SirExpr {
    SirExpr::StdCall { func, args }
}

/// R1 alloc-limit shape: slots 0/1 OwnedBuf, 2 int. Allocates,
/// optionally frees the first before the second allocation,
/// reads BufLen of the last, frees everything (memory exit
/// discipline), returns the length.
fn r1_alloc_prog(n1: i64, n2: Option<i64>, free_between: bool) -> CompiledProgram {
    let mut body = vec![let_stmt(0, call_of(StdFn::AllocBuf, vec![int(n1)]))];
    let mut last = 0usize;
    if let Some(n2) = n2 {
        if free_between {
            body.push(SirStmt::Expr(call_of(StdFn::FreeBuf, vec![var(0)])));
        }
        body.push(let_stmt(1, call_of(StdFn::AllocBuf, vec![int(n2)])));
        last = 1;
    }
    body.push(let_stmt(2, call_of(StdFn::BufLen, vec![var(last)])));
    body.push(SirStmt::Expr(call_of(StdFn::FreeBuf, vec![var(last)])));
    if let Some(_) = n2 {
        if !free_between {
            body.push(SirStmt::Expr(call_of(StdFn::FreeBuf, vec![var(0)])));
        }
    }
    body.push(ret_stmt(var(2)));
    prog(
        vec![func(
            "main",
            vec![
                LocalSlot { name: "b".to_string(), ty: Type::OwnedBuf, qword_count: 1 },
                LocalSlot { name: "c".to_string(), ty: Type::OwnedBuf, qword_count: 1 },
                local_int("r"),
            ],
            body,
        )],
        Vec::new(),
    )
}

/// Agent-4 (C5, spec #272): runtime MulHi64/UMulHi64 parity.
/// Before (measured): reference_eval/oracle_vm/memory_oracle =
/// Unsupported on every runtime shape (trust already spec-exact);
/// now all four engines compute the spec value on the 121-pair
/// edge table (same VALS as tests/r2_mulhi_endian_cpu_tests.rs,
/// whose native O0-O3 == spec measurement is the native side of
/// this parity). Arity/type edges pinned actual per engine
/// convention: ref/vm strict (Arity/Type); memory prefix-reads
/// args (extra ignored, missing = Invalid("intrinsic arity"),
/// Bool is Word); trust lenient (missing arg reads 0).
/// cpu_has with a runtime string lowers in the FRONTEND to
/// Bool(false) in SIR (no cpu primitive reaches the evaluators);
/// the raw lowering shape pins to 0 everywhere.
#[test]
fn r1_mulhi_runtime_parity() {
    const VALS: [i64; 11] = [
        0, 1, -1, i64::MAX, i64::MIN, 2, 1 << 32, -(1 << 32), 0x7FFF_FFFF, -(1 << 31), 3_037_000_499,
    ];
    fn spec_s(a: i64, b: i64) -> i64 { ((a as i128 * b as i128) >> 64) as i64 }
    fn spec_u(a: i64, b: i64) -> i64 { (((a as u64 as u128) * (b as u64 as u128)) >> 64) as u64 as i64 }
    fn rt_prog(f: StdFn, a: i64, b: i64) -> CompiledProgram {
        prog(vec![func("main", vec![local_int("a"), local_int("b")], vec![
            let_stmt(0, int(a)),
            let_stmt(1, int(b)),
            ret_stmt(SirExpr::StdCall { func: f, args: vec![var(0), var(1)] }),
        ])], Vec::new())
    }
    for &a in &VALS {
        for &b in &VALS {
            let label_s = format!("r1_mulhi_rt_{a}_{b}");
            check_row(&label_s, &rt_prog(StdFn::MulHi64, a, b), V(spec_s(a, b)), V(spec_s(a, b)), V(spec_s(a, b)), V(spec_s(a, b)));
            let label_u = format!("r1_umulhi_rt_{a}_{b}");
            check_row(&label_u, &rt_prog(StdFn::UMulHi64, a, b), V(spec_u(a, b)), V(spec_u(a, b)), V(spec_u(a, b)), V(spec_u(a, b)));
        }
    }
    // Narrow-operand edge (#272): 255*255 high word is 0.
    check_row("r1_mulhi_narrow255", &rt_prog(StdFn::MulHi64, 255, 255), V(0), V(0), V(0), V(0));
    // Arity: strict ref/vm; memory prefix (missing = Invalid);
    // trust missing reads 0 -> mulhi(5, 0) = 0.
    let arity1 = prog(vec![func("main", Vec::new(), vec![ret_stmt(SirExpr::StdCall { func: StdFn::MulHi64, args: vec![int(5)] })])], Vec::new());
    check_row("r1_mulhi_arity1", &arity1, V(0), E(EvalError::Arity), E(EvalError::Type), E(EvalError::Arity));
    // Extra arg: ref/vm Arity; memory ignores extra (prefix),
    // umulhi(5,6)=0; trust reads first two, 0.
    let arity3 = prog(vec![func("main", Vec::new(), vec![ret_stmt(SirExpr::StdCall { func: StdFn::UMulHi64, args: vec![int(5), int(6), int(7)] })])], Vec::new());
    check_row("r1_umulhi_arity3", &arity3, V(0), E(EvalError::Arity), V(0), E(EvalError::Arity));
    // Type: Bool arg is Type in ref/vm; Word-coerced in memory/trust.
    let bool_arg = prog(vec![func("main", Vec::new(), vec![ret_stmt(SirExpr::StdCall { func: StdFn::MulHi64, args: vec![SirExpr::Bool(true), int(2)] })])], Vec::new());
    check_row("r1_mulhi_bool_arg", &bool_arg, V(0), E(EvalError::Type), V(0), E(EvalError::Type));
    // Trapping arg propagates in all engines (arg evaluation order).
    let trap = prog(vec![func("main", Vec::new(), vec![ret_stmt(SirExpr::StdCall { func: StdFn::MulHi64, args: vec![bin(BinOp::Div, int(1), int(0)), int(2)] })])], Vec::new());
    check_row("r1_mulhi_trap_arg", &trap, E(ZeroDivisor), E(ZeroDivisor), E(EvalError::Type), E(ZeroDivisor));
    // cpu_has runtime-string lowering (frontend Bool(false)):
    // no primitive reaches the evaluators; branch value is 0.
    let cpu_rt = prog(vec![func("main", Vec::new(), vec![
        SirStmt::If { cond: SirExpr::Bool(false), then_body: vec![ret_stmt(int(1))], else_body: Vec::new() },
        ret_stmt(int(0)),
    ])], Vec::new());
    check_row("r1_cpu_has_runtime_lowering", &cpu_rt, V(0), V(0), V(0), V(0));
}

/// D2/D3 (Agent-4): construct-depth boundaries aligned to the
/// verifier canon (#273 `sir` column). Measured before (raw SIR,
/// max Ok): reference unary/add/if 62, calls 60 with a Fuel
/// anomaly at exactly 62; oracle_vm 255 everywhere but frames
/// default 64 for true call chains; memory/trust 255.
/// After alignment (reference guards 258/256/259-RL, Call
/// lineage depth-1; VM nesting 257 + stmt-site threshold,
/// frames 256):
/// - add: 256 Ok / 257 RL in reference+VM = verifier exact.
/// - if: 255 Ok / 256 RL in reference+VM = verifier exact.
/// - calls (id-nesting): 255 Ok / 256 RL in reference = verifier
///   exact; VM accepts 256 (+1, uniform prepare counter --
///   pinned actual). calls=62 is a value in every engine
///   (D3 closed: the Fuel anomaly was the old call-depth>=64
///   Fuel guard racing the expr guard).
/// - unary: reference+VM accept 256 (verifier counts unary 2
///   stricter via its leaf fast-path accounting; the oracle
///   zone uses one uniform counter per engine -- pinned actual,
///   permissive side only, unreachable from compiled programs).
/// - memory/trust unchanged (255 everywhere; add rejects the
///   verifier-valid 256 -- pinned actual, out of D2 scope).
/// - true call chains (countdown): ceilings are resource
///   guards, not verifier canon (verifier depth is per-function):
///   reference/memory lineage +2/frame -> 126 Ok / 127 RL;
///   VM frames=256 -> 254 Ok / 255 RL; trust CALL_DEPTH -> Fuel.
#[test]
fn r1_depth_boundaries_d2() {
    fn unary_prog(n: usize) -> CompiledProgram {
        let mut e = int(1);
        for _ in 0..n { e = SirExpr::Unary { op: golda::ast::UnaryOp::Neg, expr: Box::new(e) }; }
        expr_prog(e)
    }
    fn add_prog(n: usize) -> CompiledProgram {
        let mut e = int(1);
        for _ in 0..n { e = bin(BinOp::Add, e, int(1)); }
        expr_prog(e)
    }
    fn if_prog(n: usize) -> CompiledProgram {
        let mut body = vec![ret_stmt(int(42))];
        for _ in 0..n {
            body = vec![SirStmt::If { cond: SirExpr::Bool(true), then_body: body, else_body: Vec::new() }];
        }
        prog(vec![func("main", Vec::new(), body)], Vec::new())
    }
    fn calls_prog(n: usize) -> CompiledProgram {
        let id = SirFunc {
            name: "id".into(),
            params: vec![("x".to_string(), Type::int(), 0)],
            ret_ty: Type::int(), is_pure: true, is_async: false,
            locals: vec![local_int("x")],
            body: vec![ret_stmt(var(0))],
            span: Span::default(),
        };
        let mut e = int(7);
        for _ in 0..n {
            e = SirExpr::Call { func_name: "id".into(), args: vec![e] };
        }
        prog(vec![func("main", Vec::new(), vec![ret_stmt(e)]), id], Vec::new())
    }
    fn countdown_prog(n: i64) -> CompiledProgram {
        let f = SirFunc {
            name: "f".into(),
            params: vec![("x".to_string(), Type::int(), 0)],
            ret_ty: Type::int(), is_pure: false, is_async: false,
            locals: vec![local_int("x")],
            body: vec![SirStmt::If {
                cond: bin(BinOp::Eq, var(0), int(0)),
                then_body: vec![ret_stmt(int(0))],
                else_body: vec![ret_stmt(SirExpr::Call { func_name: "f".into(), args: vec![bin(BinOp::Sub, var(0), int(1))] })],
            }, ret_stmt(int(0))],
            span: Span::default(),
        };
        prog(vec![func("main", Vec::new(), vec![ret_stmt(SirExpr::Call { func_name: "f".into(), args: vec![int(n)] })]), f], Vec::new())
    }
    // unary (verifier boundary 254; engines at 256 -- actuals)
    check_row("d2_unary254", &unary_prog(254), V(1), V(1), V(1), V(1));
    check_row("d2_unary255", &unary_prog(255), V(-1), V(-1), V(-1), V(-1));
    check_row("d2_unary256", &unary_prog(256), RL, V(1), RL, V(1));
    check_row("d2_unary257", &unary_prog(257), RL, RL, RL, RL);
    // add (verifier 256 exact in ref/vm; mem/trust reject 256 -- actual)
    check_row("d2_add256", &add_prog(256), RL, V(257), RL, V(257));
    check_row("d2_add257", &add_prog(257), RL, RL, RL, RL);
    // if (verifier 255 exact in ref/vm/mem/trust)
    check_row("d2_if255", &if_prog(255), V(42), V(42), V(42), V(42));
    check_row("d2_if256", &if_prog(256), RL, RL, RL, RL);
    check_row("d2_if257", &if_prog(257), RL, RL, RL, RL);
    // calls id-nesting (verifier 255; vm +1 actual); 62 = D3 value
    check_row("d2_calls62_value", &calls_prog(62), V(7), V(7), V(7), V(7));
    check_row("d2_calls255", &calls_prog(255), V(7), V(7), V(7), V(7));
    check_row("d2_calls256", &calls_prog(256), RL, RL, RL, V(7));
    check_row("d2_calls257", &calls_prog(257), RL, RL, RL, RL);
    // true call chains (countdown): resource-guard ceilings
    check_row("d2_count126", &countdown_prog(126), E(EvalError::Fuel), V(0), V(0), V(0));
    check_row("d2_count127", &countdown_prog(127), E(EvalError::Fuel), RL, RL, V(0));
    check_row("d2_count254", &countdown_prog(254), E(EvalError::Fuel), RL, RL, V(0));
    check_row("d2_count255", &countdown_prog(255), E(EvalError::Fuel), RL, RL, RL);
}
