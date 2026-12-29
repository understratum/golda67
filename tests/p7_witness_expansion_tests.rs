//! P7 expansion: bounds-check elimination, load forwarding, dead-store
//! rules and CFG-region capsules. Every new rule has positive witnesses and
//! negatives across the deny classes (unknown/pattern/type/effect/trap),
//! with the established classification order (call -> DroppedEffect first).
#![forbid(unsafe_code)]
use golda::ast::{BinOp, CompiledProgram, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, Type};
use golda::reference_eval::Value;
use golda::span::Span;
use golda::stdlib::StdFn;
use golda::trust::{check_region_capsule, check_rewrite_witness,
                   check_stmt_witness, CapsuleDeny, CapsuleVerdict, RegionCapsuleWitness, RegionCase,
                   RewriteWitness, StmtWitness, WitnessDeny, WitnessVerdict};

fn slot(f: &SirFunc, name: &str) -> usize {
    f.locals.iter().position(|l| l.name == name).unwrap_or_else(|| panic!("no local {name} in {:?}", f.locals.iter().map(|l| &l.name).collect::<Vec<_>>()))
}
fn func() -> SirFunc {
    golda::compile_to_sir_with_tier(
        "pure fn f(a: int, idx: int[0..3], flag: bool, x: float) -> int { let mut arr: [int; 4] = [0; 4]\nreturn a + arr[0] }\nfn main() -> int { return f(1, 2, true, 1.5) }",
        golda::ast::OptTier::O0,
    ).unwrap().funcs.into_iter().find(|f| f.name == "f").unwrap()
}
fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary { op, lhs: Box::new(l), rhs: Box::new(r), lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64() }
}
fn call_f() -> SirExpr {
    SirExpr::Call { func_name: "f".to_string(), args: vec![SirExpr::Int(1), SirExpr::Int(2), SirExpr::Bool(true), SirExpr::FloatBits(1.5f64.to_bits())] }
}
fn expr_wit(rule: &str, before: SirExpr, after: SirExpr) -> RewriteWitness {
    RewriteWitness { rule: rule.to_string(), before, after }
}
fn sgo(base: usize, len: usize, idx: SirExpr, fallback: SirExpr) -> SirExpr {
    SirExpr::SafeGetOr { base_slot: base, len, idx: Box::new(idx), fallback: Box::new(fallback) }
}
fn idx_expr(base: usize, idx: SirExpr, elem_size: usize) -> SirExpr {
    SirExpr::Index { base_slot: base, idx: Box::new(idx), elem_size }
}

// --- bounds_check_elimination ---

#[test]
fn p7_bounds_elimination_positive_proofs() {
    let f = func();
    let arr = slot(&f, "arr");
    let a = slot(&f, "a");
    let refined = slot(&f, "idx");
    // Literal index.
    let w = expr_wit("bounds_check_elimination",
        sgo(arr, 4, SirExpr::Int(2), SirExpr::Int(-1)),
        idx_expr(arr, SirExpr::Int(2), 8));
    assert_eq!(check_rewrite_witness(&w, &f), WitnessVerdict::Accept);
    // Mask proof: a & 3 with len 4.
    let masked = bin(BinOp::BitAnd, SirExpr::Var(a), SirExpr::Int(3));
    let w = expr_wit("bounds_check_elimination",
        sgo(arr, 4, masked.clone(), SirExpr::Int(-1)),
        idx_expr(arr, masked, 8));
    assert_eq!(check_rewrite_witness(&w, &f), WitnessVerdict::Accept);
    // Frame-refined local interval int[0..3] with len 4.
    let w = expr_wit("bounds_check_elimination",
        sgo(arr, 4, SirExpr::Var(refined), SirExpr::Int(-1)),
        idx_expr(arr, SirExpr::Var(refined), 8));
    assert_eq!(check_rewrite_witness(&w, &f), WitnessVerdict::Accept);
}

#[test]
fn p7_bounds_elimination_negatives_by_class() {
    let f = func();
    let arr = slot(&f, "arr");
    let a = slot(&f, "a");
    let deny = |before: SirExpr, after: SirExpr, want: WitnessDeny, what: &str| {
        assert_eq!(check_rewrite_witness(&expr_wit("bounds_check_elimination", before, after), &f),
                   WitnessVerdict::Deny(want), "{what}");
    };
    // Range not provable: literal at the boundary, oversized mask, unrefined var.
    deny(sgo(arr, 4, SirExpr::Int(4), SirExpr::Int(-1)), idx_expr(arr, SirExpr::Int(4), 8), WitnessDeny::OperandType, "literal len");
    let wide = bin(BinOp::BitAnd, SirExpr::Var(a), SirExpr::Int(7));
    deny(sgo(arr, 4, wide.clone(), SirExpr::Int(-1)), idx_expr(arr, wide, 8), WitnessDeny::OperandType, "mask too wide");
    deny(sgo(arr, 4, SirExpr::Var(a), SirExpr::Int(-1)), idx_expr(arr, SirExpr::Var(a), 8), WitnessDeny::OperandType, "unrefined var");
    // Fallback evaluation would be dropped: call (effect) and div (trap),
    // classified before the operand-type check by design.
    deny(sgo(arr, 4, SirExpr::Int(2), call_f()), idx_expr(arr, SirExpr::Int(2), 8), WitnessDeny::DroppedEffect, "fallback call");
    let div = bin(BinOp::Div, SirExpr::Int(1), SirExpr::Int(0));
    deny(sgo(arr, 4, SirExpr::Int(2), div.clone()), idx_expr(arr, SirExpr::Int(2), 8), WitnessDeny::DroppedTrap, "fallback div");
    // Shape: different base slot in the candidate.
    deny(sgo(arr, 4, SirExpr::Int(2), SirExpr::Int(-1)), idx_expr(a, SirExpr::Int(2), 8), WitnessDeny::PatternMismatch, "base mismatch");
    // Element size disagrees with the array element type.
    deny(sgo(arr, 4, SirExpr::Int(2), SirExpr::Int(-1)), idx_expr(arr, SirExpr::Int(2), 4), WitnessDeny::OperandType, "elem size");
    // Unknown rule name on the same shapes.
    let w = expr_wit("bounds_elimination_fast", sgo(arr, 4, SirExpr::Int(2), SirExpr::Int(-1)), idx_expr(arr, SirExpr::Int(2), 8));
    assert_eq!(check_rewrite_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::UnknownRule));
}

