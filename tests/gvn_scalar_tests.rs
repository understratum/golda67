#![forbid(unsafe_code)]
//! S17 / design §C8: windowed stmt-witness gating of the two GVN
//! scalar steps in `rewrite_expr_gvn_mem` — copy-alias (1b:
//! `Var(slot)` -> `Var(src)`) and gvn_available (2: key expr ->
//! `Var(avail)`). The checker never reads the site's u32 version
//! counters: it replays the window [def, between..., use] by
//! position (any write to a stable slot between def/use or
//! anywhere in the use stmt denies; for load-bearing keys, mem
//! writes to read bases and calls in the between window deny),
//! re-derives the key's producible shape and locates the replaced
//! occurrence by exhaustive single-substitution search. All
//! obligations are deterministic, so deny is hard at any policy
//! (`admit_gvn_window`).

use golda::ast::{BinOp, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, TargetOs, Type};
use golda::span::Span;
use golda::trust::{admit_gvn_window, check_stmt_witness, StmtWitness, WitnessDeny, WitnessVerdict};
use std::process::Command;

fn iv_full() -> Interval {
    Interval::full_i64()
}
fn var(s: usize) -> SirExpr {
    SirExpr::Var(s)
}
fn int(v: i64) -> SirExpr {
    SirExpr::Int(v)
}
fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
    SirExpr::Binary { op, lhs: Box::new(l), rhs: Box::new(r), lhs_iv: iv_full(), rhs_iv: iv_full() }
}
fn add(l: SirExpr, r: SirExpr) -> SirExpr {
    bin(BinOp::Add, l, r)
}
fn index(base_slot: usize, idx: SirExpr) -> SirExpr {
    SirExpr::Index { base_slot, idx: Box::new(idx), elem_size: 8 }
}
fn call(name: &str, args: Vec<SirExpr>) -> SirExpr {
    SirExpr::Call { func_name: name.to_string(), args }
}
fn let_(slot: usize, init: SirExpr) -> SirStmt {
    SirStmt::Let { slot, init }
}
fn assign(slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::Assign { slot, val }
}
fn expr(e: SirExpr) -> SirStmt {
    SirStmt::Expr(e)
}
fn if_(cond: SirExpr, then_body: Vec<SirStmt>, else_body: Vec<SirStmt>) -> SirStmt {
    SirStmt::If { cond, then_body, else_body }
}
fn while_(body: Vec<SirStmt>) -> SirStmt {
    SirStmt::While { cond: SirExpr::Bool(true), body }
}
fn index_assign(base_slot: usize, idx: SirExpr, val: SirExpr) -> SirStmt {
    SirStmt::IndexAssign { base_slot, idx, val }
}
fn field_assign(base_slot: usize, val: SirExpr) -> SirStmt {
    SirStmt::FieldAssign { base_slot, offset_slots: 0, val }
}

/// Ten int locals (slots 0..9), with per-test type overrides.
/// Slot convention: 1/2 = key deps (or copy src), 3 = between
/// target, 4 = use target, 5 = avail / copy slot, 7 = load base.
fn func_with(overrides: &[(usize, Type)]) -> SirFunc {
    let mut locals: Vec<LocalSlot> = (0..10)
        .map(|i| LocalSlot { name: format!("s{i}"), ty: Type::Int(iv_full()), qword_count: 1 })
        .collect();
    for (i, t) in overrides {
        locals[*i].ty = t.clone();
    }
    SirFunc {
        name: "f".to_string(),
        params: Vec::new(),
        ret_ty: Type::Int(iv_full()),
        is_pure: false,
        is_async: false,
        locals,
        body: Vec::new(),
        span: Span::default(),
    }
}

fn verdict(w: &StmtWitness) -> WitnessVerdict {
    check_stmt_witness(w, &func_with(&[]))
}
fn verdict_f(w: &StmtWitness, f: &SirFunc) -> WitnessVerdict {
    check_stmt_witness(w, f)
}
fn wit(rule: &str, before: Vec<SirStmt>, after: Vec<SirStmt>) -> StmtWitness {
    StmtWitness { rule: rule.to_string(), before, after, callee: None }
}
fn wit_ca(before: Vec<SirStmt>, after: Vec<SirStmt>) -> StmtWitness {
    wit("copy_alias", before, after)
}
fn wit_gv(before: Vec<SirStmt>, after: Vec<SirStmt>) -> StmtWitness {
    wit("gvn_available", before, after)
}

const WD_E: WitnessDeny = WitnessDeny::DroppedEffect;
const WD_P: WitnessDeny = WitnessDeny::PatternMismatch;
const WD_OT: WitnessDeny = WitnessDeny::OperandType;

// ---------- copy_alias ----------