// --- statement-level rules ---

fn idx_assign(base: usize, idx: SirExpr, val: SirExpr) -> SirStmt {
    SirStmt::IndexAssign { base_slot: base, idx, val }
}
fn assign(slot: usize, val: SirExpr) -> SirStmt { SirStmt::Assign { slot, val } }
fn let_stmt(slot: usize, init: SirExpr) -> SirStmt { SirStmt::Let { slot, init } }
fn load_stmt(slot: usize, base: usize, idx: SirExpr) -> SirStmt {
    let_stmt(slot, SirExpr::Index { base_slot: base, idx: Box::new(idx), elem_size: 8 })
}
fn stmt_wit(rule: &str, before: Vec<SirStmt>, after: Vec<SirStmt>) -> StmtWitness {
    StmtWitness { rule: rule.to_string(), before, after, callee: None }
}

#[test]
fn p7_load_forwarding_positive_and_interference_negatives() {
    let f = func();
    let (arr, a) = (slot(&f, "arr"), slot(&f, "a"));
    // The destination slot is not type-checked by this rule (any local);
    // reuse the `flag` slot as a distinct target in the synthetic sequence.
    let dst = slot(&f, "flag");
    let store = idx_assign(arr, SirExpr::Int(2), SirExpr::Var(a));
    let load = load_stmt(dst, arr, SirExpr::Int(2));
    let forwarded = assign(dst, SirExpr::Var(a));
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), assign(slot(&f, "x"), SirExpr::Int(5)), load.clone()],
        vec![store.clone(), assign(slot(&f, "x"), SirExpr::Int(5)), forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept);
    // Intervening aliasing write to the same array.
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), idx_assign(arr, SirExpr::Int(3), SirExpr::Int(9)), load.clone()],
        vec![store.clone(), idx_assign(arr, SirExpr::Int(3), SirExpr::Int(9)), forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "aliasing write");
    // Intervening call may observe/mutate the array.
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), SirStmt::Expr(call_f()), load.clone()],
        vec![store.clone(), SirStmt::Expr(call_f()), forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "intervening call");
    // Value slot overwritten between store and load.
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), assign(a, SirExpr::Int(0)), load.clone()],
        vec![store.clone(), assign(a, SirExpr::Int(0)), forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "value overwritten");
    // Different index expression: not the forwarded element.
    let other_load = load_stmt(dst, arr, SirExpr::Int(1));
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), other_load],
        vec![store.clone(), forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "index mismatch");
    // Trapping index expression (evaluated twice originally, once after):
    let div_idx = bin(BinOp::Div, SirExpr::Var(a), SirExpr::Int(2));
    let w = stmt_wit("load_forwarding",
        vec![idx_assign(arr, div_idx.clone(), SirExpr::Var(a)), load_stmt(dst, arr, div_idx.clone())],
        vec![idx_assign(arr, div_idx.clone(), SirExpr::Var(a)), assign(dst, SirExpr::Var(a))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "div index");
    // Unknown statement rule.
    let w = stmt_wit("load_forwarding_fast", vec![store.clone(), load.clone()], vec![store, forwarded]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::UnknownRule));
}

#[test]
fn p7_dead_store_rules_positive_and_negatives() {
    let f = func();
    let (arr, a) = (slot(&f, "arr"), slot(&f, "a"));
    // Adjacent overwrite: first store is dead.
    let s1 = idx_assign(arr, SirExpr::Int(1), bin(BinOp::Add, SirExpr::Var(a), SirExpr::Int(1)));
    let s2 = idx_assign(arr, SirExpr::Int(1), SirExpr::Int(7));
    let w = stmt_wit("dead_store_overwrite", vec![s1.clone(), s2.clone()], vec![s2.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept);
    // Dropped value is a call -> effect.
    let w = stmt_wit("dead_store_overwrite", vec![idx_assign(arr, SirExpr::Int(1), call_f()), s2.clone()], vec![s2.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
    // Dropped value traps (division).
    let div = bin(BinOp::Div, SirExpr::Var(a), SirExpr::Int(2));
    let w = stmt_wit("dead_store_overwrite", vec![idx_assign(arr, SirExpr::Int(1), div), s2.clone()], vec![s2.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap));
    // Different index: the first store is not overwritten.
    let w = stmt_wit("dead_store_overwrite", vec![s1.clone(), idx_assign(arr, SirExpr::Int(2), SirExpr::Int(7))], vec![idx_assign(arr, SirExpr::Int(2), SirExpr::Int(7))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
    // Non-adjacent with an intervening read is outside the rule shape.
    let read = let_stmt(slot(&f, "flag"), idx_expr(arr, SirExpr::Int(1), 8));
    let w = stmt_wit("dead_store_overwrite", vec![s1.clone(), read.clone(), s2.clone()], vec![read, s2]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
    // Generalized dead_store_overwrite: adjacent FieldAssign overwrite
    // (identity = (base_slot, offset_slots) carried by the stmts).
    let fa = |base: usize, off: usize, val: SirExpr| SirStmt::FieldAssign { base_slot: base, offset_slots: off, val };
    let w = stmt_wit("dead_store_overwrite",
        vec![fa(arr, 0, SirExpr::Int(3)), fa(arr, 0, SirExpr::Int(7))],
        vec![fa(arr, 0, SirExpr::Int(7))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "FieldAssign overwrite accept");
    let w = stmt_wit("dead_store_overwrite",
        vec![fa(arr, 0, SirExpr::Int(3)), fa(arr, 1, SirExpr::Int(7))],
        vec![fa(arr, 1, SirExpr::Int(7))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "different field offset");
    // Second store reading the base may observe the first store: deny.
    let w = stmt_wit("dead_store_overwrite",
        vec![fa(arr, 0, SirExpr::Int(3)), fa(arr, 0, SirExpr::FieldLoad { base_slot: arr, offset_slots: 0 })],
        vec![fa(arr, 0, SirExpr::FieldLoad { base_slot: arr, offset_slots: 0 })]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "second value reads base");
    // Trapping dropped field value denies DroppedTrap.
    let w = stmt_wit("dead_store_overwrite",
        vec![fa(arr, 0, bin(BinOp::Div, SirExpr::Int(10), SirExpr::Var(a))), fa(arr, 0, SirExpr::Int(7))],
        vec![fa(arr, 0, SirExpr::Int(7))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "trapping dropped field value");
    // Dead local: Let overwritten by the immediately following Assign.
    let x = slot(&f, "x");
    let w = stmt_wit("dead_local_store",
        vec![let_stmt(x, bin(BinOp::Mul, SirExpr::Var(a), SirExpr::Int(3))), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept);
    let w = stmt_wit("dead_local_store",
        vec![let_stmt(x, call_f()), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect));
    let w = stmt_wit("dead_local_store",
        vec![let_stmt(x, SirExpr::Int(1)), assign(a, SirExpr::Int(0))],
        vec![assign(a, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch));
    // Generalized forms (hook-expansion phase 1): Assign-first overwrite
    // on the same slot accepts with a droppable first RHS.
    let w = stmt_wit("dead_local_store",
        vec![assign(x, bin(BinOp::Mul, SirExpr::Var(a), SirExpr::Int(3))), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "Assign-first overwrite");
    // Non-adjacent rebind with no intervening read of the slot accepts.
    let w = stmt_wit("dead_local_store",
        vec![assign(x, SirExpr::Int(1)), let_stmt(a, SirExpr::Int(5)), assign(x, SirExpr::Int(0))],
        vec![let_stmt(a, SirExpr::Int(5)), assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "non-adjacent rebinding without reads");
    // An intervening read keeps the first store live: PatternMismatch.
    let w = stmt_wit("dead_local_store",
        vec![assign(x, SirExpr::Int(1)), let_stmt(a, SirExpr::Var(x)), assign(x, SirExpr::Int(0))],
        vec![let_stmt(a, SirExpr::Var(x)), assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "intervening read");
    // Assign-first with a trapping first RHS denies DroppedTrap.
    let w = stmt_wit("dead_local_store",
        vec![assign(x, bin(BinOp::Div, SirExpr::Int(10), SirExpr::Var(a))), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "trapping first RHS");
    // Slice-2 droppable alignment (slices 1/1b semantics): total
    // forms accept when every evaluating subexpression droppable;
    // a trapping subexpression anywhere evaluating denies.
    // SafeDiv is total (0 on 0/-1 edges).
    let w = stmt_wit("dead_local_store",
        vec![assign(x, bin(BinOp::SafeDiv, SirExpr::Var(a), SirExpr::Var(a))), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "SafeDiv total");
    let w = stmt_wit("dead_local_store",
        vec![assign(x, bin(BinOp::SafeDiv, bin(BinOp::Div, SirExpr::Int(10), SirExpr::Var(a)), SirExpr::Int(2))), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "SafeDiv of trapping operand");
    // SafeGetOr is total with a lazy fallback: pure fallback
    // accepts, trapping/effectful fallback denies (the fallback
    // evaluates on a miss, so it is part of the dropped expr).
    let w = stmt_wit("dead_local_store",
        vec![assign(x, sgo(arr, 4, SirExpr::Var(a), SirExpr::Int(-1))), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "SafeGetOr pure fallback");
    let w = stmt_wit("dead_local_store",
        vec![assign(x, sgo(arr, 4, SirExpr::Var(a), bin(BinOp::Div, SirExpr::Int(1), SirExpr::Var(a)))), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "SafeGetOr trapping fallback");
    let w = stmt_wit("dead_local_store",
        vec![assign(x, sgo(arr, 4, SirExpr::Var(a), call_f())), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "SafeGetOr effectful fallback");
    // DivOr/ModOr are total with lazy fallbacks (slice 1b):
    // droppable iff arity is exact and all args droppable.
    let div_or = |args: Vec<SirExpr>| SirExpr::StdCall { func: StdFn::DivOr, args };
    let w = stmt_wit("dead_local_store",
        vec![assign(x, div_or(vec![SirExpr::Var(a), SirExpr::Var(a), SirExpr::Int(9)])), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "DivOr pure");
    let w = stmt_wit("dead_local_store",
        vec![assign(x, SirExpr::StdCall { func: StdFn::ModOr, args: vec![SirExpr::Var(a), SirExpr::Var(a), SirExpr::Int(9)] }), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "ModOr pure");
    let w = stmt_wit("dead_local_store",
        vec![assign(x, div_or(vec![SirExpr::Var(a), SirExpr::Var(a), bin(BinOp::Div, SirExpr::Int(1), SirExpr::Var(a))])), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "DivOr trapping fallback");
    let w = stmt_wit("dead_local_store",
        vec![assign(x, div_or(vec![SirExpr::Var(a), SirExpr::Var(a)])), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "DivOr wrong arity errors, not droppable");
    let _ = Type::int();
}

// --- region capsules ---

fn region_witness(baseline_src: &str, candidate_src: &str, brange: (usize, usize), crange: (usize, usize),
                  live_in: Vec<usize>, live_out: Vec<usize>, cases: Vec<RegionCase>) -> RegionCapsuleWitness {
    RegionCapsuleWitness {
        baseline: golda::compile_to_sir_with_tier(baseline_src, golda::ast::OptTier::O0).unwrap(),
        candidate: golda::compile_to_sir_with_tier(candidate_src, golda::ast::OptTier::O0).unwrap(),
        function: "f".to_string(),
        baseline_range: brange, candidate_range: crange,
        live_in_slots: live_in, live_out_slots: live_out, cases,
    }
}
fn region_cases(rows: &[(i64, i64)]) -> Vec<RegionCase> {
    rows.iter().map(|(a, b)| RegionCase { inputs: vec![Value::Int(*a), Value::Int(*b)], fuel: 10_000 }).collect()
}

#[test]
fn p7_region_capsule_accepts_equivalent_region() {
    // Identical slot layout in both: [a(0), b(1), t(2), c(3)].
    let w = region_witness(
        "fn f(a: int, b: int) -> int { let mut t = a + b\nlet mut c = t * 2\nreturn c }\nfn main() -> int { return f(0, 0) }",
        "fn f(a: int, b: int) -> int { let mut t = a + b\nlet mut c = t + t\nreturn c }\nfn main() -> int { return f(0, 0) }",
        (0, 2), (0, 2), vec![0, 1], vec![3],
        region_cases(&[(0, 0), (3, 4), (-5, 5), (i64::MAX, 1)]),
    );
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Accept { agreed: 4 });
}

#[test]
fn p7_region_capsule_negatives_by_class() {
    let base = "fn f(a: int, b: int) -> int { let mut t = a + b\nlet mut c = t * 2\nreturn c }\nfn main() -> int { return f(0, 0) }";
    // Live-out mismatch on the first case.
    let w = region_witness(base,
        "fn f(a: int, b: int) -> int { let mut t = a + b\nlet mut c = t * 2 + 1\nreturn c }\nfn main() -> int { return f(0, 0) }",
        (0, 2), (0, 2), vec![0, 1], vec![3], region_cases(&[(1, 2)]));
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseMismatch { case: 0 }));
    // Region including the Return is not closed.
    let w = region_witness(base, base, (0, 3), (0, 3), vec![0, 1], vec![3], region_cases(&[(1, 2)]));
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::RegionNotClosed));
    // Out-of-bounds range.
    let w = region_witness(base, base, (0, 99), (0, 2), vec![0, 1], vec![3], region_cases(&[(1, 2)]));
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::InvalidRegion));
    // Empty case list proves nothing.
    let mut w = region_witness(base, base, (0, 2), (0, 2), vec![0, 1], vec![3], region_cases(&[(1, 2)]));
    w.cases.clear();
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::NoCases));
    // Wrong input arity is inconclusive, hence deny.
    let w = region_witness(base, base, (0, 2), (0, 2), vec![0, 1], vec![3],
        vec![RegionCase { inputs: vec![Value::Int(1)], fuel: 10_000 }]);
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseInconclusive { case: 0 }));
}

#[test]
fn p7_region_capsule_observation_mismatch_same_liveout() {
    // Regions write different values into arr[0] but return the same live-out
    // (a): only the observation stream distinguishes them.
    let mk = |v: i64| format!("fn f(a: int) -> int {{ let mut arr: [int; 2] = [a; 2]\narr[0] = {v}\nreturn a }}\nfn main() -> int {{ return f(0) }}");
    // Slot layout from the compiled baseline: params first, then arr local.
    let probe = golda::compile_to_sir_with_tier(&mk(1), golda::ast::OptTier::O0).unwrap();
    let f = &probe.funcs[0];
    let (a_slot, arr_slot) = (slot(f, "a"), slot(f, "arr"));
    let w = RegionCapsuleWitness {
        baseline: golda::compile_to_sir_with_tier(&mk(41), golda::ast::OptTier::O0).unwrap(),
        candidate: golda::compile_to_sir_with_tier(&mk(42), golda::ast::OptTier::O0).unwrap(),
        function: "f".to_string(),
        baseline_range: (1, 2), candidate_range: (1, 2),
        live_in_slots: vec![arr_slot, a_slot], live_out_slots: vec![a_slot],
        cases: vec![RegionCase { inputs: vec![Value::Array(vec![Value::Int(0), Value::Int(0)]), Value::Int(9)], fuel: 10_000 }],
    };
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseMismatch { case: 0 }));
}

// --- Region capsules: VM leg (slice 3) ---
// The checker now requires tree-oracle AND bytecode-VM agreement on
// live-out values and observation streams. The heap-region tests below
// prove the VM leg executes AllocBuf/BufWrite/BufRead/FreeBuf regions
// with ordinals aligned to the tree oracle (any divergence denies).

fn heap_region_slots(src: &str) -> (usize, usize) {
    let p = golda::compile_to_sir_with_tier(src, golda::ast::OptTier::O0).unwrap();
    let f = p.funcs.iter().find(|f| f.name == "f").unwrap();
    (slot(f, "a"), slot(f, "r"))
}

#[test]
fn p7_region_capsule_vm_leg_heap_region_accepts() {
    let src = "fn f(a: int) -> int { let b = alloc_buf(1)\nbuf_write(b, 0, a)\nlet r = buf_read(b, 0, -1)\nfree_buf(b)\nreturn r }\nfn main() -> int { return f(41) }";
    let (a_slot, r_slot) = heap_region_slots(src);
    let w = region_witness(src, src, (0, 4), (0, 4), vec![a_slot], vec![r_slot],
        vec![RegionCase { inputs: vec![Value::Int(41)], fuel: 10_000 }]);
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Accept { agreed: 1 });
}

#[test]
fn p7_region_capsule_vm_leg_observation_mismatch_same_liveout() {
    let base = "fn f(a: int) -> int { let b = alloc_buf(1)\nbuf_write(b, 0, a)\nlet r = buf_read(b, 0, -1)\nfree_buf(b)\nreturn r }\nfn main() -> int { return f(41) }";
    // Same final value read (r == a) but two extra heap writes: only the
    // observation stream distinguishes the regions.
    let cand = "fn f(a: int) -> int { let b = alloc_buf(1)\nbuf_write(b, 0, a)\nbuf_write(b, 0, a)\nbuf_write(b, 0, a)\nlet r = buf_read(b, 0, -1)\nfree_buf(b)\nreturn r }\nfn main() -> int { return f(41) }";
    let (ba, br) = heap_region_slots(base);
    let (ca, cr) = heap_region_slots(cand);
    assert_eq!((ba, br), (ca, cr), "slot layouts must align for this witness");
    let w = region_witness(base, cand, (0, 4), (0, 6), vec![ba], vec![br],
        vec![RegionCase { inputs: vec![Value::Int(41)], fuel: 10_000 }]);
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseMismatch { case: 0 }));
}

// --- Phase 1: negative mutation series on the new rules ---
// Each case mutates a positive witness along one soundness-critical axis
// (range proof, declared length, element size, aliasing interference,
// observable effects in dropped code) and must deny.

fn hand_func(locals: Vec<(Type, Interval)>) -> SirFunc {
    let slots: Vec<_> = locals.into_iter().enumerate().map(|(n, (ty, _))| LocalSlot {
        name: format!("h{n}"), qword_count: 4, ty,
    }).collect();
    SirFunc {
        name: "h".to_string(), params: vec![], ret_ty: Type::int(), is_pure: false, is_async: false,
        locals: slots, body: vec![], span: Span::new(0, 0),
    }
}

#[test]
fn p7_phase1_bounds_false_range_and_length_mutations() {
    let f = func();
    let arr = slot(&f, "arr");
    let deny = |before: SirExpr, after: SirExpr, what: &str| {
        assert_eq!(check_rewrite_witness(&expr_wit("bounds_check_elimination", before, after), &f),
                   WitnessVerdict::Deny(WitnessDeny::OperandType), "{what}");
    };
    // Declared len (8) exceeds the actual array length (4): index 5 is
    // "in range" only against the witness's inflated length.
    deny(sgo(arr, 8, SirExpr::Int(5), SirExpr::Int(-1)), idx_expr(arr, SirExpr::Int(5), 8), "inflated len");
    // Negative literal index.
    deny(sgo(arr, 4, SirExpr::Int(-1), SirExpr::Int(0)), idx_expr(arr, SirExpr::Int(-1), 8), "negative literal");
    // Mask arithmetic on a non-int operand proves nothing.
    let x = slot(&f, "x");
    let masked_float = bin(BinOp::BitAnd, SirExpr::Var(x), SirExpr::Int(3));
    deny(sgo(arr, 4, masked_float.clone(), SirExpr::Int(-1)), idx_expr(arr, masked_float, 8), "float mask operand");
    // Smaller declared len than actual length stays sound (idx < len <= actual).
    let w = expr_wit("bounds_check_elimination",
        sgo(arr, 2, SirExpr::Int(1), SirExpr::Int(-1)), idx_expr(arr, SirExpr::Int(1), 8));
    assert_eq!(check_rewrite_witness(&w, &f), WitnessVerdict::Accept, "len < actual is sound");
    // Frame interval that dips below zero does not prove range.
    let hf = hand_func(vec![
        (Type::Array(Box::new(Type::int()), 4), Interval::full_i64()),
        (Type::Int(Interval { lo: -5, hi: 3, non_zero: false }), Interval::full_i64()),
    ]);
    let w = expr_wit("bounds_check_elimination",
        sgo(0, 4, SirExpr::Var(1), SirExpr::Int(-1)), idx_expr(0, SirExpr::Var(1), 8));
    assert_eq!(check_rewrite_witness(&w, &hf), WitnessVerdict::Deny(WitnessDeny::OperandType), "negative lo interval");
}

#[test]
fn p7_phase1_bounds_elem_size_mutations() {
    // Bool array: expected elem_size 1.
    let bf = hand_func(vec![(Type::Array(Box::new(Type::Bool), 4), Interval::full_i64())]);
    let w = expr_wit("bounds_check_elimination",
        sgo(0, 4, SirExpr::Int(1), SirExpr::Bool(false)), idx_expr(0, SirExpr::Int(1), 8));
    assert_eq!(check_rewrite_witness(&w, &bf), WitnessVerdict::Deny(WitnessDeny::OperandType), "bool elem_size 8");
    let w = expr_wit("bounds_check_elimination",
        sgo(0, 4, SirExpr::Int(1), SirExpr::Bool(false)), idx_expr(0, SirExpr::Int(1), 1));
    assert_eq!(check_rewrite_witness(&w, &bf), WitnessVerdict::Accept, "bool elem_size 1 control");
    // F32 array: expected elem_size 4.
    let ff = hand_func(vec![(Type::Array(Box::new(Type::F32), 4), Interval::full_i64())]);
    let fb = SirExpr::FloatBits(1.5f64.to_bits());
    let w = expr_wit("bounds_check_elimination",
        sgo(0, 4, SirExpr::Int(1), fb.clone()), idx_expr(0, SirExpr::Int(1), 8));
    assert_eq!(check_rewrite_witness(&w, &ff), WitnessVerdict::Deny(WitnessDeny::OperandType), "f32 elem_size 8");
    let w = expr_wit("bounds_check_elimination",
        sgo(0, 4, SirExpr::Int(1), fb), idx_expr(0, SirExpr::Int(1), 4));
    assert_eq!(check_rewrite_witness(&w, &ff), WitnessVerdict::Accept, "f32 elem_size 4 control");
}

fn stdcall(func: StdFn, args: Vec<SirExpr>) -> SirExpr { SirExpr::StdCall { func, args } }

#[test]
fn p7_phase1_load_forwarding_alias_interference() {
    let f = func();
    let (arr, a) = (slot(&f, "arr"), slot(&f, "a"));
    let dst = slot(&f, "flag");
    let view = slot(&f, "idx");
    let store = idx_assign(arr, SirExpr::Int(2), SirExpr::Var(a));
    let load = load_stmt(dst, arr, SirExpr::Int(2));
    let forwarded = assign(dst, SirExpr::Var(a));
    // Intervening slice store through a view could alias arr[2].
    let slice_set = e_std(StdFn::SliceSet { elem_size: 8, is_f32: false },
        vec![SirExpr::Var(view), SirExpr::Int(0), SirExpr::Int(9)]);
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), slice_set.clone(), load.clone()],
        vec![store.clone(), slice_set, forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "intervening SliceSet alias");
    // Intervening heap-buffer write is likewise an observable interference.
    let buf_write = e_std(StdFn::BufWrite, vec![SirExpr::Var(a), SirExpr::Int(0), SirExpr::Int(9)]);
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), buf_write.clone(), load.clone()],
        vec![store.clone(), buf_write, forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "intervening BufWrite");
    // Creating the aliasing view inside the window also denies.
    let mk_view = let_stmt(view, stdcall(StdFn::SliceFromArray, vec![SirExpr::Var(arr), SirExpr::Int(4)]));
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), mk_view.clone(), load.clone()],
        vec![store.clone(), mk_view, forwarded]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "intervening view creation");
}

fn e_std(func: StdFn, args: Vec<SirExpr>) -> SirStmt { SirStmt::Expr(stdcall(func, args)) }

#[test]
fn p7_phase1_dead_store_observable_effects_in_dropped_code() {
    let f = func();
    let (arr, a) = (slot(&f, "arr"), slot(&f, "a"));
    let s2 = idx_assign(arr, SirExpr::Int(1), SirExpr::Int(7));
    // Dropped value performs a heap write (BufWrite) — observable, not dead.
    let heap_write = stdcall(StdFn::BufWrite, vec![SirExpr::Var(a), SirExpr::Int(0), SirExpr::Int(1)]);
    let w = stmt_wit("dead_store_overwrite",
        vec![idx_assign(arr, SirExpr::Int(1), heap_write), s2.clone()], vec![s2.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "dropped BufWrite");
    // Dropped value performs a host call (Print) — observable host effect.
    let host = stdcall(StdFn::Print, vec![SirExpr::Int(1)]);
    let w = stmt_wit("dead_store_overwrite",
        vec![idx_assign(arr, SirExpr::Int(1), host), s2.clone()], vec![s2.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "dropped Print");
    // Dropped INDEX expression performs a call-class operation.
    let idx_eff = stdcall(StdFn::BufRead, vec![SirExpr::Var(a), SirExpr::Int(0), SirExpr::Int(0)]);
    let s2_eff = idx_assign(arr, idx_eff.clone(), SirExpr::Int(7));
    let w = stmt_wit("dead_store_overwrite",
        vec![idx_assign(arr, idx_eff, SirExpr::Int(3)), s2_eff.clone()], vec![s2_eff]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "dropped-effect index");
    // Dead local whose initializer allocates (observable HeapWrite source).
    let x = slot(&f, "x");
    let w = stmt_wit("dead_local_store",
        vec![let_stmt(x, stdcall(StdFn::AllocBuf, vec![SirExpr::Int(1)])), assign(x, SirExpr::Int(0))],
        vec![assign(x, SirExpr::Int(0))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "dropped AllocBuf init");
}

// --- Phase 2: adversarial region capsules ---

#[test]
fn p7_phase2_shifted_region_new_predecessor_denies() {
    let base = "fn f(a: int, b: int) -> int { let mut t = a + b\nlet mut c = t * 2\nreturn c }\nfn main() -> int { return f(0, 0) }";
    // Candidate inserts a predecessor statement before the region.
    let cand = "fn f(a: int, b: int) -> int { let mut t = a + b\nt = t + 1\nlet mut c = t * 2\nreturn c }\nfn main() -> int { return f(0, 0) }";
    let case = || vec![RegionCase { inputs: vec![Value::Int(3), Value::Int(4), Value::Int(7)], fuel: 10_000 }];
    // Witness ranges not shifted: candidate region [t=a+b, t=t+1] never
    // defines c (live-out) -> inconclusive, never Accept.
    let w = region_witness(base, cand, (0, 2), (0, 2), vec![0, 1, 2], vec![3], case());
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseInconclusive { case: 0 }));
    // Ranges correctly shifted: semantics still differ (t seeded 7 -> 8 -> c=16 vs 14).
    let w = region_witness(base, cand, (0, 2), (1, 3), vec![0, 1, 2], vec![3], case());
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseMismatch { case: 0 }));
}