#[test]
fn copy_alias_accept_clean_window() {
    let w = wit_ca(
        vec![let_(5, var(1)), assign(3, int(7)), assign(4, var(5))],
        vec![let_(5, var(1)), assign(3, int(7)), assign(4, var(1))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn copy_alias_deny_src_write_between() {
    let w = wit_ca(
        vec![let_(5, var(1)), assign(1, int(9)), assign(4, var(5))],
        vec![let_(5, var(1)), assign(1, int(9)), assign(4, var(1))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn copy_alias_deny_slot_write_between() {
    let w = wit_ca(
        vec![let_(5, var(1)), assign(5, int(9)), assign(4, var(5))],
        vec![let_(5, var(1)), assign(5, int(9)), assign(4, var(1))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// §C8 adversarial: dep-slot write hidden in a nested If body
/// inside the window — the F4 walker recurses with kill semantics.
#[test]
fn copy_alias_deny_src_write_hidden_in_if_body() {
    let hidden = if_(var(2), vec![assign(1, int(9))], Vec::new());
    let w = wit_ca(
        vec![let_(5, var(1)), hidden.clone(), assign(4, var(5))],
        vec![let_(5, var(1)), hidden, assign(4, var(1))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn copy_alias_deny_forged_after_expr() {
    let w = wit_ca(
        vec![let_(5, var(1)), assign(4, var(5))],
        vec![let_(5, var(1)), assign(4, var(9))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn copy_alias_deny_use_stmt_without_occurrence() {
    let w = wit_ca(
        vec![let_(5, var(1)), assign(4, var(3))],
        vec![let_(5, var(1)), assign(4, var(3))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn copy_alias_deny_def_not_a_var_copy() {
    let w = wit_ca(
        vec![let_(5, int(0)), assign(4, var(5))],
        vec![let_(5, int(0)), assign(4, var(1))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn copy_alias_deny_type_mismatch() {
    let f = func_with(&[(5, Type::Bool)]);
    let w = wit_ca(
        vec![let_(5, var(1)), assign(4, var(5))],
        vec![let_(5, var(1)), assign(4, var(1))],
    );
    assert_eq!(verdict_f(&w, &f), WitnessVerdict::Deny(WD_OT));
}

#[test]
fn copy_alias_deny_non_scalar_types() {
    let arr = Type::Array(Box::new(Type::Int(iv_full())), 4);
    let f = func_with(&[(5, arr.clone()), (1, arr)]);
    let w = wit_ca(
        vec![let_(5, var(1)), assign(4, var(5))],
        vec![let_(5, var(1)), assign(4, var(1))],
    );
    assert_eq!(verdict_f(&w, &f), WitnessVerdict::Deny(WD_OT));
}

// ---------- gvn_available ----------

#[test]
fn gvn_accept_clean_scalar_key() {
    let key = add(var(1), var(2));
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(3, int(7)), assign(4, key.clone())],
        vec![let_(5, key.clone()), assign(3, int(7)), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

/// Occurrence located modulo commutativity (site canonicalizes
/// commutative operands in ValueKey; the checker accepts either
/// order when searching for the single replaced occurrence).
#[test]
fn gvn_accept_commuted_use() {
    let w = wit_gv(
        vec![let_(5, add(var(1), var(2))), assign(4, add(var(2), var(1)))],
        vec![let_(5, add(var(1), var(2))), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

/// Positive control: a Call between def and use is harmless for a
/// purely scalar key (the site's scalar versions do not bump on
/// calls; only load-bearing keys get the kill-all rule).
#[test]
fn gvn_accept_call_between_for_scalar_key() {
    let key = add(var(1), var(2));
    let w = wit_gv(
        vec![let_(5, key.clone()), expr(call("touch", vec![var(9)])), assign(4, key.clone())],
        vec![let_(5, key.clone()), expr(call("touch", vec![var(9)])), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

#[test]
fn gvn_deny_dep_write_between() {
    let key = add(var(1), var(2));
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(2, int(9)), assign(4, key.clone())],
        vec![let_(5, key.clone()), assign(2, int(9)), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn gvn_deny_avail_write_between() {
    let key = add(var(1), var(2));
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(5, int(9)), assign(4, key.clone())],
        vec![let_(5, key.clone()), assign(5, int(9)), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// §C8 adversarial: dep-slot write hidden in a While body inside
/// the window (loop bodies = kills).
#[test]
fn gvn_deny_dep_write_hidden_in_while_body() {
    let key = add(var(1), var(2));
    let hidden = while_(vec![assign(1, int(9))]);
    let w = wit_gv(
        vec![let_(5, key.clone()), hidden.clone(), assign(4, key.clone())],
        vec![let_(5, key.clone()), hidden, assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// The use stmt itself writing a stable slot denies (position
/// replay covers the whole use statement, not just `between`).
#[test]
fn gvn_deny_dep_write_in_use_stmt() {
    let key = add(var(1), var(2));
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(1, key.clone())],
        vec![let_(5, key.clone()), assign(1, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn gvn_accept_load_bearing_clean_window() {
    let key = index(7, var(1));
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(3, int(7)), assign(4, key.clone())],
        vec![let_(5, key.clone()), assign(3, int(7)), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Accept);
}

/// §C8 adversarial: mem write to the load-bearing key's base —
/// IndexAssign, FieldAssign and Call kills, three denies.
#[test]
fn gvn_deny_indexassign_to_load_base() {
    let key = index(7, var(1));
    let w = wit_gv(
        vec![let_(5, key.clone()), index_assign(7, var(2), int(0)), assign(4, key.clone())],
        vec![let_(5, key.clone()), index_assign(7, var(2), int(0)), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn gvn_deny_fieldassign_to_load_base() {
    let key = index(7, var(1));
    let w = wit_gv(
        vec![let_(5, key.clone()), field_assign(7, int(0)), assign(4, key.clone())],
        vec![let_(5, key.clone()), field_assign(7, int(0)), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn gvn_deny_call_kill_for_load_bearing_key() {
    let key = index(7, var(1));
    let w = wit_gv(
        vec![let_(5, key.clone()), expr(call("mutate", vec![var(7)])), assign(4, key.clone())],
        vec![let_(5, key.clone()), expr(call("mutate", vec![var(7)])), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

#[test]
fn gvn_deny_mem_write_in_use_stmt() {
    let key = index(7, var(1));
    let w = wit_gv(
        vec![let_(5, key.clone()), index_assign(7, var(2), key.clone())],
        vec![let_(5, key.clone()), index_assign(7, var(2), var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// §C8 adversarial: forged witness — the recorded after-expr does
/// not equal the use stmt with the key replaced by Var(avail).
#[test]
fn gvn_deny_forged_after_expr() {
    let key = add(var(1), var(2));
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(4, key.clone())],
        vec![let_(5, key.clone()), assign(4, var(9))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn gvn_deny_forged_window_def_altered_in_after() {
    let key = add(var(1), var(2));
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(4, key.clone())],
        vec![let_(5, add(var(1), var(1))), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn gvn_deny_use_stmt_without_occurrence() {
    let key = add(var(1), var(2));
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(4, var(3))],
        vec![let_(5, key.clone()), assign(4, var(3))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

/// Keys the site never records in gvn_available (literal defs go
/// to the const branch; Call-containing exprs have no ValueKey)
/// deny at the producible-shape re-derivation.
#[test]
fn gvn_deny_literal_key() {
    let w = wit_gv(
        vec![let_(5, int(3)), assign(4, int(3))],
        vec![let_(5, int(3)), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn gvn_deny_call_key_not_producible() {
    let key = call("f", vec![var(1)]);
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(4, key.clone())],
        vec![let_(5, key.clone()), assign(4, var(5))],
    );
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_P));
}

#[test]
fn gvn_deny_avail_slot_array_typed() {
    let arr = Type::Array(Box::new(Type::Int(iv_full())), 4);
    let f = func_with(&[(5, arr)]);
    let key = add(var(1), var(2));
    let w = wit_gv(
        vec![let_(5, key.clone()), assign(4, key.clone())],
        vec![let_(5, key.clone()), assign(4, var(5))],
    );
    assert_eq!(verdict_f(&w, &f), WitnessVerdict::Deny(WD_OT));
}

/// §C8 adversarial: version-counter wrap. At the site, validity is
/// `ver(slot) == recorded_ver` over u32 counters — after 2^32
/// bumps of a dep slot the counter aliases and the site pre-check
/// passes again. (Synthetic API-level stand-in: actually emitting
/// 2^32 writes is infeasible; the checker never reads counters at
/// all.) Position replay sees the writes themselves, so any
/// number of dep writes in the window denies — wrap-immune.
#[test]
fn gvn_deny_repeated_dep_writes_window_replay() {
    let key = add(var(1), var(2));
    let mut before = vec![let_(5, key.clone())];
    let mut after = vec![let_(5, key.clone())];
    for i in 0..4 {
        before.push(assign(1, int(i)));
        after.push(assign(1, int(i)));
    }
    before.push(assign(4, key.clone()));
    after.push(assign(4, var(5)));
    let w = wit_gv(before, after);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));

    // Same for copy_alias: repeated src writes (the fiction of a
    // wrapped u32 version aliasing back to the recorded value).
    let mut before = vec![let_(5, var(1))];
    let mut after = vec![let_(5, var(1))];
    for i in 0..4 {
        before.push(assign(1, int(i)));
        after.push(assign(1, int(i)));
    }
    before.push(assign(4, var(5)));
    after.push(assign(4, var(1)));
    let w = wit_ca(before, after);
    assert_eq!(verdict(&w), WitnessVerdict::Deny(WD_E));
}

/// Admission accounting: accept increments `p7_admitted`; deny
/// records the rejected class and returns false (hard deny —
/// `admit_gvn_window` takes no policy).
#[test]
fn admit_gvn_window_counts_accept_and_deny() {
    let f = func_with(&[]);
    let key = add(var(1), var(2));
    let ok = wit_gv(
        vec![let_(5, key.clone()), assign(4, key.clone())],
        vec![let_(5, key.clone()), assign(4, var(5))],
    );
    let bad = wit_gv(
        vec![let_(5, key.clone()), assign(1, int(9)), assign(4, key.clone())],
        vec![let_(5, key.clone()), assign(1, int(9)), assign(4, var(5))],
    );
    let mut report = SuperoptReport::default();
    assert!(admit_gvn_window(&ok, &f, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert!(!admit_gvn_window(&bad, &f, &mut report));
    assert_eq!(report.p7_admitted, 1);
    assert_eq!(report.p7_rejected_dropped_effect, 1);
}

// ---------- site level (end-to-end) ----------

fn run_src(src: &str, tag: &str) -> (String, SuperoptReport) {
    let dir = std::env::temp_dir();
    let sp = dir.join(format!("golda_gvn_{tag}_{}.gld", std::process::id()));
    let bp = dir.join(format!("golda_gvn_{tag}_{}", std::process::id()));
    std::fs::write(&sp, src).unwrap();
    let art = golda::compile_file_to_path(&sp, &bp, TargetOs::LinuxX86_64).unwrap();
    let report = art.program.report.clone();
    let out = Command::new(&bp).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = std::fs::remove_file(&sp);
    let _ = std::fs::remove_file(&bp);
    (stdout, report)
}

/// Site level: a clean commuted-expression GVN fire still fires
/// end-to-end (elimination counter moves post-admission; both
/// operands orders print the same value).
#[test]
fn site_clean_commuted_gvn_still_fires() {
    let src = r#"
        fn f(a: int, b: int) -> int {
            let x = a + b
            let y = b + a
            println(x)
            println(y)
            return 0
        }
        fn main() -> int { return f(3, 4) }
    "#;
    let (out, report) = run_src(src, "commuted");
    assert_eq!(out, "7\n7\n");
    assert!(report.ssa_gvn_eliminations >= 1, "expected a gated GVN fire, report: {report:?}");
}

/// Site level: a clean copy-alias fire still fires end-to-end.
#[test]
fn site_clean_copy_alias_still_fires() {
    let src = r#"
        fn f(a: int) -> int {
            let t = a * 3
            let u = t
            println(u)
            println(t)
            return 0
        }
        fn main() -> int { return f(5) }
    "#;
    let (out, report) = run_src(src, "copyalias");
    assert_eq!(out, "15\n15\n");
    assert!(report.ssa_gvn_eliminations >= 1, "expected a gated GVN fire, report: {report:?}");
}

/// Site level semantics pin: after `a = 99`, the second `a + b`
/// must NOT reuse the first sum (7); it prints 103. (At source
/// shapes like this, earlier SSA passes may neutralize the
/// hazard before the gate — the gate-level stale-version deny
/// itself is pinned checker-side by gvn_deny_dep_write_between
/// and the If/While hidden-write tests; cf. S16 lesson.)
#[test]
fn site_stale_dep_value_not_reused() {
    let src = r#"
        fn f(a0: int, b: int) -> int {
            let mut a = a0
            let x = a + b
            a = 99
            let y = a + b
            println(x)
            println(y)
            return 0
        }
        fn main() -> int { return f(3, 4) }
    "#;
    let (out, _report) = run_src(src, "staledep");
    assert_eq!(out, "7\n103\n");
}

/// Site level semantics pin: a store to the array between two
/// loads must not let the second load reuse the first value
/// (wrong reuse would print 5 twice instead of 99). Gate-level
/// load-base denies are pinned checker-side
/// (gvn_deny_indexassign_to_load_base et al.).
#[test]
fn site_load_bearing_stale_value_not_reused() {
    let src = r#"
        fn f(v: int) -> int {
            let mut a: [int; 4] = [0; 4]
            a[1] = v
            let x = a[1]
            a[1] = 99
            let y = a[1]
            println(x)
            println(y)
            return 0
        }
        fn main() -> int { return f(5) }
    "#;
    let (out, _report) = run_src(src, "loadb");
    assert_eq!(out, "5\n99\n");
}