#[test]
fn p7_phase2_callee_revision_change_inside_region_denies() {
    let base = "fn g(x: int) -> int { return x }\nfn f(a: int) -> int { let mut t = g(a)\nlet mut c = t * 2\nreturn c }\nfn main() -> int { return f(0) }";
    let cand = "fn g(x: int) -> int { return x + 1 }\nfn f(a: int) -> int { let mut t = g(a)\nlet mut c = t * 2\nreturn c }\nfn main() -> int { return f(0) }";
    let w = region_witness(base, cand, (0, 2), (0, 2), vec![0], vec![2],
        vec![RegionCase { inputs: vec![Value::Int(21)], fuel: 10_000 }]);
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseMismatch { case: 0 }));
}

#[test]
fn p7_phase2_alias_graph_difference_denies() {
    // arr is created by the predecessor statement and arrives as live-in;
    // the region writes through it at a different index in the candidate —
    // a different alias/write graph with a different live-out array.
    let mk = |idx: usize| format!("fn f(a: int) -> int {{ let mut arr: [int; 2] = [0; 2]\narr[{idx}] = a\nreturn arr[0] + arr[1] }}\nfn main() -> int {{ return f(0) }}");
    let probe = golda::compile_to_sir_with_tier(&mk(0), golda::ast::OptTier::O0).unwrap();
    let f = probe.funcs.iter().find(|f| f.name == "f").unwrap();
    assert_eq!(f.body.len(), 3, "expected [let arr, store, return], got {:?}", f.body);
    let (a_slot, arr_slot) = (slot(f, "a"), slot(f, "arr"));
    let w = RegionCapsuleWitness {
        baseline: golda::compile_to_sir_with_tier(&mk(0), golda::ast::OptTier::O0).unwrap(),
        candidate: golda::compile_to_sir_with_tier(&mk(1), golda::ast::OptTier::O0).unwrap(),
        function: "f".to_string(), baseline_range: (1, 2), candidate_range: (1, 2),
        live_in_slots: vec![a_slot, arr_slot], live_out_slots: vec![arr_slot],
        cases: vec![RegionCase { inputs: vec![Value::Int(41), Value::Array(vec![Value::Int(0), Value::Int(0)])], fuel: 10_000 }],
    };
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseMismatch { case: 0 }));
}

#[test]
fn p7_phase2_fuel_exhaustion_mid_cases_reports_actual_case() {
    let src = "fn f(a: int, b: int) -> int { let mut t = a + b\nlet mut c = t * 2\nreturn c }\nfn main() -> int { return f(0, 0) }";
    let w = region_witness(src, src, (0, 2), (0, 2), vec![0, 1], vec![3], vec![
        RegionCase { inputs: vec![Value::Int(3), Value::Int(4)], fuel: 10_000 },
        RegionCase { inputs: vec![Value::Int(5), Value::Int(6)], fuel: 10_000 },
        RegionCase { inputs: vec![Value::Int(7), Value::Int(8)], fuel: 1 },
    ]);
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseInconclusive { case: 2 }));
}

#[test]
fn p7_phase2_trap_in_region_is_inconclusive_not_agree() {
    // Statically proven non-zero divisor (frontend accepts a / b); the
    // adversarial case input b=0 violates the declared interval, which
    // capsule cases (raw values) do not enforce — both engines trap.
    let src = "fn f(a: int, b: int[1..100]) -> int { let mut t = a / b\nlet mut c = t\nreturn c }\nfn main() -> int { return f(0, 1) }";
    let w = region_witness(src, src, (0, 2), (0, 2), vec![0, 1], vec![2],
        vec![RegionCase { inputs: vec![Value::Int(10), Value::Int(0)], fuel: 10_000 }]);
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseInconclusive { case: 0 }));
}

#[test]
fn p7_phase2_vm_leg_failure_reports_actual_case_index() {
    // Case 0 agrees on both engines; case 1 carries a Bool where the live-in
    // slot is Int — the VM frame-entry type check (and the tree evaluator)
    // refuse it there. The deny must name case 1, not a hardcoded case 0.
    let src = "fn f(a: int, b: int) -> int { let mut t = a + b\nlet mut c = t * 2\nreturn c }\nfn main() -> int { return f(0, 0) }";
    let w = region_witness(src, src, (0, 2), (0, 2), vec![0, 1], vec![3], vec![
        RegionCase { inputs: vec![Value::Int(3), Value::Int(4)], fuel: 10_000 },
        RegionCase { inputs: vec![Value::Int(1), Value::Bool(true)], fuel: 10_000 },
    ]);
    assert_eq!(check_region_capsule(&w), CapsuleVerdict::Deny(CapsuleDeny::CaseInconclusive { case: 1 }));
}

#[test]
fn p7_phase2_with_region_prepare_failure_is_err_not_panic() {
    // 4097 locals exceeds the VM locals_per_frame preparation limit: the
    // prepare failure class the capsule checker maps to
    // CaseInconclusive{current case} exists and is a plain Err.
    let locals: Vec<LocalSlot> = (0..4097).map(|n| LocalSlot {
        name: format!("l{n}"), qword_count: 1, ty: Type::int(),
    }).collect();
    let f = SirFunc {
        name: "f".to_string(), params: vec![], ret_ty: Type::int(), is_pure: false, is_async: false,
        locals, body: vec![SirStmt::Let { slot: 0, init: SirExpr::Int(1) }], span: Span::new(0, 0),
    };
    let p = CompiledProgram { funcs: vec![f], strings: vec![], structs: vec![], enums: vec![], report: SuperoptReport::default() };
    assert!(golda::oracle_vm::PreparedProgram::with_region(&p, "f", (0, 1), &[]).is_err());
}

// --- Phase 3: audit-driven pins ---
// Nested interference: a conditional write to the forwarded element inside
// the window must deny even though the top-level statement is an `If`.

#[test]
fn p7_phase3_load_forwarding_nested_interference_denies() {
    let f = func();
    let (arr, a) = (slot(&f, "arr"), slot(&f, "a"));
    let dst = slot(&f, "flag");
    let store = idx_assign(arr, SirExpr::Int(2), SirExpr::Var(a));
    let load = load_stmt(dst, arr, SirExpr::Int(2));
    let forwarded = assign(dst, SirExpr::Var(a));
    let cond_if = |body: Vec<SirStmt>| SirStmt::If {
        cond: SirExpr::Var(dst), then_body: body, else_body: vec![],
    };
    // Conditional aliasing write inside the window.
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), cond_if(vec![idx_assign(arr, SirExpr::Int(2), SirExpr::Int(9))]), load.clone()],
        vec![store.clone(), cond_if(vec![idx_assign(arr, SirExpr::Int(2), SirExpr::Int(9))]), forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "nested conditional write");
    // Conditional rebind of the stored value's slot inside the window.
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), cond_if(vec![assign(a, SirExpr::Int(0))]), load.clone()],
        vec![store.clone(), cond_if(vec![assign(a, SirExpr::Int(0))]), forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "nested value rebind");
    // Nested write through a loop body.
    let w = stmt_wit("load_forwarding",
        vec![store.clone(),
             SirStmt::While { cond: SirExpr::Var(dst), body: vec![idx_assign(arr, SirExpr::Int(2), SirExpr::Int(9))] },
             load.clone()],
        vec![store.clone(),
             SirStmt::While { cond: SirExpr::Var(dst), body: vec![idx_assign(arr, SirExpr::Int(2), SirExpr::Int(9))] },
             forwarded.clone()]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "loop-body write");
    // Positive control: nested pure statement does not over-deny.
    let x = slot(&f, "x");
    let w = stmt_wit("load_forwarding",
        vec![store.clone(), cond_if(vec![assign(x, SirExpr::Int(5))]), load.clone()],
        vec![store.clone(), cond_if(vec![assign(x, SirExpr::Int(5))]), forwarded]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "nested pure control");
}

#[test]
fn p7_s6_stmt_sites_positive_and_negative_witnesses() {
    let f = func();
    let (a, idx, flag) = (slot(&f, "a"), slot(&f, "idx"), slot(&f, "flag"));
    let ret = |e: SirExpr| SirStmt::Return(Some(e));
    let sel = |c: SirExpr, t: SirExpr, e: SirExpr| SirExpr::Select {
        cond: Box::new(c), then_val: Box::new(t), else_val: Box::new(e),
    };
    let div = bin(BinOp::Div, SirExpr::Var(a), SirExpr::Var(a));

    // self_assign_elimination: x = x ==> (dropped).
    let w = stmt_wit("self_assign_elimination", vec![assign(a, SirExpr::Var(a))], vec![]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept);
    let w = stmt_wit("self_assign_elimination", vec![assign(a, SirExpr::Var(idx))], vec![]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "other slot read");
    let w = stmt_wit("self_assign_elimination", vec![assign(a, SirExpr::Var(a))], vec![assign(a, SirExpr::Var(a))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "statement kept");

    // const_branch_elimination: literal cond splices the taken branch.
    let if_true = SirStmt::If { cond: SirExpr::Bool(true), then_body: vec![ret(SirExpr::Int(1))], else_body: vec![ret(SirExpr::Int(2))] };
    let w = stmt_wit("const_branch_elimination", vec![if_true.clone()], vec![ret(SirExpr::Int(1))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept);
    let w = stmt_wit("const_branch_elimination", vec![if_true], vec![ret(SirExpr::Int(2))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "untaken branch spliced");
    let if_false = SirStmt::If { cond: SirExpr::Bool(false), then_body: vec![ret(SirExpr::Int(1))], else_body: vec![ret(SirExpr::Int(2))] };
    let w = stmt_wit("const_branch_elimination", vec![if_false], vec![ret(SirExpr::Int(2))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept);
    let if_var = SirStmt::If { cond: SirExpr::Var(flag), then_body: vec![ret(SirExpr::Int(1))], else_body: vec![ret(SirExpr::Int(2))] };
    let w = stmt_wit("const_branch_elimination", vec![if_var], vec![ret(SirExpr::Int(1))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "non-literal cond");

    // branchless_select: both spellings accept on droppable arms.
    let if_assign = SirStmt::If { cond: SirExpr::Var(flag), then_body: vec![assign(a, SirExpr::Int(1))], else_body: vec![assign(a, SirExpr::Int(2))] };
    let w = stmt_wit("branchless_select", vec![if_assign.clone()], vec![assign(a, sel(SirExpr::Var(flag), SirExpr::Int(1), SirExpr::Int(2)))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept);
    let if_ret = SirStmt::If { cond: SirExpr::Var(flag), then_body: vec![ret(SirExpr::Int(1))], else_body: vec![ret(SirExpr::Int(2))] };
    let w = stmt_wit("branchless_select", vec![if_ret.clone()], vec![ret(sel(SirExpr::Var(flag), SirExpr::Int(1), SirExpr::Int(2)))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept);
    // Trapping arm values deny DroppedTrap (cmov may evaluate both arms).
    let if_div = SirStmt::If { cond: SirExpr::Var(flag), then_body: vec![assign(a, div.clone())], else_body: vec![assign(a, SirExpr::Int(2))] };
    let w = stmt_wit("branchless_select", vec![if_div], vec![assign(a, sel(SirExpr::Var(flag), div.clone(), SirExpr::Int(2)))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "trapping then-arm");
    let if_div2 = SirStmt::If { cond: SirExpr::Var(flag), then_body: vec![ret(SirExpr::Int(1))], else_body: vec![ret(div.clone())] };
    let w = stmt_wit("branchless_select", vec![if_div2], vec![ret(sel(SirExpr::Var(flag), SirExpr::Int(1), div))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "trapping else-arm");
    // Mismatched target slots deny.
    let if_mismatch = SirStmt::If { cond: SirExpr::Var(flag), then_body: vec![assign(a, SirExpr::Int(1))], else_body: vec![assign(idx, SirExpr::Int(2))] };
    let w = stmt_wit("branchless_select", vec![if_mismatch], vec![assign(a, sel(SirExpr::Var(flag), SirExpr::Int(1), SirExpr::Int(2)))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "slot mismatch");
}

#[test]
fn p7_s7_let_assign_collapse_and_dead_unread_store_witnesses() {
    let mut f = func();
    let (a, idx, arr) = (slot(&f, "a"), slot(&f, "idx"), slot(&f, "arr"));
    let div = bin(BinOp::Div, SirExpr::Var(a), SirExpr::Var(a));
    let call = call_f();

    // let_assign_collapse: [Let{s, i}, Assign{s, v}] ==> [Let{s, v}].
    let w = stmt_wit("let_assign_collapse",
        vec![let_stmt(idx, SirExpr::Int(0)), assign(idx, SirExpr::Var(a))],
        vec![let_stmt(idx, SirExpr::Var(a))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept);
    let w = stmt_wit("let_assign_collapse",
        vec![let_stmt(idx, div.clone()), assign(idx, SirExpr::Int(1))],
        vec![let_stmt(idx, SirExpr::Int(1))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "trapping init");
    let w = stmt_wit("let_assign_collapse",
        vec![let_stmt(idx, call), assign(idx, SirExpr::Int(1))],
        vec![let_stmt(idx, SirExpr::Int(1))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedEffect), "call init");
    let bulk = SirExpr::ArrayLit { slot: arr, elems: vec![SirExpr::Int(1), SirExpr::Int(2)] };
    let w = stmt_wit("let_assign_collapse",
        vec![let_stmt(idx, bulk), assign(idx, SirExpr::Int(1))],
        vec![let_stmt(idx, SirExpr::Int(1))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "bulk literal init");
    let w = stmt_wit("let_assign_collapse",
        vec![let_stmt(idx, SirExpr::Int(0)), assign(idx, SirExpr::Var(idx))],
        vec![let_stmt(idx, SirExpr::Var(idx))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "self-read value");
    let w = stmt_wit("let_assign_collapse",
        vec![let_stmt(idx, SirExpr::Int(0)), assign(a, SirExpr::Int(1))],
        vec![let_stmt(a, SirExpr::Int(1))]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "slot mismatch");

    // dead_unread_store: function-wide unread + non-param + droppable.
    // The checker scans func.body, so pin the body per case.
    f.body = vec![SirStmt::Return(Some(SirExpr::Var(a)))];
    let w = stmt_wit("dead_unread_store", vec![let_stmt(arr, SirExpr::Int(1))], vec![]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "unread let");
    let w = stmt_wit("dead_unread_store", vec![assign(arr, SirExpr::Int(1))], vec![]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Accept, "unread assign");
    let w = stmt_wit("dead_unread_store", vec![let_stmt(a, SirExpr::Int(1))], vec![]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "parameter slot");
    let w = stmt_wit("dead_unread_store", vec![let_stmt(arr, div)], vec![]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::DroppedTrap), "trapping value");
    f.body = vec![SirStmt::Return(Some(SirExpr::Var(arr)))];
    let w = stmt_wit("dead_unread_store", vec![let_stmt(arr, SirExpr::Int(1))], vec![]);
    assert_eq!(check_stmt_witness(&w, &f), WitnessVerdict::Deny(WitnessDeny::PatternMismatch), "slot read in body");
}
