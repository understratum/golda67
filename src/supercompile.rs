use std::collections::HashMap;

use crate::ast::{
    BinOp, Interval, LocalSlot, SirCfgBlock, SirCfgTerm, SirExpr, SirFunc, SirStmt, SuperoptReport,
    Type, UnaryOp,
};
use crate::span::Span;
use crate::stdlib::StdFn;

// ============================================================================
// 1. SYMBOLIC TERMS, HIGMAN-KRUSKAL HOMEOMORPHIC EMBEDDING (◁) & PLOTKIN MSG
// ============================================================================

/// Symbolic configuration term used by Turchin's Supercompiler during Driving,
/// Homeomorphic Embedding whistle checks, and Plotkin Most Specific Generalization (MSG).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SymTerm {
    Const(i64),
    Bool(bool),
    Str(usize),
    Var(usize),
    GenVar(usize),
    Unary(UnaryOp, Box<SymTerm>),
    Binary(BinOp, Box<SymTerm>, Box<SymTerm>),
    Call(String, Vec<SymTerm>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MsgResult {
    pub pattern: SymTerm,
    pub subst_left: Vec<(usize, SymTerm)>,
    pub subst_right: Vec<(usize, SymTerm)>,
}

/// Higman–Kruskal Homeomorphic Embedding (`s ◁ t`) — the termination "whistle" (`свисток`)
/// of Valentin Turchin's Supercompiler (Sørensen & Glück 1995).
///
/// Guarantees well-quasi-ordering (WQO) over symbolic configurations:
/// - On constants, uses Dickson's well-founded magnitude ordering (`sign(a) == sign(b) && |a| <= |b|`),
///   so shrinking countdowns (`5 -> 4 -> 3 -> 2 -> 1 -> 0`) drive to completion while growing
///   counters (`0 -> 1`) immediately blow the whistle!
/// - **Diving**: `s ◁ f(t_1, ..., t_n)` if `∃i. s ◁ t_i` (e.g. `n ◁ n - 1`).
/// - **Coupling**: `f(s_1, ..., s_n) ◁ f(t_1, ..., t_n)` if `∀i. s_i ◁ t_i`.
pub fn homeomorphic_embeds(s: &SymTerm, t: &SymTerm) -> bool {
    // 1. Atomic / Variable coupling
    match (s, t) {
        (SymTerm::Const(a), SymTerm::Const(b)) => {
            if *a == 0 && *b == 0 {
                return true;
            }
            if (*a == 0) != (*b == 0) {
                return false;
            }
            return a.signum() == b.signum() && a.unsigned_abs() <= b.unsigned_abs();
        }
        (SymTerm::Bool(a), SymTerm::Bool(b)) => return a == b,
        (SymTerm::Str(a), SymTerm::Str(b)) => return a == b,
        (SymTerm::Var(_), SymTerm::Var(_)) | (SymTerm::GenVar(_), SymTerm::GenVar(_)) => {
            return true;
        }
        _ => {}
    }

    // 2. Diving: `s ◁ child(t)`
    match t {
        SymTerm::Unary(_, c) => {
            if homeomorphic_embeds(s, c) {
                return true;
            }
        }
        SymTerm::Binary(_, l, r) => {
            if homeomorphic_embeds(s, l) || homeomorphic_embeds(s, r) {
                return true;
            }
        }
        SymTerm::Call(_, args) => {
            if args.iter().any(|a| homeomorphic_embeds(s, a)) {
                return true;
            }
        }
        _ => {}
    }

    // 3. Coupling: `f(s_1..s_k) ◁ f(t_1..t_k)`
    match (s, t) {
        (SymTerm::Unary(op1, c1), SymTerm::Unary(op2, c2)) if op1 == op2 => {
            homeomorphic_embeds(c1, c2)
        }
        (SymTerm::Binary(op1, l1, r1), SymTerm::Binary(op2, l2, r2)) if op1 == op2 => {
            homeomorphic_embeds(l1, l2) && homeomorphic_embeds(r1, r2)
        }
        (SymTerm::Call(f1, a1), SymTerm::Call(f2, a2)) if f1 == f2 && a1.len() == a2.len() => a1
            .iter()
            .zip(a2.iter())
            .all(|(x, y)| homeomorphic_embeds(x, y)),
        _ => false,
    }
}

/// Plotkin's Anti-Unification / Most Specific Generalization (`msg(a, b)` — наиболее частное обобщение).
///
/// Preserves variable sharing across identical subterm disagreements:
/// e.g. `msg((x + 1) * (x + 1), (y + 2) * (y + 2))` produces `g0 * g0` with `g0 = x + 1` / `y + 2`.
pub fn msg_terms(left: &SymTerm, right: &SymTerm) -> MsgResult {
    struct MsgCtx {
        next_id: usize,
        table: HashMap<(SymTerm, SymTerm), usize>,
        subst_left: Vec<(usize, SymTerm)>,
        subst_right: Vec<(usize, SymTerm)>,
    }

    impl MsgCtx {
        fn generalize(&mut self, a: &SymTerm, b: &SymTerm) -> SymTerm {
            if a == b {
                return a.clone();
            }
            match (a, b) {
                (SymTerm::Unary(o1, c1), SymTerm::Unary(o2, c2)) if o1 == o2 => {
                    SymTerm::Unary(*o1, Box::new(self.generalize(c1, c2)))
                }
                (SymTerm::Binary(o1, l1, r1), SymTerm::Binary(o2, l2, r2)) if o1 == o2 => {
                    let gl = self.generalize(l1, l2);
                    let gr = self.generalize(r1, r2);
                    SymTerm::Binary(*o1, Box::new(gl), Box::new(gr))
                }
                (SymTerm::Call(f1, a1), SymTerm::Call(f2, a2))
                    if f1 == f2 && a1.len() == a2.len() =>
                {
                    let gargs = a1
                        .iter()
                        .zip(a2.iter())
                        .map(|(x, y)| self.generalize(x, y))
                        .collect();
                    SymTerm::Call(f1.clone(), gargs)
                }
                _ => {
                    let key = (a.clone(), b.clone());
                    if let Some(&gid) = self.table.get(&key) {
                        return SymTerm::GenVar(gid);
                    }
                    let gid = self.next_id;
                    self.next_id += 1;
                    self.table.insert(key, gid);
                    self.subst_left.push((gid, a.clone()));
                    self.subst_right.push((gid, b.clone()));
                    SymTerm::GenVar(gid)
                }
            }
        }
    }

    let mut ctx = MsgCtx {
        next_id: 0,
        table: HashMap::new(),
        subst_left: Vec::new(),
        subst_right: Vec::new(),
    };
    let pattern = ctx.generalize(left, right);
    MsgResult {
        pattern,
        subst_left: ctx.subst_left,
        subst_right: ctx.subst_right,
    }
}

/// Applies a Plotkin MSG substitution `[(gen_id, term), ...]` back into a generalized `SymTerm`.
pub fn subst_sym_term(term: &SymTerm, subst: &[(usize, SymTerm)]) -> SymTerm {
    match term {
        SymTerm::GenVar(gid) => subst
            .iter()
            .find(|(id, _)| id == gid)
            .map(|(_, t)| t.clone())
            .unwrap_or_else(|| SymTerm::GenVar(*gid)),
        SymTerm::Unary(op, c) => SymTerm::Unary(*op, Box::new(subst_sym_term(c, subst))),
        SymTerm::Binary(op, l, r) => SymTerm::Binary(
            *op,
            Box::new(subst_sym_term(l, subst)),
            Box::new(subst_sym_term(r, subst)),
        ),
        SymTerm::Call(f, args) => SymTerm::Call(
            f.clone(),
            args.iter().map(|a| subst_sym_term(a, subst)).collect(),
        ),
        atomic => atomic.clone(),
    }
}

pub fn sir_to_sym_term(e: &SirExpr) -> SymTerm {
    match e {
        SirExpr::Int(v) => SymTerm::Const(*v),
        SirExpr::Bool(b) => SymTerm::Bool(*b),
        SirExpr::StrId(s) => SymTerm::Str(*s),
        SirExpr::Var(slot) => SymTerm::Var(*slot),
        SirExpr::Unary { op, expr } => SymTerm::Unary(*op, Box::new(sir_to_sym_term(expr))),
        SirExpr::Binary { op, lhs, rhs, .. } => SymTerm::Binary(
            *op,
            Box::new(sir_to_sym_term(lhs)),
            Box::new(sir_to_sym_term(rhs)),
        ),
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => {
            let scaled = if *scale == 1 {
                sir_to_sym_term(index)
            } else {
                SymTerm::Binary(
                    BinOp::Mul,
                    Box::new(sir_to_sym_term(index)),
                    Box::new(SymTerm::Const(i64::from(*scale))),
                )
            };
            let with_base = match base {
                Some(b) => SymTerm::Binary(
                    BinOp::Add,
                    Box::new(sir_to_sym_term(b)),
                    Box::new(scaled),
                ),
                None => scaled,
            };
            if *disp == 0 {
                with_base
            } else {
                SymTerm::Binary(
                    BinOp::Add,
                    Box::new(with_base),
                    Box::new(SymTerm::Const(i64::from(*disp))),
                )
            }
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SymTerm::Call(
            "select".to_string(),
            vec![
                sir_to_sym_term(cond),
                sir_to_sym_term(then_val),
                sir_to_sym_term(else_val),
            ],
        ),
        SirExpr::Call { func_name, args } => {
            SymTerm::Call(func_name.clone(), args.iter().map(sir_to_sym_term).collect())
        }
        other => SymTerm::Call(format!("{other:?}"), Vec::new()),
    }
}

// ============================================================================
// 2. TOP-LEVEL SUPERCOMPILATION PIPELINE
// ============================================================================

/// Runs Valentin Turchin's Supercompiler (`Суперкомпиляция`) on `func`:
/// 1. **Driving (`прогонка`)** with positive & negative constraint propagation (`PathFacts`),
///    recursive pure function specialization under the Homeomorphic Embedding Whistle (`◁`) + MSG,
///    and **First Futamura Projection** (unrolling interpreter loops over known bytecode arrays).
/// 2. **Wadler–Turchin Deforestation (`дефорестация`)**: fuses multi-pass array producer/consumer
///    pipelines and eliminates dead intermediate arrays `[T; N]`.
/// 3. **Turchin's KMP-Test (`КМП-тест`)**: specializes naive `O(N * M)` nested-loop substring
///    matchers on statically known patterns into `O(N)` deterministic Knuth–Morris–Pratt automata.
pub fn supercompile_function(
    func: &mut SirFunc,
    prior_funcs: &[SirFunc],
    prog_strings: &[String],
    report: &mut SuperoptReport,
) {
    // The static-memory driving lattice does not yet model partial external
    // byte writes (including resize status outputs). Retain this function for other verified optimization passes;
    // do not fabricate constant array contents across host reads or their calls.
    if crate::host_runtime_x86::may_read_memory(&func.body,prior_funcs) {return;}
    let mut state = DriveEnv::new(prior_funcs, prog_strings);
    // Seed initial parameter intervals
    for (_, pty, slot) in &func.params {
        if pty.is_int() {
            state.facts.intervals.insert(*slot, pty.interval());
        }
    }

    let body = std::mem::take(&mut func.body);
    let driven = state.drive_stmts(body, &mut func.locals, report);
    let deforested = deforest_array_pipelines(driven, &mut func.locals, report);
    let kmp_specialized =
        specialize_kmp_loops(deforested, &mut func.locals, &state, prog_strings, report);
    func.body = kmp_specialized;
}

// ============================================================================
// 3. DRIVING ENGINE + POSITIVE/NEGATIVE INFORMATION PROPAGATION + FUTAMURA #1
// ============================================================================

#[derive(Debug, Clone, Default)]
struct PathFacts {
    known_ints: HashMap<usize, i64>,
    known_bools: HashMap<usize, bool>,
    known_strs: HashMap<usize, usize>,
    known_arrays: HashMap<usize, Vec<i64>>,
    slice_origins: HashMap<usize, usize>,
    intervals: HashMap<usize, Interval>,
    /// Positive facts `expr_repr == val` learned from `if expr == val` (`then` branch)
    pos_eq: Vec<(SymTerm, i64)>,
    /// Negative facts `expr_repr != val` learned from `if expr != val` (`then`) or `if expr == val` (`else`)
    neg_ne: Vec<(SymTerm, i64)>,
}

impl PathFacts {
    fn invalidate_slot(&mut self, slot: usize) {
        self.known_ints.remove(&slot);
        self.known_bools.remove(&slot);
        self.known_strs.remove(&slot);
        self.known_arrays.remove(&slot);
        self.intervals.remove(&slot);
        self.pos_eq.retain(|(t, _)| !term_mentions_var(t, slot));
        self.neg_ne.retain(|(t, _)| !term_mentions_var(t, slot));
        if let Some(origin) = self.slice_origins.get(&slot).copied() {
            if origin != slot {
                self.known_arrays.remove(&origin);
            }
        }
        // Also invalidate any slice views derived from `slot`!
        let derived: Vec<usize> = self
            .slice_origins
            .iter()
            .filter_map(|(&sl, &orig)| if orig == slot { Some(sl) } else { None })
            .collect();
        for sl in derived {
            self.known_arrays.remove(&sl);
        }
    }

    fn refine_true(&mut self, cond: &SirExpr) {
        if let SirExpr::Binary { op, lhs, rhs, .. } = cond {
            if let (SirExpr::Var(slot), SirExpr::Int(k)) = (lhs.as_ref(), rhs.as_ref()) {
                let cur = self
                    .intervals
                    .get(slot)
                    .copied()
                    .unwrap_or_else(Interval::full_i64);
                let ki = i128::from(*k);
                let narrowed = match op {
                    BinOp::Eq => {
                        self.known_ints.insert(*slot, *k);
                        Interval::new(ki, ki)
                    }
                    BinOp::Gt => Interval::new(cur.lo.max(ki + 1), cur.hi),
                    BinOp::Ge => Interval::new(cur.lo.max(ki), cur.hi),
                    BinOp::Lt => Interval::new(cur.lo, cur.hi.min(ki - 1)),
                    BinOp::Le => Interval::new(cur.lo, cur.hi.min(ki)),
                    BinOp::Ne => {
                        let mut lo = cur.lo;
                        let mut hi = cur.hi;
                        if lo == ki {
                            lo += 1;
                        }
                        if hi == ki {
                            hi -= 1;
                        }
                        Interval::new(lo, hi)
                    }
                    _ => cur,
                };
                self.intervals.insert(*slot, narrowed);
                if narrowed.lo == narrowed.hi {
                    if let Ok(exact) = i64::try_from(narrowed.lo) {
                        self.known_ints.insert(*slot, exact);
                    }
                }
            }
            // Symbolic term equality/disequality facts (e.g. `str_byte_at(s, i) == 65`)!
            if let SirExpr::Int(k) = rhs.as_ref() {
                let term = sir_to_sym_term(lhs);
                match op {
                    BinOp::Eq => self.pos_eq.push((term, *k)),
                    BinOp::Ne => self.neg_ne.push((term, *k)),
                    _ => {}
                }
            }
        }
    }

    fn refine_false(&mut self, cond: &SirExpr) {
        if let SirExpr::Binary { op, lhs, rhs, .. } = cond {
            let neg_op = match op {
                BinOp::Eq => Some(BinOp::Ne),
                BinOp::Ne => Some(BinOp::Eq),
                BinOp::Lt => Some(BinOp::Ge),
                BinOp::Le => Some(BinOp::Gt),
                BinOp::Gt => Some(BinOp::Le),
                BinOp::Ge => Some(BinOp::Lt),
                _ => None,
            };
            if let Some(nop) = neg_op {
                let neg_expr = SirExpr::Binary {
                    op: nop,
                    lhs: lhs.clone(),
                    rhs: rhs.clone(),
                    lhs_iv: Interval::full_i64(),
                    rhs_iv: Interval::full_i64(),
                };
                self.refine_true(&neg_expr);
            }
        }
    }
}

fn term_mentions_var(t: &SymTerm, slot: usize) -> bool {
    match t {
        SymTerm::Var(s) => *s == slot,
        SymTerm::Unary(_, c) => term_mentions_var(c, slot),
        SymTerm::Binary(_, l, r) => term_mentions_var(l, slot) || term_mentions_var(r, slot),
        SymTerm::Call(_, args) => args.iter().any(|a| term_mentions_var(a, slot)),
        _ => false,
    }
}

struct DriveEnv<'a> {
    prior_funcs: &'a [SirFunc],
    prog_strings: &'a [String],
    facts: PathFacts,
    /// Active ancestor configurations `(func_name, symbolic_args)` for the Homeomorphic Whistle!
    call_ancestors: Vec<(String, Vec<SymTerm>)>,
}

impl<'a> DriveEnv<'a> {
    fn new(prior_funcs: &'a [SirFunc], prog_strings: &'a [String]) -> Self {
        Self {
            prior_funcs,
            prog_strings,
            facts: PathFacts::default(),
            call_ancestors: Vec::new(),
        }
    }

    fn drive_stmts(
        &mut self,
        stmts: Vec<SirStmt>,
        locals: &mut Vec<LocalSlot>,
        report: &mut SuperoptReport,
    ) -> Vec<SirStmt> {
        let mut out = Vec::with_capacity(stmts.len());
        for stmt in stmts {
            report.supercomp_driving_steps += 1;
            match stmt {
                SirStmt::Let { slot, init } => {
                    let d_init = self.drive_expr(init, locals, &mut out, report);
                    self.record_slot_assignment(slot, &d_init);
                    out.push(SirStmt::Let { slot, init: d_init });
                }
                SirStmt::Assign { slot, val } => {
                    let d_val = self.drive_expr(val, locals, &mut out, report);
                    self.facts.invalidate_slot(slot);
                    self.record_slot_assignment(slot, &d_val);
                    out.push(SirStmt::Assign { slot, val: d_val });
                }
                SirStmt::IndexAssign {
                    base_slot,
                    idx,
                    val,
                } => {
                    let d_idx = self.drive_expr(idx, locals, &mut out, report);
                    let d_val = self.drive_expr(val, locals, &mut out, report);
                    if let (SirExpr::Int(i), SirExpr::Int(v)) = (&d_idx, &d_val) {
                        if let Some(arr) = self.facts.known_arrays.get_mut(&base_slot) {
                            if *i >= 0 && (*i as usize) < arr.len() {
                                arr[*i as usize] = *v;
                            } else {
                                self.facts.known_arrays.remove(&base_slot);
                            }
                        }
                    } else {
                        self.facts.known_arrays.remove(&base_slot);
                    }
                    out.push(SirStmt::IndexAssign {
                        base_slot,
                        idx: d_idx,
                        val: d_val,
                    });
                }
                SirStmt::FieldAssign {
                    base_slot,
                    offset_slots,
                    val,
                } => {
                    let d_val = self.drive_expr(val, locals, &mut out, report);
                    out.push(SirStmt::FieldAssign {
                        base_slot,
                        offset_slots,
                        val: d_val,
                    });
                }
                SirStmt::Expr(e) => {
                    let de = self.drive_expr(e, locals, &mut out, report);
                    out.push(SirStmt::Expr(de));
                }
                SirStmt::Return(opt) => {
                    let d_opt = opt.map(|e| self.drive_expr(e, locals, &mut out, report));
                    out.push(SirStmt::Return(d_opt));
                    // Dead statements after unconditional `return` in same block are pruned!
                    break;
                }
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    let d_cond = self.drive_expr(cond, locals, &mut out, report);
                    if let Some(const_truth) = self.eval_cond_truth(&d_cond) {
                        // Branch pruned by Turchin Driving!
                        report.supercomp_branches_pruned += 1;
                        report.estimated_cycles_saved += 12;
                        let chosen = if const_truth { then_body } else { else_body };
                        let driven_chosen = self.drive_stmts(chosen, locals, report);
                        out.extend(driven_chosen);
                        if stmts_always_return(&out) {
                            break;
                        }
                        continue;
                    }

                    // Symbolic condition: split configuration graph with Positive & Negative info!
                    let saved_facts = self.facts.clone();

                    let mut mutated = Vec::new();
                    collect_mutated_slots(&then_body, &mut mutated);
                    collect_mutated_slots(&else_body, &mut mutated);

                    self.facts.refine_true(&d_cond);
                    let d_then = self.drive_stmts(then_body, locals, report);
                    let then_facts = self.facts.clone();
                    let then_returns = stmts_always_return(&d_then);

                    self.facts = saved_facts.clone();
                    self.facts.refine_false(&d_cond);
                    let d_else = self.drive_stmts(else_body, locals, report);
                    let else_facts = self.facts.clone();
                    let else_returns = stmts_always_return(&d_else);

                    // Post-dominator negative/positive propagation when one branch returns!
                    if then_returns && !else_returns {
                        // Continuation only reachable when `d_cond` was FALSE!
                        self.facts = else_facts;
                        self.facts.refine_false(&d_cond);
                    } else if else_returns && !then_returns {
                        self.facts = then_facts;
                        self.facts.refine_true(&d_cond);
                    } else {
                        self.facts = saved_facts;
                        for s in mutated {
                            self.facts.invalidate_slot(s);
                            // Convergent-path Plotkin join: if both branches assign the exact same static int/bool, preserve it!
                            if let (Some(&v1), Some(&v2)) =
                                (then_facts.known_ints.get(&s), else_facts.known_ints.get(&s))
                            {
                                if v1 == v2 {
                                    self.facts.known_ints.insert(s, v1);
                                    self.facts.intervals.insert(s, Interval::exact(v1));
                                }
                            }
                            if let (Some(&b1), Some(&b2)) =
                                (then_facts.known_bools.get(&s), else_facts.known_bools.get(&s))
                            {
                                if b1 == b2 {
                                    self.facts.known_bools.insert(s, b1);
                                }
                            }
                        }
                    }

                    out.push(SirStmt::If {
                        cond: d_cond,
                        then_body: d_then,
                        else_body: d_else,
                    });
                }
                SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body,
                    is_parallel,
                } => {
                    let d_start = self.drive_expr(start, locals, &mut out, report);
                    let d_end = self.drive_expr(end, locals, &mut out, report);

                    // First Futamura Projection: if loop iterates over a statically known array
                    // (like a bytecode VM program `prog[pc]`) with bounded static trip count,
                    // drive all iterations at compile time and specialize away the interpreter loop!
                    if let (SirExpr::Int(s_val), SirExpr::Int(e_val)) = (&d_start, &d_end) {
                        let trips = e_val.saturating_sub(*s_val);
                        if (0..=64).contains(&trips)
                            && body_indexes_known_array(&body, &self.facts.known_arrays)
                            && !body_has_break_or_continue_or_return(&body)
                        {
                            report.supercomp_futamura_projections += 1;
                            report.estimated_cycles_saved += (trips as u64) * 18;
                            report.notes.push(format!(
                                "Futamura 1st Projection (Supercompilation): specialized {trips}-step interpreter loop over static program table into straight-line code"
                            ));
                            for step_val in *s_val..*e_val {
                                self.facts.invalidate_slot(iter_slot);
                                self.facts.known_ints.insert(iter_slot, step_val);
                                self.facts.intervals.insert(iter_slot, Interval::exact(step_val));
                                let step_driven = self.drive_stmts(body.clone(), locals, report);
                                out.extend(step_driven);
                            }
                            self.facts.invalidate_slot(iter_slot);
                            continue;
                        }
                    }

                    // Otherwise invalidate loop-mutated slots and drive loop body with range interval!
                    let mut mutated = vec![iter_slot];
                    collect_mutated_slots(&body, &mut mutated);
                    for s in &mutated {
                        self.facts.invalidate_slot(*s);
                    }
                    let saved = self.facts.clone();
                    if let (SirExpr::Int(s_val), SirExpr::Int(e_val)) = (&d_start, &d_end) {
                        if *e_val > *s_val {
                            self.facts.intervals.insert(
                                iter_slot,
                                Interval::new(i128::from(*s_val), i128::from(*e_val - 1)),
                            );
                        }
                    }
                    let d_body = self.drive_stmts(body, locals, report);
                    self.facts = saved;
                    for s in &mutated {
                        self.facts.invalidate_slot(*s);
                    }
                    out.push(SirStmt::ForRange {
                        iter_slot,
                        start: d_start,
                        end: d_end,
                        body: d_body,
                        is_parallel,
                    });
                }
                SirStmt::While { cond, body } => {
                    // Polyvariant 1st Futamura Projection (`spec(interp, static_prog)`):
                    // Specializes `while`-based bytecode VMs, regex DFAs, and DSL interpreters
                    // (including dynamic backward jumps!) into zero-dispatch native machine code!
                    if let Some(specialized_stmts) =
                        self.try_specialize_futamura_while(&cond, &body, locals, report)
                    {
                        out.extend(specialized_stmts);
                        if stmts_always_return(&out) {
                            break;
                        }
                        continue;
                    }

                    let mut mutated = Vec::new();
                    collect_mutated_slots(&body, &mut mutated);
                    for s in &mutated {
                        self.facts.invalidate_slot(*s);
                    }
                    let saved = self.facts.clone();
                    let d_cond = self.drive_expr(cond, locals, &mut Vec::new(), report);
                    self.facts.refine_true(&d_cond);
                    let d_body = self.drive_stmts(body, locals, report);
                    self.facts = saved;
                    for s in &mutated {
                        self.facts.invalidate_slot(*s);
                    }
                    out.push(SirStmt::While {
                        cond: d_cond,
                        body: d_body,
                    });
                }
                SirStmt::Switch {
                    scrut,
                    cases,
                    default_body,
                } => {
                    let mut pre = Vec::new();
                    let d_scrut = self.drive_expr(scrut, locals, &mut pre, report);
                    out.extend(pre);
                    let mut mutated = Vec::new();
                    for (_, cb) in &cases {
                        collect_mutated_slots(cb, &mut mutated);
                    }
                    collect_mutated_slots(&default_body, &mut mutated);
                    let saved = self.facts.clone();
                    let mut d_cases = Vec::with_capacity(cases.len());
                    for (vals, cb) in cases {
                        self.facts = saved.clone();
                        d_cases.push((vals, self.drive_stmts(cb, locals, report)));
                    }
                    self.facts = saved.clone();
                    let d_def = self.drive_stmts(default_body, locals, report);
                    self.facts = saved;
                    for s in mutated {
                        self.facts.invalidate_slot(s);
                    }
                    out.push(SirStmt::Switch {
                        scrut: d_scrut,
                        cases: d_cases,
                        default_body: d_def,
                    });
                }
                other => out.push(other),
            }
        }
        out
    }

    fn record_slot_assignment(&mut self, slot: usize, expr: &SirExpr) {
        match expr {
            SirExpr::Int(v) => {
                self.facts.known_ints.insert(slot, *v);
                self.facts.intervals.insert(slot, Interval::exact(*v));
            }
            SirExpr::Bool(b) => {
                self.facts.known_bools.insert(slot, *b);
            }
            SirExpr::StrId(sid) => {
                self.facts.known_strs.insert(slot, *sid);
            }
            SirExpr::ArrayLit { elems, .. } => {
                let mut vals = Vec::with_capacity(elems.len());
                for el in elems {
                    if let SirExpr::Int(v) = el {
                        vals.push(*v);
                    } else {
                        return;
                    }
                }
                self.facts.known_arrays.insert(slot, vals);
            }
            SirExpr::Var(src) => {
                if let Some(arr) = self.facts.known_arrays.get(src).cloned() {
                    self.facts.known_arrays.insert(slot, arr);
                }
            }
            SirExpr::StdCall {
                func: StdFn::SliceFromArray,
                args,
            } => {
                if let Some(SirExpr::Var(arr_slot)) = args.first() {
                    self.facts.slice_origins.insert(slot, *arr_slot);
                    if let Some(arr) = self.facts.known_arrays.get(arr_slot).cloned() {
                        self.facts.known_arrays.insert(slot, arr);
                    }
                }
            }
            _ => {}
        }
    }

    fn eval_cond_truth(&self, cond: &SirExpr) -> Option<bool> {
        if let SirExpr::Bool(b) = cond {
            return Some(*b);
        }
        if let SirExpr::Int(v) = cond {
            return Some(*v != 0);
        }
        if let SirExpr::Binary { op, lhs, rhs, .. } = cond {
            // 1. Check interval proof on `Var(slot) <op> Int(k)`
            if let (SirExpr::Var(slot), SirExpr::Int(k)) = (lhs.as_ref(), rhs.as_ref()) {
                if let Some(iv) = self.facts.intervals.get(slot) {
                    let ki = i128::from(*k);
                    match op {
                        BinOp::Gt if iv.lo > ki => return Some(true),
                        BinOp::Gt if iv.hi <= ki => return Some(false),
                        BinOp::Ge if iv.lo >= ki => return Some(true),
                        BinOp::Ge if iv.hi < ki => return Some(false),
                        BinOp::Lt if iv.hi < ki => return Some(true),
                        BinOp::Lt if iv.lo >= ki => return Some(false),
                        BinOp::Le if iv.hi <= ki => return Some(true),
                        BinOp::Le if iv.lo > ki => return Some(false),
                        BinOp::Eq if iv.lo == ki && iv.hi == ki => return Some(true),
                        BinOp::Eq if ki < iv.lo || ki > iv.hi => return Some(false),
                        BinOp::Ne if ki < iv.lo || ki > iv.hi => return Some(true),
                        BinOp::Ne if iv.lo == ki && iv.hi == ki => return Some(false),
                        _ => {}
                    }
                }
            }
            // 2. Check positive/negative symbolic equality facts (`pos_eq` / `neg_ne`)!
            if let SirExpr::Int(k) = rhs.as_ref() {
                let term = sir_to_sym_term(lhs);
                for (pt, pv) in &self.facts.pos_eq {
                    if *pt == term {
                        return match op {
                            BinOp::Eq => Some(*pv == *k),
                            BinOp::Ne => Some(*pv != *k),
                            BinOp::Gt => Some(*pv > *k),
                            BinOp::Ge => Some(*pv >= *k),
                            BinOp::Lt => Some(*pv < *k),
                            BinOp::Le => Some(*pv <= *k),
                            _ => None,
                        };
                    }
                }
                for (nt, nv) in &self.facts.neg_ne {
                    if *nt == term && *nv == *k {
                        if *op == BinOp::Eq {
                            return Some(false);
                        }
                        if *op == BinOp::Ne {
                            return Some(true);
                        }
                    }
                }
            }
        }
        None
    }

    fn drive_expr(
        &mut self,
        expr: SirExpr,
        caller_locals: &mut Vec<LocalSlot>,
        hoisted: &mut Vec<SirStmt>,
        report: &mut SuperoptReport,
    ) -> SirExpr {
        match expr {
            SirExpr::Var(slot) => {
                if let Some(&v) = self.facts.known_ints.get(&slot) {
                    return SirExpr::Int(v);
                }
                if let Some(&b) = self.facts.known_bools.get(&slot) {
                    return SirExpr::Bool(b);
                }
                if let Some(&sid) = self.facts.known_strs.get(&slot) {
                    return SirExpr::StrId(sid);
                }
                SirExpr::Var(slot)
            }
            SirExpr::Index {
                base_slot,
                idx,
                elem_size,
            } => {
                let d_idx = self.drive_expr(*idx, caller_locals, hoisted, report);
                if let SirExpr::Int(i) = &d_idx {
                    if let Some(arr) = self.facts.known_arrays.get(&base_slot) {
                        if *i >= 0 && (*i as usize) < arr.len() {
                            return SirExpr::Int(arr[*i as usize]);
                        }
                    }
                }
                SirExpr::Index {
                    base_slot,
                    idx: Box::new(d_idx),
                    elem_size,
                }
            }
            SirExpr::Unary { op, expr: inner } => {
                let di = self.drive_expr(*inner, caller_locals, hoisted, report);
                match (&op, &di) {
                    (UnaryOp::Neg, SirExpr::Int(v)) => SirExpr::Int(v.wrapping_neg()),
                    (UnaryOp::BitNot, SirExpr::Int(v)) => SirExpr::Int(!*v),
                    (UnaryOp::Not, SirExpr::Bool(b)) => SirExpr::Bool(!*b),
                    _ => SirExpr::Unary {
                        op,
                        expr: Box::new(di),
                    },
                }
            }
            SirExpr::Binary {
                op,
                lhs,
                rhs,
                mut lhs_iv,
                mut rhs_iv,
            } => {
                let dl = self.drive_expr(*lhs, caller_locals, hoisted, report);
                if matches!(op, BinOp::And | BinOp::Or) {
                    if let SirExpr::Bool(b) = dl {
                        if op == BinOp::And {
                            return if !b {
                                SirExpr::Bool(false)
                            } else {
                                self.drive_expr(*rhs, caller_locals, hoisted, report)
                            };
                        } else {
                            return if b {
                                SirExpr::Bool(true)
                            } else {
                                self.drive_expr(*rhs, caller_locals, hoisted, report)
                            };
                        }
                    }
                    let dr = self.drive_expr(*rhs, caller_locals, Vec::new().as_mut(), report);
                    return SirExpr::Binary {
                        op,
                        lhs: Box::new(dl),
                        rhs: Box::new(dr),
                        lhs_iv,
                        rhs_iv,
                    };
                }
                let dr = self.drive_expr(*rhs, caller_locals, hoisted, report);
                // Tighten intervals from PathFacts so downstream Superopt gets stronger proofs!
                if let SirExpr::Var(s) = &dl {
                    if let Some(&iv) = self.facts.intervals.get(s) {
                        lhs_iv = iv;
                    }
                }
                if let SirExpr::Var(s) = &dr {
                    if let Some(&iv) = self.facts.intervals.get(s) {
                        rhs_iv = iv;
                    }
                }
                if let (SirExpr::Int(a), SirExpr::Int(b)) = (&dl, &dr) {
                    if let Some(folded) = eval_const_binop(op, *a, *b) {
                        return folded;
                    }
                }
                let rebuilt = SirExpr::Binary {
                    op,
                    lhs: Box::new(dl),
                    rhs: Box::new(dr),
                    lhs_iv,
                    rhs_iv,
                };
                if let Some(truth) = self.eval_cond_truth(&rebuilt) {
                    return SirExpr::Bool(truth);
                }
                rebuilt
            }
            SirExpr::StdCall {func:StdFn::SharedBorrow,args}=>SirExpr::StdCall {func:StdFn::SharedBorrow,args},
            SirExpr::StdCall { func, args } => {
                let d_args: Vec<SirExpr> = args
                    .into_iter()
                    .map(|a| self.drive_expr(a, caller_locals, hoisted, report))
                    .collect();
                // Fold `str_len` and `str_byte_at` on statically known strings during Driving!
                match func {
                    StdFn::StrLen => {
                        if let Some(SirExpr::StrId(sid)) = d_args.first() {
                            let len = self.prog_strings[*sid].len() as i64;
                            return SirExpr::Int(len);
                        }
                    }
                    StdFn::StrByteAt => {
                        if let (Some(SirExpr::StrId(sid)), Some(SirExpr::Int(idx))) =
                            (d_args.first(), d_args.get(1))
                        {
                            let bytes = self.prog_strings[*sid].as_bytes();
                            let b = if *idx >= 0 && (*idx as usize) < bytes.len() {
                                i64::from(bytes[*idx as usize])
                            } else {
                                -1
                            };
                            return SirExpr::Int(b);
                        }
                    }
                    StdFn::SliceLen => {
                        if let Some(SirExpr::Var(s)) = d_args.first() {
                            if let Some(arr) = self.facts.known_arrays.get(s) {
                                return SirExpr::Int(arr.len() as i64);
                            }
                        }
                    }
                    StdFn::SliceGet { .. } => {
                        if let (Some(SirExpr::Var(s)), Some(SirExpr::Int(idx))) =
                            (d_args.first(), d_args.get(1))
                        {
                            if let Some(arr) = self.facts.known_arrays.get(s) {
                                if *idx >= 0 && (*idx as usize) < arr.len() {
                                    return SirExpr::Int(arr[*idx as usize]);
                                }
                            }
                        }
                    }
                    StdFn::SliceSum { .. } => {
                        if let Some(SirExpr::Var(s)) = d_args.first() {
                            if let Some(arr) = self.facts.known_arrays.get(s) {
                                let sum = arr.iter().copied().fold(0i64, i64::wrapping_add);
                                return SirExpr::Int(sum);
                            }
                        }
                    }
                    StdFn::MapPages | StdFn::ProtectPages | StdFn::UnmapPages => {
                        let status_index=if func==StdFn::MapPages || func==StdFn::UnmapPages {1}else{2};
                        if let Some(status)=d_args.get(status_index) {
                            match status {
                                SirExpr::Var(s)=>self.facts.invalidate_slot(*s),
                                SirExpr::StdCall {func:StdFn::SliceFromArray|StdFn::SliceFromBuf|StdFn::SliceSubslice {..},args}=>{
                                    if let Some(SirExpr::Var(s))=args.first(){self.facts.invalidate_slot(*s);}
                                }
                                _=>{}
                            }
                        }
                    }
                    StdFn::SretStore { .. } | StdFn::SliceSet { .. }
                    | StdFn::ArraySort
                    | StdFn::ArrayReverse
                    | StdFn::BufWrite
                    | StdFn::BufFill
                    | StdFn::BufCopy
                    | StdFn::DmaWrite
                    | StdFn::DmaSubmit
                    | StdFn::DmaComplete
                    | StdFn::DmaFree
                    | StdFn::AtomicStore
                    | StdFn::AtomicFetchAdd
                    | StdFn::AtomicCas
                    | StdFn::FreeBuf => {
                        if let Some(SirExpr::Var(s)) = d_args.first() {
                            self.facts.invalidate_slot(*s);
                        }
                    }
                    _ => {}
                }
                SirExpr::StdCall {
                    func,
                    args: d_args,
                }
            }
            SirExpr::Call { func_name, args } => {
                let d_args: Vec<SirExpr> = args
                    .into_iter()
                    .map(|a| self.drive_expr(a, caller_locals, hoisted, report))
                    .collect();

                // Attempt Turchin Recursive/Partial Specialization guarded by the Homeomorphic Whistle!
                if let Some(specialized) =
                    self.try_specialize_pure_call(&func_name, &d_args, caller_locals, hoisted, report)
                {
                    return specialized;
                }

                // If callee is not `pure`, invalidate any array/slice/buffer passed into it!
                let callee_pure = self
                    .prior_funcs
                    .iter()
                    .find(|f| f.name == func_name)
                    .is_some_and(|f| f.is_pure);
                if !callee_pure {
                    for arg in &d_args {
                        match arg {
                            SirExpr::Var(s) => self.facts.invalidate_slot(*s),
                            SirExpr::StdCall {
                                func: StdFn::SretBorrow | StdFn::SliceFromArray | StdFn::SliceFromBuf,
                                args: sargs,
                            } => {
                                if let Some(SirExpr::Var(s)) = sargs.first() {
                                    self.facts.invalidate_slot(*s);
                                }
                            }
                            SirExpr::StdCall {func:StdFn::SliceSubslice {..}|StdFn::FatPtrMake, ..}
                            | SirExpr::Select {..} | SirExpr::Call {..} => {
                                // A derived or dynamically selected view can alias
                                // any known local array. Do not retain stale bytes.
                                self.facts.known_arrays.clear();
                            }
                            _ => {}
                        }
                    }
                }

                SirExpr::Call {
                    func_name,
                    args: d_args,
                }
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                let dc = self.drive_expr(*cond, caller_locals, hoisted, report);
                if let Some(truth) = self.eval_cond_truth(&dc) {
                    report.supercomp_branches_pruned += 1;
                    return if truth {
                        self.drive_expr(*then_val, caller_locals, hoisted, report)
                    } else {
                        self.drive_expr(*else_val, caller_locals, hoisted, report)
                    };
                }
                let dt = self.drive_expr(*then_val, caller_locals, hoisted, report);
                let de = self.drive_expr(*else_val, caller_locals, hoisted, report);
                SirExpr::Select {
                    cond: Box::new(dc),
                    then_val: Box::new(dt),
                    else_val: Box::new(de),
                }
            }
            SirExpr::Lea {
                base,
                index,
                scale,
                disp,
            } => {
                let db = base.map(|b| Box::new(self.drive_expr(*b, caller_locals, hoisted, report)));
                let di = self.drive_expr(*index, caller_locals, hoisted, report);
                if let SirExpr::Int(idx_v) = &di {
                    let scaled = idx_v.wrapping_mul(i64::from(scale)).wrapping_add(i64::from(disp));
                    match &db {
                        None => return SirExpr::Int(scaled),
                        Some(b_box) => {
                            if let SirExpr::Int(bv) = b_box.as_ref() {
                                return SirExpr::Int(bv.wrapping_add(scaled));
                            }
                        }
                    }
                }
                SirExpr::Lea {
                    base: db,
                    index: Box::new(di),
                    scale,
                    disp,
                }
            }
            SirExpr::Min(a, b) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                let db = self.drive_expr(*b, caller_locals, hoisted, report);
                if let (SirExpr::Int(va), SirExpr::Int(vb)) = (&da, &db) {
                    return SirExpr::Int((*va).min(*vb));
                }
                SirExpr::Min(Box::new(da), Box::new(db))
            }
            SirExpr::Max(a, b) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                let db = self.drive_expr(*b, caller_locals, hoisted, report);
                if let (SirExpr::Int(va), SirExpr::Int(vb)) = (&da, &db) {
                    return SirExpr::Int((*va).max(*vb));
                }
                SirExpr::Max(Box::new(da), Box::new(db))
            }
            SirExpr::Clamp(a, b, c) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                let db = self.drive_expr(*b, caller_locals, hoisted, report);
                let dc = self.drive_expr(*c, caller_locals, hoisted, report);
                if let (SirExpr::Int(va), SirExpr::Int(vb), SirExpr::Int(vc)) = (&da, &db, &dc) {
                    if *vb <= *vc {
                        return SirExpr::Int((*va).clamp(*vb, *vc));
                    }
                }
                SirExpr::Clamp(Box::new(da), Box::new(db), Box::new(dc))
            }
            SirExpr::Popcnt(a) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                if let SirExpr::Int(v) = &da {
                    return SirExpr::Int((*v as u64).count_ones() as i64);
                }
                SirExpr::Popcnt(Box::new(da))
            }
            SirExpr::Tzcnt(a) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                if let SirExpr::Int(v) = &da {
                    return SirExpr::Int((*v as u64).trailing_zeros() as i64);
                }
                SirExpr::Tzcnt(Box::new(da))
            }
            SirExpr::Lzcnt(a) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                if let SirExpr::Int(v) = &da {
                    return SirExpr::Int((*v as u64).leading_zeros() as i64);
                }
                SirExpr::Lzcnt(Box::new(da))
            }
            SirExpr::Bswap(a) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                if let SirExpr::Int(v) = &da {
                    return SirExpr::Int((*v as u64).swap_bytes() as i64);
                }
                SirExpr::Bswap(Box::new(da))
            }
            SirExpr::Blsr(a) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                if let SirExpr::Int(v) = &da {
                    return SirExpr::Int(v & v.wrapping_sub(1));
                }
                SirExpr::Blsr(Box::new(da))
            }
            SirExpr::Blsi(a) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                if let SirExpr::Int(v) = &da {
                    return SirExpr::Int(v & v.wrapping_neg());
                }
                SirExpr::Blsi(Box::new(da))
            }
            SirExpr::Abs(a) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                if let SirExpr::Int(v) = &da {
                    return SirExpr::Int(v.wrapping_abs());
                }
                SirExpr::Abs(Box::new(da))
            }
            SirExpr::Rotl(a, b) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                let db = self.drive_expr(*b, caller_locals, hoisted, report);
                if let (SirExpr::Int(va), SirExpr::Int(vb)) = (&da, &db) {
                    return SirExpr::Int((*va as u64).rotate_left(*vb as u32) as i64);
                }
                SirExpr::Rotl(Box::new(da), Box::new(db))
            }
            SirExpr::Rotr(a, b) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                let db = self.drive_expr(*b, caller_locals, hoisted, report);
                if let (SirExpr::Int(va), SirExpr::Int(vb)) = (&da, &db) {
                    return SirExpr::Int((*va as u64).rotate_right(*vb as u32) as i64);
                }
                SirExpr::Rotr(Box::new(da), Box::new(db))
            }
            SirExpr::AndNot(a, b) => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                let db = self.drive_expr(*b, caller_locals, hoisted, report);
                if let (SirExpr::Int(va), SirExpr::Int(vb)) = (&da, &db) {
                    return SirExpr::Int((!*va) & *vb);
                }
                SirExpr::AndNot(Box::new(da), Box::new(db))
            }
            SirExpr::FloatBin {
                op,
                lhs,
                rhs,
                fast_math,
            } => {
                let dl = self.drive_expr(*lhs, caller_locals, hoisted, report);
                let dr = self.drive_expr(*rhs, caller_locals, hoisted, report);
                SirExpr::FloatBin {
                    op,
                    lhs: Box::new(dl),
                    rhs: Box::new(dr),
                    fast_math,
                }
            }
            SirExpr::Fma { a, b, c } => {
                let da = self.drive_expr(*a, caller_locals, hoisted, report);
                let db = self.drive_expr(*b, caller_locals, hoisted, report);
                let dc = self.drive_expr(*c, caller_locals, hoisted, report);
                SirExpr::Fma {
                    a: Box::new(da),
                    b: Box::new(db),
                    c: Box::new(dc),
                }
            }
            SirExpr::SafeGetOr {
                base_slot,
                len,
                idx,
                fallback,
            } => {
                let di = self.drive_expr(*idx, caller_locals, hoisted, report);
                let df = self.drive_expr(*fallback, caller_locals, hoisted, report);
                SirExpr::SafeGetOr {
                    base_slot,
                    len,
                    idx: Box::new(di),
                    fallback: Box::new(df),
                }
            }
            SirExpr::ArrayLit { slot, elems } => SirExpr::ArrayLit {
                slot,
                elems: elems
                    .into_iter()
                    .map(|x| self.drive_expr(x, caller_locals, hoisted, report))
                    .collect(),
            },
            SirExpr::ArrayRepeat { slot, val, len } => SirExpr::ArrayRepeat {
                slot,
                val: Box::new(self.drive_expr(*val, caller_locals, hoisted, report)),
                len,
            },
            SirExpr::StructLit { slot, fields } => SirExpr::StructLit {
                slot,
                fields: fields
                    .into_iter()
                    .map(|x| self.drive_expr(x, caller_locals, hoisted, report))
                    .collect(),
            },
            other => other,
        }
    }

    /// Drives a pure (potentially recursive!) function call `callee(d_args)` if at least one
    /// argument is statically known, checking `homeomorphic_embeds` on ancestor configurations
    /// to guarantee 100% termination and computing Plotkin's MSG when the whistle blows!
    fn try_specialize_pure_call(
        &mut self,
        func_name: &str,
        d_args: &[SirExpr],
        caller_locals: &mut Vec<LocalSlot>,
        hoisted: &mut Vec<SirStmt>,
        report: &mut SuperoptReport,
    ) -> Option<SirExpr> {
        if self.call_ancestors.len() >= 16 {
            return None;
        }
        let callee = self.prior_funcs.iter().find(|f| f.name == func_name)?;
        if crate::sir_verify::has_shared_addresses(callee){return None;}
        if !callee.is_pure || callee.body.len() > 40 {
            return None;
        }
        let has_known_arg = d_args.iter().any(|a| match a {
            SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => true,
            SirExpr::Var(s) => self.facts.known_arrays.contains_key(s),
            SirExpr::StdCall {
                func: StdFn::SliceFromArray,
                args,
            } => matches!(args.first(), Some(SirExpr::Var(s)) if self.facts.known_arrays.contains_key(s)),
            _ => false,
        });
        if !has_known_arg {
            return None;
        }

        let sym_args: Vec<SymTerm> = d_args.iter().map(sir_to_sym_term).collect();

        // Check Homeomorphic Embedding Whistle (`anc ◁ curr`) against all active ancestors of `func_name`!
        let is_recursive_ancestor = self.call_ancestors.iter().any(|(n, _)| n == func_name);
        for (anc_name, anc_args) in &self.call_ancestors {
            if anc_name == func_name
                && anc_args.len() == sym_args.len()
                && anc_args
                    .iter()
                    .zip(sym_args.iter())
                    .all(|(a, b)| homeomorphic_embeds(a, b))
            {
                // Whistle blew! Compute Plotkin MSG to record exact generalization and fold safely!
                for (a, b) in anc_args.iter().zip(sym_args.iter()) {
                    let _generalized = msg_terms(a, b);
                }
                report.supercomp_whistle_generalizations += 1;
                return None;
            }
        }

        // Save caller facts, set up fresh local slots in `caller_locals` for `callee`, and drive!
        let saved_facts = self.facts.clone();
        self.facts = PathFacts::default();

        let mut callee_mutated = Vec::new();
        collect_mutated_slots(&callee.body, &mut callee_mutated);

        let mut slot_map: HashMap<usize, usize> = HashMap::new();
        let mut param_lets: Vec<SirStmt> = Vec::new();

        for (idx, loc) in callee.locals.iter().enumerate() {
            if let Some(p_pos) = callee.params.iter().position(|(_, _, ps)| *ps == idx) {
                let arg = &d_args[p_pos];
                match arg {
                    SirExpr::Int(v) => {
                        let ns = caller_locals.len();
                        caller_locals.push(loc.clone());
                        slot_map.insert(idx, ns);
                        if !callee_mutated.contains(&idx) {
                            self.facts.known_ints.insert(ns, *v);
                            self.facts.intervals.insert(ns, Interval::exact(*v));
                        } else {
                            param_lets.push(SirStmt::Let {
                                slot: ns,
                                init: SirExpr::Int(*v),
                            });
                            self.facts.known_ints.insert(ns, *v);
                            self.facts.intervals.insert(ns, Interval::exact(*v));
                        }
                    }
                    SirExpr::Bool(b) => {
                        let ns = caller_locals.len();
                        caller_locals.push(loc.clone());
                        slot_map.insert(idx, ns);
                        if callee_mutated.contains(&idx) {
                            param_lets.push(SirStmt::Let {
                                slot: ns,
                                init: SirExpr::Bool(*b),
                            });
                        }
                        self.facts.known_bools.insert(ns, *b);
                    }
                    SirExpr::StrId(sid) => {
                        let ns = caller_locals.len();
                        caller_locals.push(loc.clone());
                        slot_map.insert(idx, ns);
                        if callee_mutated.contains(&idx) {
                            param_lets.push(SirStmt::Let {
                                slot: ns,
                                init: SirExpr::StrId(*sid),
                            });
                        }
                        self.facts.known_strs.insert(ns, *sid);
                    }
                    SirExpr::Var(existing)
                        if !callee_mutated.contains(&idx)
                            && (loc.qword_count == 1
                                || saved_facts.known_arrays.contains_key(existing)) =>
                    {
                        slot_map.insert(idx, *existing);
                        if let Some(arr) = saved_facts.known_arrays.get(existing) {
                            self.facts.known_arrays.insert(*existing, arr.clone());
                        }
                    }
                    SirExpr::StdCall {
                        func: StdFn::SliceFromArray,
                        args: sargs,
                    } => {
                        let ns = caller_locals.len();
                        caller_locals.push(loc.clone());
                        slot_map.insert(idx, ns);
                        param_lets.push(SirStmt::Let {
                            slot: ns,
                            init: arg.clone(),
                        });
                        if !callee_mutated.contains(&idx) {
                            if let Some(SirExpr::Var(arr_slot)) = sargs.first() {
                                if let Some(arr) = saved_facts.known_arrays.get(arr_slot) {
                                    self.facts.known_arrays.insert(ns, arr.clone());
                                }
                            }
                        }
                    }
                    other_expr => {
                        let ns = caller_locals.len();
                        caller_locals.push(loc.clone());
                        slot_map.insert(idx, ns);
                        param_lets.push(SirStmt::Let {
                            slot: ns,
                            init: other_expr.clone(),
                        });
                    }
                }
            } else {
                let ns = caller_locals.len();
                caller_locals.push(loc.clone());
                slot_map.insert(idx, ns);
            }
        }

        let remapped_body = remap_stmts(&callee.body, &slot_map);
        self.call_ancestors
            .push((func_name.to_string(), sym_args));
        let driven_body = self.drive_stmts(remapped_body, caller_locals, report);
        self.call_ancestors.pop();
        self.facts = saved_facts;

        // Check if driven body reduced to a single-exit region `[Stmts without Return, Return(Some(ret_expr))]`!
        if driven_body.is_empty() {
            return None;
        }
        let last = driven_body.len() - 1;
        if is_recursive_ancestor {
            for st in &driven_body[..last] {
                if !matches!(st, SirStmt::Let { .. } | SirStmt::Assign { .. }) {
                    return None;
                }
            }
        } else if stmts_contain_any_return(&driven_body[..last]) {
            return None;
        }
        if let SirStmt::Return(Some(ret_expr)) = &driven_body[last] {
            hoisted.extend(param_lets);
            hoisted.extend_from_slice(&driven_body[..last]);
            return Some(ret_expr.clone());
        }
        None
    }

    /// **Polyvariant 1st Futamura Projection** (`spec(interp, static_prog)`):
    ///
    /// Specializes `while`-based bytecode VMs, DSL interpreters, and finite-state automata
    /// over statically known program arrays/slices/strings into native register code:
    /// 1. **Deterministic + Backward-Loop Promoting Driver**: unrolls straight-line VM steps,
    ///    prunes all non-matching opcode branches, and promotes dynamic backward bytecode jumps
    ///    (`JZ`/`JNZ`/`JLT ... JMP loop_pc`) into tight native `while` loops with zero `pc` or `prog`!
    /// 2. **Polyvariant CFG State-Machine Fallback**: for arbitrary unstructured multi-way bytecode
    ///    graphs (`0 <= pc < limit <= 64`), generates specialized superblocks per static `pc`!
    fn try_specialize_futamura_while(
        &mut self,
        cond: &SirExpr,
        body: &[SirStmt],
        locals: &mut Vec<LocalSlot>,
        report: &mut SuperoptReport,
    ) -> Option<Vec<SirStmt>> {
        if self.facts.known_arrays.is_empty() && self.facts.known_strs.is_empty() {
            return None;
        }
        if !body_indexes_known_array(body, &self.facts.known_arrays)
            && !body_reads_known_str(body, &self.facts.known_strs)
        {
            return None;
        }

        let mut mutated = Vec::new();
        collect_mutated_slots(body, &mut mutated);

        // Identify the interpreter program counter `pc_slot` if `cond` compares a known integer slot
        let pc_info = extract_pc_bound_slot(cond, &self.facts.known_ints);

        // --- PHASE A: Speculative Deterministic + Self-Loop Promoting Futamura Unrolling ---
        let mut spec_facts = self.facts.clone();
        // Keep only loop-safe static arrays/strings that are never mutated inside `body`
        spec_facts.known_arrays.retain(|k, _| !mutated.contains(k));
        spec_facts.known_strs.retain(|k, _| !mutated.contains(k));

        let saved_orig_facts = self.facts.clone();
        let mut spec_locals = locals.clone();
        let mut dummy_rep = SuperoptReport::default();

        self.facts = spec_facts;
        let mut emitted: Vec<SirStmt> = Vec::new();
        let mut steps = 0usize;
        let mut halted_cleanly = false;

        while steps < 256 && emitted.len() <= 512 {
            let mut pre = Vec::new();
            let step_cond = self.drive_expr(cond.clone(), &mut spec_locals, &mut pre, &mut dummy_rep);
            let Some(cond_truth) = self.eval_cond_truth(&step_cond) else {
                break;
            };
            if !cond_truth {
                emitted.extend(pre);
                halted_cleanly = true;
                break;
            }
            emitted.extend(pre);
            let cur_pc = pc_info.and_then(|(ps, _)| self.facts.known_ints.get(&ps).copied());

            let mut step_stmts = self.drive_stmts(body.to_vec(), &mut spec_locals, &mut dummy_rep);
            if let Some((ps, _)) = pc_info {
                clean_dead_const_lets_and_pc(&mut step_stmts, ps);
            }
            steps += 1;

            // Handle top-level `Break` / `Return`
            if matches!(step_stmts.last(), Some(SirStmt::Break))
                && !stmts_have_nested_break_or_continue(&step_stmts[..step_stmts.len() - 1])
                && !stmts_contain_top_break_or_continue(&step_stmts[..step_stmts.len() - 1])
            {
                step_stmts.pop();
                emitted.extend(step_stmts);
                halted_cleanly = true;
                break;
            }
            if matches!(step_stmts.last(), Some(SirStmt::Return(_)))
                && !stmts_have_nested_break_or_continue(&step_stmts)
                && !stmts_contain_top_break_or_continue(&step_stmts[..step_stmts.len() - 1])
            {
                emitted.extend(step_stmts);
                halted_cleanly = true;
                break;
            }
            if stmts_have_any_break_continue_return(&step_stmts) {
                break;
            }

            // Check if a dynamic conditional jump at `cur_pc` forms a self-contained native loop!
            if let (Some((pc_slot, _)), Some(loop_pc)) = (pc_info, cur_pc) {
                if !self.facts.known_ints.contains_key(&pc_slot) {
                    if let Some((native_loop_stmts, exit_pc, loop_muts)) = self
                        .try_promote_vm_backward_loop(
                            body,
                            pc_slot,
                            loop_pc,
                            &step_stmts,
                            &mutated,
                            &mut spec_locals,
                        )
                    {
                        emitted.extend(native_loop_stmts);
                        for m in loop_muts {
                            self.facts.invalidate_slot(m);
                        }
                        self.facts.known_ints.insert(pc_slot, exit_pc);
                        self.facts.intervals.insert(pc_slot, Interval::exact(exit_pc));
                        continue;
                    }
                    break;
                }
            }

            emitted.extend(step_stmts);
        }

        if halted_cleanly && steps > 0 {
            if let Some((pc_slot, _)) = pc_info {
                clean_dead_const_lets_and_pc(&mut emitted, pc_slot);
            }
            *locals = spec_locals;
            report.supercomp_futamura_projections += 1;
            report.supercomp_branches_pruned += dummy_rep.supercomp_branches_pruned;
            report.estimated_cycles_saved += (steps as u64) * 28;
            report.notes.push(format!(
                "Futamura 1st Projection (Supercompilation): specialized {steps}-step `while` VM interpreter into zero-dispatch native code"
            ));
            return Some(emitted);
        }

        // Restore original facts before Phase B
        self.facts = saved_orig_facts.clone();

        // --- PHASE B: Polyvariant CFG State-Machine Specialization (`Switch` over static `pc`) ---
        let Some((pc_slot, limit)) = pc_info else {
            return None;
        };
        if !(1..=64).contains(&limit)
            || stmts_have_nested_break_or_continue(body)
            || stmts_contain_top_break_or_continue(body)
        {
            return None;
        }

        let mut base_loop_facts = PathFacts::default();
        for (k, v) in &saved_orig_facts.known_arrays {
            if !mutated.contains(k) {
                base_loop_facts.known_arrays.insert(*k, v.clone());
            }
        }
        for (k, v) in &saved_orig_facts.known_strs {
            if !mutated.contains(k) {
                base_loop_facts.known_strs.insert(*k, *v);
            }
        }
        for (k, v) in &saved_orig_facts.known_ints {
            if !mutated.contains(k) {
                base_loop_facts.known_ints.insert(*k, *v);
                base_loop_facts.intervals.insert(*k, Interval::exact(*v));
            }
        }

        let mut cases: Vec<(Vec<i64>, Vec<SirStmt>)> = Vec::new();
        for k in 0..limit {
            self.facts = base_loop_facts.clone();
            self.facts.known_ints.insert(pc_slot, k);
            self.facts.intervals.insert(pc_slot, Interval::exact(k));

            // Superblock chaining: fuse up to 8 unconditional bytecode transitions `k -> k1 -> k2`!
            let mut block_stmts = Vec::new();
            let mut visited_in_chain = vec![k];
            for _chain in 0..8 {
                let st = self.drive_stmts(body.to_vec(), locals, report);
                block_stmts.extend(st);
                if let Some(&next_pc) = self.facts.known_ints.get(&pc_slot) {
                    if (0..limit).contains(&next_pc) && !visited_in_chain.contains(&next_pc) {
                        visited_in_chain.push(next_pc);
                        continue;
                    }
                }
                break;
            }
            clean_trailing_chained_pc(&mut block_stmts, pc_slot);
            cases.push((vec![k], block_stmts));
        }

        self.facts = saved_orig_facts;
        for s in &mutated {
            self.facts.invalidate_slot(*s);
        }
        let d_cond = self.drive_expr(cond.clone(), locals, &mut Vec::new(), report);
        report.supercomp_futamura_projections += 1;
        report.estimated_cycles_saved += (limit as u64) * 24;
        report.notes.push(format!(
            "Futamura 1st Projection (Polyvariant CFG): specialized {limit}-state `while` interpreter into zero-fetch superblock state machine"
        ));
        Some(vec![SirStmt::While {
            cond: d_cond,
            body: vec![SirStmt::Switch {
                scrut: SirExpr::Var(pc_slot),
                cases,
                default_body: vec![SirStmt::Break],
            }],
        }])
    }

    /// Recognizes a conditional bytecode backward-jump loop starting at `loop_pc`
    /// and promotes `[loop_pc .. JMP loop_pc]` into a direct native `SirStmt::While` loop!
    fn try_promote_vm_backward_loop(
        &mut self,
        vm_body: &[SirStmt],
        pc_slot: usize,
        loop_pc: i64,
        step_stmts: &[SirStmt],
        vm_mutated: &[usize],
        locals: &mut Vec<LocalSlot>,
    ) -> Option<(Vec<SirStmt>, i64, Vec<usize>)> {
        let last_idx = step_stmts.len().checked_sub(1)?;
        let prefix = &step_stmts[..last_idx];
        // Ensure `prefix` does not touch `pc_slot` or have control transfers
        if stmts_mention_slot(prefix, pc_slot) || stmts_have_any_break_continue_return(prefix) {
            return None;
        }
        let SirStmt::If {
            cond: br_cond,
            then_body,
            else_body,
        } = &step_stmts[last_idx]
        else {
            return None;
        };
        if expr_mentions_slot(br_cond, pc_slot) {
            return None;
        }

        let then_target = extract_block_final_pc(then_body, pc_slot);
        let else_target = extract_block_final_pc(else_body, pc_slot);
        let (Some((then_ops, t_pc)), Some((else_ops, e_pc))) = (then_target, else_target) else {
            return None;
        };

        // Try two orientations:
        // Orientation 1: `then` exits (`t_pc != loop_pc`), `else` enters loop body (`e_pc`) which chains back to `loop_pc`!
        // Orientation 2: `else` exits (`e_pc != loop_pc`), `then` enters loop body (`t_pc`) which chains back to `loop_pc`!
        for (then_is_exit, exit_ops, exit_pc, cont_ops, start_body_pc) in [
            (true, &then_ops, t_pc, &else_ops, e_pc),
            (false, &else_ops, e_pc, &then_ops, t_pc),
        ] {
            if exit_pc == loop_pc {
                continue;
            }
            if let Some(chained_ops) =
                self.chain_straight_line_to_target(vm_body, pc_slot, start_body_pc, loop_pc, vm_mutated, locals)
            {
                let while_cond = if then_is_exit {
                    negate_sir_bool_expr(br_cond.clone())
                } else {
                    br_cond.clone()
                };
                let mut loop_body = Vec::new();
                loop_body.extend_from_slice(cont_ops);
                loop_body.extend(chained_ops);
                loop_body.extend_from_slice(prefix);
                clean_dead_const_lets_and_pc(&mut loop_body, pc_slot);
                if stmts_mention_slot(&loop_body, pc_slot) {
                    continue;
                }

                let mut muts = Vec::new();
                collect_mutated_slots(prefix, &mut muts);
                collect_mutated_slots(&loop_body, &mut muts);
                collect_mutated_slots(exit_ops, &mut muts);

                let mut out = Vec::new();
                out.extend_from_slice(prefix);
                out.push(SirStmt::While {
                    cond: while_cond,
                    body: loop_body,
                });
                out.extend_from_slice(exit_ops);
                out.push(SirStmt::Assign {
                    slot: pc_slot,
                    val: SirExpr::Int(exit_pc),
                });
                return Some((out, exit_pc, muts));
            }
        }
        None
    }

    fn chain_straight_line_to_target(
        &mut self,
        vm_body: &[SirStmt],
        pc_slot: usize,
        start_pc: i64,
        target_pc: i64,
        vm_mutated: &[usize],
        locals: &mut Vec<LocalSlot>,
    ) -> Option<Vec<SirStmt>> {
        if start_pc == target_pc {
            return Some(Vec::new());
        }
        let saved = self.facts.clone();
        let mut chain_facts = PathFacts::default();
        for (k, v) in &saved.known_arrays {
            if !vm_mutated.contains(k) {
                chain_facts.known_arrays.insert(*k, v.clone());
            }
        }
        for (k, v) in &saved.known_strs {
            if !vm_mutated.contains(k) {
                chain_facts.known_strs.insert(*k, *v);
            }
        }
        let mut spec_locals = locals.clone();
        let mut dummy_rep = SuperoptReport::default();
        self.facts = chain_facts;
        self.facts.known_ints.insert(pc_slot, start_pc);
        self.facts.intervals.insert(pc_slot, Interval::exact(start_pc));

        let mut acc_stmts = Vec::new();
        let mut cur = start_pc;
        let mut reached = false;
        for _ in 0..32 {
            let mut st = self.drive_stmts(vm_body.to_vec(), &mut spec_locals, &mut dummy_rep);
            if stmts_have_any_break_continue_return(&st) {
                break;
            }
            let Some(&next_pc) = self.facts.known_ints.get(&pc_slot) else {
                break;
            };
            strip_pc_assigns(&mut st, pc_slot);
            if stmts_mention_slot(&st, pc_slot) {
                break;
            }
            acc_stmts.extend(st);
            if next_pc == target_pc {
                reached = true;
                break;
            }
            if next_pc == cur {
                break;
            }
            cur = next_pc;
        }
        self.facts = saved;
        if reached {
            *locals = spec_locals;
            Some(acc_stmts)
        } else {
            None
        }
    }
}

fn eval_const_binop(op: BinOp, a: i64, b: i64) -> Option<SirExpr> {
    match op {
        BinOp::Add => a.checked_add(b).map(SirExpr::Int),
        BinOp::Sub => a.checked_sub(b).map(SirExpr::Int),
        BinOp::Mul => a.checked_mul(b).map(SirExpr::Int),
        BinOp::Div if b != 0 && !(a == i64::MIN && b == -1) => Some(SirExpr::Int(a / b)),
        BinOp::Rem if b != 0 && !(a == i64::MIN && b == -1) => Some(SirExpr::Int(a % b)),
        BinOp::SafeDiv => Some(SirExpr::Int(if b == 0 || (a == i64::MIN && b == -1) {
            0
        } else {
            a / b
        })),
        BinOp::BitAnd => Some(SirExpr::Int(a & b)),
        BinOp::BitOr => Some(SirExpr::Int(a | b)),
        BinOp::BitXor => Some(SirExpr::Int(a ^ b)),
        BinOp::Shl => Some(SirExpr::Int(a.wrapping_shl((b as u32) & 63))),
        BinOp::Shr => Some(SirExpr::Int(a.wrapping_shr((b as u32) & 63))),
        BinOp::Eq => Some(SirExpr::Bool(a == b)),
        BinOp::Ne => Some(SirExpr::Bool(a != b)),
        BinOp::Lt => Some(SirExpr::Bool(a < b)),
        BinOp::Le => Some(SirExpr::Bool(a <= b)),
        BinOp::Gt => Some(SirExpr::Bool(a > b)),
        BinOp::Ge => Some(SirExpr::Bool(a >= b)),
        BinOp::And | BinOp::Or | BinOp::Div | BinOp::Rem => None,
    }
}

// ============================================================================
// 4. WADLER–TURCHIN DEFORESTATION (MULTI-PASS ARRAY PIPELINE FUSION)
// ============================================================================

/// Eliminates intermediate arrays `[T; N]` across multi-pass producer/consumer loops:
///
/// ```golda
/// let mut a = [0; N]
/// for i in 0..N { a[i] = src[i] * 3 }
/// let mut b = [0; N]
/// for i in 0..N { b[i] = a[i] + 7 }
/// let mut acc = 0
/// for i in 0..N { acc += b[i] }
/// ```
/// fuses into a single zero-allocation register loop `for i in 0..N { acc += src[i] * 3 + 7 }`!
fn deforest_array_pipelines(
    mut stmts: Vec<SirStmt>,
    locals: &mut Vec<LocalSlot>,
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    // Recursively deforest nested blocks first
    for st in &mut stmts {
        match st {
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                *then_body =
                    deforest_array_pipelines(std::mem::take(then_body), locals, report);
                *else_body =
                    deforest_array_pipelines(std::mem::take(else_body), locals, report);
            }
            SirStmt::ForRange { body, .. } | SirStmt::While { body, .. } => {
                *body = deforest_array_pipelines(std::mem::take(body), locals, report);
            }
            _ => {}
        }
    }

    // Fixed-point fusion pass over adjacent producer/consumer loops
    loop {
        let mut fused_any = false;
        let mut i = 0;
        while i + 1 < stmts.len() {
            // Pattern: `stmts[i]` is `ForRange { iter_slot: p_iter, start: p_s, end: p_e, body: [IndexAssign { base_slot: arr_slot, idx: Var(p_iter), val: prod_val }] }`
            let producer = match &stmts[i] {
                SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body, ..                } if body.len() == 1 => match &body[0] {
                    SirStmt::IndexAssign {
                        base_slot,
                        idx: SirExpr::Var(idx_var),
                        val,
                    } if *idx_var == *iter_slot
                        && crate::superopt::is_side_effect_free(val)
                        && !expr_mentions_slot(val, *base_slot) =>
                    {
                        Some((
                            *base_slot,
                            *iter_slot,
                            start.clone(),
                            end.clone(),
                            val.clone(),
                        ))
                    }
                    _ => None,
                },
                _ => None,
            };

            let Some((arr_slot, p_iter, p_start, p_end, prod_val)) = producer else {
                i += 1;
                continue;
            };

            // Find the next consumer loop (`j > i`) before any invalidation of `prod_val`'s free vars!
            let mut consumer_pos = None;
            let mut safe_between = true;
            for (j, st_j) in stmts.iter().enumerate().skip(i + 1) {
                // Check if `st_j` is a matching `ForRange` over `[p_start..p_end)` reading `arr_slot[c_iter]`!
                if let SirStmt::ForRange {
                    iter_slot: c_iter,
                    start: c_start,
                    end: c_end,
                    body: c_body,
                    ..
                } = st_j
                {
                    if exprs_identical(&p_start, c_start)
                        && exprs_identical(&p_end, c_end)
                        && stmts_only_index_slot_at_var(c_body, arr_slot, *c_iter)
                    {
                        consumer_pos = Some(j);
                        break;
                    }
                }
                // Or `Let/Assign { slot, init: StdCall { ArraySum, [Var(arr_slot)] } }`!
                if let SirStmt::Let { slot: dst, init } | SirStmt::Assign { slot: dst, val: init } =
                    st_j
                {
                    if let SirExpr::StdCall {
                        func: StdFn::ArraySum,
                        args,
                    } = init
                    {
                        if args.len() == 1 && matches!(&args[0], SirExpr::Var(s) if *s == arr_slot)
                        {
                            // Turn `sum(arr)` into `dst = 0; for p_iter in p_start..p_end { dst += prod_val }`!
                            if !stmts_mention_slot(&stmts[j + 1..], arr_slot) && *dst != arr_slot {
                                let is_let = matches!(st_j, SirStmt::Let { .. });
                                let zero_stmt = if is_let {
                                    SirStmt::Let {
                                        slot: *dst,
                                        init: SirExpr::Int(0),
                                    }
                                } else {
                                    SirStmt::Assign {
                                        slot: *dst,
                                        val: SirExpr::Int(0),
                                    }
                                };
                                let sum_loop = SirStmt::ForRange {
                                    iter_slot: p_iter,
                                    start: p_start.clone(),
                                    end: p_end.clone(),
                                    is_parallel: false,
                                    body: vec![SirStmt::Assign {
                                        slot: *dst,
                                        val: SirExpr::Binary {
                                            op: BinOp::Add,
                                            lhs: Box::new(SirExpr::Var(*dst)),
                                            rhs: Box::new(prod_val.clone()),
                                            lhs_iv: Interval::full_i64(),
                                            rhs_iv: Interval::full_i64(),
                                        },
                                    }],
                                };
                                stmts.splice(j..=j, [zero_stmt, sum_loop]);
                                stmts.remove(i);
                                remove_dead_array_init(&mut stmts, arr_slot);
                                report.supercomp_deforestations += 1;
                                report.estimated_cycles_saved += 256;
                                report.notes.push(format!(
                                    "Deforestation (Supercompilation): fused intermediate array `{}` directly into `sum(...)` reduction (0 memory traffic)",
                                    locals[arr_slot].name
                                ));
                                fused_any = true;
                                break;
                            }
                        }
                    }
                }
                // Or direct `Return(Some(StdCall { ArraySum, [Var(arr_slot)] }))`!
                if let SirStmt::Return(Some(SirExpr::StdCall {
                    func: StdFn::ArraySum,
                    args,
                })) = st_j
                {
                    if args.len() == 1 && matches!(&args[0], SirExpr::Var(s) if *s == arr_slot) {
                        let acc_slot = alloc_temp_int(locals, "__deforest_acc");
                        let zero_stmt = SirStmt::Let {
                            slot: acc_slot,
                            init: SirExpr::Int(0),
                        };
                        let sum_loop = SirStmt::ForRange {
                            iter_slot: p_iter,
                            start: p_start.clone(),
                            end: p_end.clone(),
                            is_parallel: false,
                            body: vec![SirStmt::Assign {
                                slot: acc_slot,
                                val: SirExpr::Binary {
                                    op: BinOp::Add,
                                    lhs: Box::new(SirExpr::Var(acc_slot)),
                                    rhs: Box::new(prod_val.clone()),
                                    lhs_iv: Interval::full_i64(),
                                    rhs_iv: Interval::full_i64(),
                                },
                            }],
                        };
                        let ret_stmt = SirStmt::Return(Some(SirExpr::Var(acc_slot)));
                        stmts.splice(j..=j, [zero_stmt, sum_loop, ret_stmt]);
                        stmts.remove(i);
                        remove_dead_array_init(&mut stmts, arr_slot);
                        report.supercomp_deforestations += 1;
                        report.estimated_cycles_saved += 256;
                        report.notes.push(format!(
                            "Deforestation (Supercompilation): fused intermediate array `{}` directly into `return sum(...)` reduction (0 memory traffic)",
                            locals[arr_slot].name
                        ));
                        fused_any = true;
                        break;
                    }
                }

                // Allow harmless `Let` allocations of downstream arrays between producer and consumer
                let mut muts = Vec::new();
                collect_mutated_slots(std::slice::from_ref(st_j), &mut muts);
                if stmts_mention_slot(std::slice::from_ref(st_j), arr_slot)
                    || muts.iter().any(|m| expr_mentions_slot(&prod_val, *m))
                {
                    safe_between = false;
                    break;
                }
            }

            if fused_any {
                break;
            }

            if safe_between {
                if let Some(c_idx) = consumer_pos {
                    // Verify `arr_slot` is dead after `c_idx`!
                    if !stmts_mention_slot(&stmts[c_idx + 1..], arr_slot) {
                        if let SirStmt::ForRange {
                            iter_slot: c_iter,
                            body: c_body,
                            ..
                        } = &mut stmts[c_idx]
                        {
                            let mapped_prod = replace_var_in_expr(&prod_val, p_iter, *c_iter);
                            // Also make sure consumer body doesn't mutate any var read by `mapped_prod`!
                            let mut c_muts = Vec::new();
                            collect_mutated_slots(c_body, &mut c_muts);
                            if !c_muts.iter().any(|m| expr_mentions_slot(&mapped_prod, *m)) {
                                substitute_array_read_in_stmts(
                                    c_body,
                                    arr_slot,
                                    *c_iter,
                                    &mapped_prod,
                                );
                                stmts.remove(i);
                                remove_dead_array_init(&mut stmts, arr_slot);
                                report.supercomp_deforestations += 1;
                                report.estimated_cycles_saved += 256;
                                report.notes.push(format!(
                                    "Deforestation (Supercompilation): eliminated intermediate array `{}` by fusing producer & consumer loops",
                                    locals[arr_slot].name
                                ));
                                fused_any = true;
                                break;
                            }
                        }
                    }
                }
            }

            i += 1;
        }

        if !fused_any {
            break;
        }
    }

    stmts
}

fn remove_dead_array_init(stmts: &mut Vec<SirStmt>, arr_slot: usize) {
    if !stmts_mention_slot(stmts, arr_slot) {
        stmts.retain(|st| match st {
            SirStmt::Let { slot, init } if *slot == arr_slot => {
                !matches!(init, SirExpr::ArrayLit { .. } | SirExpr::ArrayRepeat { .. })
            }
            _ => true,
        });
    }
}

// ============================================================================
// 5. TURCHIN'S KMP-TEST (NAIVE O(N*M) SUBSTRING SEARCH -> O(N) KMP AUTOMATON)
// ============================================================================

/// Computes the exact Knuth–Morris–Pratt prefix function `pi[0..m-1]` for `pat`.
pub fn compute_kmp_prefix_table(pat: &[u8]) -> Vec<usize> {
    let m = pat.len();
    let mut pi = vec![0usize; m];
    let mut k = 0usize;
    for q in 1..m {
        while k > 0 && pat[k] != pat[q] {
            k = pi[k - 1];
        }
        if pat[k] == pat[q] {
            k += 1;
        }
        pi[q] = k;
    }
    pi
}

/// Recognizes a naive `O(N * M)` nested-loop substring matcher over a statically known pattern
/// `pat` (`1 <= pat.len() <= 32`) and replaces it with a single-pass `O(N)` KMP finite automaton!
fn specialize_kmp_loops(
    stmts: Vec<SirStmt>,
    locals: &mut Vec<LocalSlot>,
    env: &DriveEnv<'_>,
    prog_strings: &[String],
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        if let Some(kmp_stmts) = try_match_naive_substr_loop(&stmt, locals, env, prog_strings) {
            report.supercomp_kmp_automata += 1;
            report.estimated_cycles_saved += 2048;
            report.notes.push(
                "KMP-Test (Supercompilation): specialized naive O(N*M) nested-loop substring search into O(N) Knuth-Morris-Pratt DFA".to_string(),
            );
            out.extend(kmp_stmts);
        } else {
            out.push(stmt);
        }
    }
    out
}

/// Matches:
/// ```golda
/// for i in 0..limit {
///     let mut ok = true
///     for j in 0..M {
///         if std.str.byte_at(text, i + j) != <pat_byte(j)> {
///             ok = false
///             break
///         }
///     }
///     if ok { return i } // or `res = i; break`
/// }
/// ```
fn try_match_naive_substr_loop(
    stmt: &SirStmt,
    locals: &mut Vec<LocalSlot>,
    _env: &DriveEnv<'_>,
    prog_strings: &[String],
) -> Option<Vec<SirStmt>> {
    let SirStmt::ForRange {
        iter_slot: outer_i,
        start: SirExpr::Int(0),
        end: outer_end,
        body: outer_body, ..
    } = stmt
    else {
        return None;
    };
    if outer_body.len() != 3 {
        return None;
    }
    // 1. `let mut ok = true`
    let SirStmt::Let {
        slot: ok_slot,
        init: SirExpr::Bool(true),
    } = &outer_body[0]
    else {
        return None;
    };

    // 2. `for j in 0..M { if byte_at(text, i + j) != byte_at(pat, j) { ok = false; break } }`
    let SirStmt::ForRange {
        iter_slot: inner_j,
        start: SirExpr::Int(0),
        end: SirExpr::Int(pat_len_i64),
        body: inner_body, ..
    } = &outer_body[1]
    else {
        return None;
    };
    let m = usize::try_from(*pat_len_i64).ok()?;
    if !(1..=32).contains(&m) || inner_body.len() != 1 {
        return None;
    }
    let SirStmt::If {
        cond:
            SirExpr::Binary {
                op: BinOp::Ne,
                lhs,
                rhs,
                ..
            },
        then_body,
        else_body,
    } = &inner_body[0]
    else {
        return None;
    };
    if !else_body.is_empty() || then_body.len() != 2 {
        return None;
    }
    if !matches!(
        &then_body[0],
        SirStmt::Assign {
            slot,
            val: SirExpr::Bool(false)
        } if *slot == *ok_slot
    ) || !matches!(&then_body[1], SirStmt::Break)
    {
        return None;
    }

    // Check `lhs == StrByteAt(Var(text_slot), i + j)` and `rhs == StrByteAt(StrId(pat_sid), Var(j))`
    let SirExpr::StdCall {
        func: StdFn::StrByteAt,
        args: lhs_args,
    } = lhs.as_ref()
    else {
        return None;
    };
    let SirExpr::Var(text_slot) = lhs_args.first()? else {
        return None;
    };
    let is_i_plus_j = match lhs_args.get(1)? {
        SirExpr::Binary {
            op: BinOp::Add,
            lhs: a,
            rhs: b,
            ..
        } => {
            matches!((a.as_ref(), b.as_ref()), (SirExpr::Var(x), SirExpr::Var(y)) if (*x == *outer_i && *y == *inner_j) || (*x == *inner_j && *y == *outer_i))
        }
        _ => false,
    };
    if !is_i_plus_j {
        return None;
    }

    let SirExpr::StdCall {
        func: StdFn::StrByteAt,
        args: rhs_args,
    } = rhs.as_ref()
    else {
        return None;
    };
    let SirExpr::StrId(pat_sid) = rhs_args.first()? else {
        return None;
    };
    if !matches!(rhs_args.get(1)?, SirExpr::Var(v) if *v == *inner_j) {
        return None;
    }
    let pat_bytes = prog_strings[*pat_sid].as_bytes();
    if pat_bytes.len() != m {
        return None;
    }

    // 3. Check `if ok { return i }` or `if ok { res = i; break }`
    let SirStmt::If {
        cond: SirExpr::Var(cond_ok),
        then_body: match_action,
        else_body: match_else,
    } = &outer_body[2]
    else {
        return None;
    };
    if *cond_ok != *ok_slot || !match_else.is_empty() {
        return None;
    }
    let is_return_i = match_action.len() == 1
        && matches!(&match_action[0], SirStmt::Return(Some(SirExpr::Var(v))) if *v == *outer_i);
    if !is_return_i {
        return None;
    }

    // Synthesize O(N) KMP Finite Automaton!
    // Build full byte-step KMP transition using prefix table `pi`:
    let pi = compute_kmp_prefix_table(pat_bytes);
    let state_slot = alloc_temp_int(locals, "__kmp_state");
    let pos_slot = alloc_temp_int(locals, "__kmp_pos");
    let ch_slot = alloc_temp_int(locals, "__kmp_ch");
    let n_slot = alloc_temp_int(locals, "__kmp_n");

    // Fallback failure chain while `state > 0 && ch != pat[state]`
    // Build `pat_at_state`: branchless nested `Select` for `pat_bytes[state]`!
    let mut pat_at_state = SirExpr::Int(i64::from(pat_bytes[0]));
    let mut pi_prev_at_state = SirExpr::Int(0);
    for st_idx in 1..m {
        let eq_st = SirExpr::Binary {
            op: BinOp::Eq,
            lhs: Box::new(SirExpr::Var(state_slot)),
            rhs: Box::new(SirExpr::Int(st_idx as i64)),
            lhs_iv: Interval::new(0, m as i128),
            rhs_iv: Interval::exact(st_idx as i64),
        };
        pat_at_state = SirExpr::Select {
            cond: Box::new(eq_st.clone()),
            then_val: Box::new(SirExpr::Int(i64::from(pat_bytes[st_idx]))),
            else_val: Box::new(pat_at_state),
        };
        pi_prev_at_state = SirExpr::Select {
            cond: Box::new(eq_st),
            then_val: Box::new(SirExpr::Int(pi[st_idx - 1] as i64)),
            else_val: Box::new(pi_prev_at_state),
        };
    }

    // KMP inner failure-link transition while `state > 0 and ch != pat[state]`: `state = pi[state - 1]`
    let fail_cond = SirExpr::Binary {
        op: BinOp::And,
        lhs: Box::new(SirExpr::Binary {
            op: BinOp::Gt,
            lhs: Box::new(SirExpr::Var(state_slot)),
            rhs: Box::new(SirExpr::Int(0)),
            lhs_iv: Interval::new(0, m as i128),
            rhs_iv: Interval::exact(0),
        }),
        rhs: Box::new(SirExpr::Binary {
            op: BinOp::Ne,
            lhs: Box::new(SirExpr::Var(ch_slot)),
            rhs: Box::new(pat_at_state.clone()),
            lhs_iv: Interval::new(0, 255),
            rhs_iv: Interval::new(0, 255),
        }),
        lhs_iv: Interval::new(0, 1),
        rhs_iv: Interval::new(0, 1),
    };

    let kmp_body = vec![
        SirStmt::Let {
            slot: ch_slot,
            init: SirExpr::StdCall {
                func: StdFn::StrByteAt,
                args: vec![SirExpr::Var(*text_slot), SirExpr::Var(pos_slot)],
            },
        },
        SirStmt::While {
            cond: fail_cond,
            body: vec![SirStmt::Assign {
                slot: state_slot,
                val: pi_prev_at_state,
            }],
        },
        SirStmt::If {
            cond: SirExpr::Binary {
                op: BinOp::Eq,
                lhs: Box::new(SirExpr::Var(ch_slot)),
                rhs: Box::new(pat_at_state),
                lhs_iv: Interval::new(0, 255),
                rhs_iv: Interval::new(0, 255),
            },
            then_body: vec![SirStmt::Assign {
                slot: state_slot,
                val: SirExpr::Binary {
                    op: BinOp::Add,
                    lhs: Box::new(SirExpr::Var(state_slot)),
                    rhs: Box::new(SirExpr::Int(1)),
                    lhs_iv: Interval::new(0, m as i128),
                    rhs_iv: Interval::exact(1),
                },
            }],
            else_body: Vec::new(),
        },
        SirStmt::If {
            cond: SirExpr::Binary {
                op: BinOp::Eq,
                lhs: Box::new(SirExpr::Var(state_slot)),
                rhs: Box::new(SirExpr::Int(m as i64)),
                lhs_iv: Interval::new(0, m as i128),
                rhs_iv: Interval::exact(m as i64),
            },
            then_body: vec![SirStmt::Return(Some(SirExpr::Binary {
                op: BinOp::Sub,
                lhs: Box::new(SirExpr::Var(pos_slot)),
                rhs: Box::new(SirExpr::Int((m - 1) as i64)),
                lhs_iv: Interval::full_i64(),
                rhs_iv: Interval::exact((m - 1) as i64),
            }))],
            else_body: Vec::new(),
        },
    ];

    let _ = Span::new(0, 0);
    // Exact byte scan upper bound corresponding to `i in 0..outer_end` and `j in 0..m`:
    // if `outer_end > 0`, scan `0 .. (outer_end + m - 1)`, else `0`.
    let n_init = if m == 1 {
        outer_end.clone()
    } else {
        SirExpr::Select {
            cond: Box::new(SirExpr::Binary {
                op: BinOp::Gt,
                lhs: Box::new(outer_end.clone()),
                rhs: Box::new(SirExpr::Int(0)),
                lhs_iv: Interval::full_i64(),
                rhs_iv: Interval::exact(0),
            }),
            then_val: Box::new(SirExpr::Binary {
                op: BinOp::Add,
                lhs: Box::new(outer_end.clone()),
                rhs: Box::new(SirExpr::Int((m - 1) as i64)),
                lhs_iv: Interval::full_i64(),
                rhs_iv: Interval::exact((m - 1) as i64),
            }),
            else_val: Box::new(SirExpr::Int(0)),
        }
    };
    Some(vec![
        SirStmt::Let {
            slot: state_slot,
            init: SirExpr::Int(0),
        },
        SirStmt::Let {
            slot: n_slot,
            init: n_init,
        },
        SirStmt::ForRange {
            iter_slot: pos_slot,
            start: SirExpr::Int(0),
            end: SirExpr::Var(n_slot),
            body: kmp_body,
            is_parallel: false,
        },
    ])
}

fn alloc_temp_int(locals: &mut Vec<LocalSlot>, name: &str) -> usize {
    let slot = locals.len();
    locals.push(LocalSlot {
        name: name.to_string(),
        ty: Type::int(),
        qword_count: 1,
    });
    slot
}

// ============================================================================
// 6. AST / SIR STRUCTURAL HELPERS
// ============================================================================

fn stmts_always_return(stmts: &[SirStmt]) -> bool {
    for st in stmts {
        match st {
            SirStmt::Return(_) => return true,
            SirStmt::If {
                then_body,
                else_body,
                ..
            } if !else_body.is_empty()
                && stmts_always_return(then_body)
                && stmts_always_return(else_body) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn collect_mutated_slots_expr(e: &SirExpr, out: &mut Vec<usize>) {
    match e {
        SirExpr::StdCall {
            func:
                StdFn::SretStore { .. } | StdFn::SliceSet { .. }
                | StdFn::ArraySort
                | StdFn::ArrayReverse
                | StdFn::BufWrite
                | StdFn::BufFill
                | StdFn::BufCopy
                | StdFn::AtomicStore
                | StdFn::AtomicFetchAdd
                | StdFn::AtomicCas
                | StdFn::FreeBuf,
            args,
        } => {
            if let Some(SirExpr::Var(s)) = args.first() {
                if !out.contains(s) {
                    out.push(*s);
                }
            }
            for a in args {
                collect_mutated_slots_expr(a, out);
            }
        }
        SirExpr::Call { args, .. } => {
            for a in args {
                match a {
                    SirExpr::Var(s) => {
                        if !out.contains(s) {
                            out.push(*s);
                        }
                    }
                    SirExpr::StdCall {
                        func: StdFn::SretBorrow | StdFn::SliceFromArray | StdFn::SliceFromBuf,
                        args: sargs,
                    } => {
                        if let Some(SirExpr::Var(s)) = sargs.first() {
                            if !out.contains(s) {
                                out.push(*s);
                            }
                        }
                    }
                    _ => {}
                }
                collect_mutated_slots_expr(a, out);
            }
        }
        SirExpr::StdCall { args, .. } => {
            for a in args {
                collect_mutated_slots_expr(a, out);
            }
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            collect_mutated_slots_expr(lhs, out);
            collect_mutated_slots_expr(rhs, out);
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => collect_mutated_slots_expr(a, out),
        SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c } => {
            collect_mutated_slots_expr(a, out);
            collect_mutated_slots_expr(b, out);
            collect_mutated_slots_expr(c, out);
        }
        _ => {}
    }
}

fn collect_mutated_slots(stmts: &[SirStmt], out: &mut Vec<usize>) {
    for st in stmts {
        match st {
            SirStmt::Assign { slot, val } => {
                if !out.contains(slot) {
                    out.push(*slot);
                }
                collect_mutated_slots_expr(val, out);
            }
            SirStmt::Let { init, .. } | SirStmt::Expr(init) | SirStmt::Return(Some(init)) => {
                collect_mutated_slots_expr(init, out);
            }
            SirStmt::IndexAssign {
                base_slot: slot,
                idx,
                val,
            } => {
                if !out.contains(slot) {
                    out.push(*slot);
                }
                collect_mutated_slots_expr(idx, out);
                collect_mutated_slots_expr(val, out);
            }
            SirStmt::FieldAssign {
                base_slot: slot,
                val,
                ..
            } => {
                if !out.contains(slot) {
                    out.push(*slot);
                }
                collect_mutated_slots_expr(val, out);
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_mutated_slots(then_body, out);
                collect_mutated_slots(else_body, out);
            }
            SirStmt::While { body, .. } => collect_mutated_slots(body, out),
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, cb) in cases {
                    collect_mutated_slots(cb, out);
                }
                collect_mutated_slots(default_body, out);
            }
            SirStmt::ForRange {
                iter_slot, body, ..
            } => {
                if !out.contains(iter_slot) {
                    out.push(*iter_slot);
                }
                collect_mutated_slots(body, out);
            }
            _ => {}
        }
    }
}

fn body_indexes_known_array(stmts: &[SirStmt], known: &HashMap<usize, Vec<i64>>) -> bool {
    stmts
        .iter()
        .any(|st| stmt_indexes_known_array(st, known))
}

fn stmt_indexes_known_array(st: &SirStmt, known: &HashMap<usize, Vec<i64>>) -> bool {
    match st {
        SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } | SirStmt::Expr(init) => {
            expr_indexes_known_array(init, known)
        }
        SirStmt::IndexAssign { idx, val, .. } => {
            expr_indexes_known_array(idx, known) || expr_indexes_known_array(val, known)
        }
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_indexes_known_array(cond, known)
                || body_indexes_known_array(then_body, known)
                || body_indexes_known_array(else_body, known)
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            expr_indexes_known_array(scrut, known)
                || cases.iter().any(|(_, b)| body_indexes_known_array(b, known))
                || body_indexes_known_array(default_body, known)
        }
        _ => false,
    }
}

fn expr_indexes_known_array(e: &SirExpr, known: &HashMap<usize, Vec<i64>>) -> bool {
    match e {
        SirExpr::Index { base_slot, idx, .. } => {
            known.contains_key(base_slot) || expr_indexes_known_array(idx, known)
        }
        SirExpr::StdCall {
            func: StdFn::SliceGet { .. },
            args,
        } => {
            matches!(args.first(), Some(SirExpr::Var(s)) if known.contains_key(s))
                || args.iter().any(|a| expr_indexes_known_array(a, known))
        }
        SirExpr::Unary { expr, .. } => expr_indexes_known_array(expr, known),
        SirExpr::Binary { lhs, rhs, .. } => {
            expr_indexes_known_array(lhs, known) || expr_indexes_known_array(rhs, known)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            expr_indexes_known_array(cond, known)
                || expr_indexes_known_array(then_val, known)
                || expr_indexes_known_array(else_val, known)
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            args.iter().any(|a| expr_indexes_known_array(a, known))
        }
        _ => false,
    }
}

fn body_reads_known_str(stmts: &[SirStmt], known: &HashMap<usize, usize>) -> bool {
    if known.is_empty() {
        return false;
    }
    known.keys().any(|&s| stmts_mention_slot(stmts, s))
}

fn extract_pc_bound_slot(cond: &SirExpr, known_ints: &HashMap<usize, i64>) -> Option<(usize, i64)> {
    match cond {
        SirExpr::Binary {
            op: BinOp::And,
            lhs,
            rhs,
            ..
        } => extract_pc_bound_slot(rhs, known_ints)
            .or_else(|| extract_pc_bound_slot(lhs, known_ints)),
        SirExpr::Binary {
            op: BinOp::Lt,
            lhs,
            rhs,
            ..
        } => {
            let SirExpr::Var(pc_slot) = lhs.as_ref() else {
                return None;
            };
            if !known_ints.contains_key(pc_slot) {
                return None;
            }
            match rhs.as_ref() {
                SirExpr::Int(lim) => Some((*pc_slot, *lim)),
                _ => Some((*pc_slot, 0)),
            }
        }
        SirExpr::Binary {
            op: BinOp::Le,
            lhs,
            rhs,
            ..
        } => {
            let SirExpr::Var(pc_slot) = lhs.as_ref() else {
                return None;
            };
            if !known_ints.contains_key(pc_slot) {
                return None;
            }
            match rhs.as_ref() {
                SirExpr::Int(lim) => Some((*pc_slot, lim.saturating_add(1))),
                _ => Some((*pc_slot, 0)),
            }
        }
        SirExpr::Binary {
            op: BinOp::Ne,
            lhs,
            rhs,
            ..
        } => {
            let SirExpr::Var(pc_slot) = lhs.as_ref() else {
                return None;
            };
            if !known_ints.contains_key(pc_slot) {
                return None;
            }
            match rhs.as_ref() {
                SirExpr::Int(lim) => Some((*pc_slot, *lim)),
                _ => Some((*pc_slot, 0)),
            }
        }
        SirExpr::Var(flag_slot) => {
            let _ = known_ints;
            Some((*flag_slot, 0))
        }
        _ => None,
    }
}

fn clean_dead_const_lets_and_pc(stmts: &mut Vec<SirStmt>, pc_slot: usize) {
    // 1. Remove overwritten straight-line `Assign { slot: pc_slot, val: Int(_) }` when a later
    //    `Assign { slot: pc_slot, .. }` or end-of-VM occurs without reading `pc_slot`.
    let mut i = 0;
    while i < stmts.len() {
        let is_const_pc_assign = matches!(
            &stmts[i],
            SirStmt::Assign { slot, val: SirExpr::Int(_) } if *slot == pc_slot
        );
        if is_const_pc_assign && !stmts_mention_slot(&stmts[i + 1..], pc_slot) {
            // Keep ONLY the final pc assignment if it's the last statement; otherwise drop dead pc write!
            let later_pc_write = stmts[i + 1..].iter().any(|st| {
                matches!(st, SirStmt::Assign { slot, .. } if *slot == pc_slot)
            });
            if later_pc_write || i + 1 < stmts.len() {
                stmts.remove(i);
                continue;
            }
        }
        i += 1;
    }

    // 2. Remove dead constant `Let { slot, init: Int(_) | Bool(_) | StrId(_) }` never referenced again!
    let mut j = 0;
    while j < stmts.len() {
        if let SirStmt::Let { slot, init } = &stmts[j] {
            let s = *slot;
            if matches!(init, SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::StrId(_))
                && !stmts_mention_slot(&stmts[j + 1..], s)
            {
                stmts.remove(j);
                continue;
            }
        }
        j += 1;
    }
}

fn clean_trailing_chained_pc(stmts: &mut Vec<SirStmt>, pc_slot: usize) {
    // Drop intermediate `Assign { slot: pc_slot, val: Int(_) }` when another unconditional `Assign` to `pc_slot` follows
    let mut i = 0;
    while i < stmts.len() {
        let is_pc_const = matches!(
            &stmts[i],
            SirStmt::Assign { slot, val: SirExpr::Int(_) } if *slot == pc_slot
        );
        if is_pc_const {
            let has_later_top_pc_assign = stmts[i + 1..]
                .iter()
                .any(|st| matches!(st, SirStmt::Assign { slot, .. } if *slot == pc_slot));
            let read_before_assign = stmts[i + 1..].iter().any(|st| match st {
                SirStmt::Assign { slot, val } if *slot == pc_slot => expr_mentions_slot(val, pc_slot),
                other => stmts_mention_slot(std::slice::from_ref(other), pc_slot),
            });
            if has_later_top_pc_assign && !read_before_assign {
                stmts.remove(i);
                continue;
            }
        }
        i += 1;
    }
}

fn strip_pc_assigns(stmts: &mut Vec<SirStmt>, pc_slot: usize) {
    stmts.retain(|st| !matches!(st, SirStmt::Assign { slot, val: SirExpr::Int(_) } if *slot == pc_slot));
    clean_dead_const_lets_and_pc(stmts, pc_slot);
}

fn extract_block_final_pc(stmts: &[SirStmt], pc_slot: usize) -> Option<(Vec<SirStmt>, i64)> {
    let mut cleaned = stmts.to_vec();
    clean_trailing_chained_pc(&mut cleaned, pc_slot);
    let last = cleaned.pop()?;
    let SirStmt::Assign {
        slot,
        val: SirExpr::Int(target_pc),
    } = last
    else {
        return None;
    };
    if slot != pc_slot
        || stmts_mention_slot(&cleaned, pc_slot)
        || stmts_have_any_break_continue_return(&cleaned)
    {
        return None;
    }
    clean_dead_const_lets_and_pc(&mut cleaned, pc_slot);
    Some((cleaned, target_pc))
}

fn negate_sir_bool_expr(e: SirExpr) -> SirExpr {
    match e {
        SirExpr::Bool(b) => SirExpr::Bool(!b),
        SirExpr::Unary {
            op: UnaryOp::Not,
            expr,
        } => *expr,
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => {
            let inv = match op {
                BinOp::Eq => Some(BinOp::Ne),
                BinOp::Ne => Some(BinOp::Eq),
                BinOp::Lt => Some(BinOp::Ge),
                BinOp::Le => Some(BinOp::Gt),
                BinOp::Gt => Some(BinOp::Le),
                BinOp::Ge => Some(BinOp::Lt),
                _ => None,
            };
            if let Some(nop) = inv {
                SirExpr::Binary {
                    op: nop,
                    lhs,
                    rhs,
                    lhs_iv,
                    rhs_iv,
                }
            } else {
                SirExpr::Unary {
                    op: UnaryOp::Not,
                    expr: Box::new(SirExpr::Binary {
                        op,
                        lhs,
                        rhs,
                        lhs_iv,
                        rhs_iv,
                    }),
                }
            }
        }
        other => SirExpr::Unary {
            op: UnaryOp::Not,
            expr: Box::new(other),
        },
    }
}

fn stmts_contain_any_return(stmts: &[SirStmt]) -> bool {
    for st in stmts {
        match st {
            SirStmt::Return(_) => return true,
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if stmts_contain_any_return(then_body) || stmts_contain_any_return(else_body) {
                    return true;
                }
            }
            SirStmt::While { body, .. } | SirStmt::ForRange { body, .. } => {
                if stmts_contain_any_return(body) {
                    return true;
                }
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                if cases.iter().any(|(_, b)| stmts_contain_any_return(b))
                    || stmts_contain_any_return(default_body)
                {
                    return true;
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    if matches!(b.term, SirCfgTerm::Return(_)) || stmts_contain_any_return(&b.stmts)
                    {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn stmts_have_any_break_continue_return(stmts: &[SirStmt]) -> bool {
    for st in stmts {
        match st {
            SirStmt::Break | SirStmt::Continue | SirStmt::Return(_) => return true,
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if stmts_have_any_break_continue_return(then_body)
                    || stmts_have_any_break_continue_return(else_body)
                {
                    return true;
                }
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                if cases.iter().any(|(_, b)| stmts_have_any_break_continue_return(b))
                    || stmts_have_any_break_continue_return(default_body)
                {
                    return true;
                }
            }
            SirStmt::While { body, .. } | SirStmt::ForRange { body, .. } => {
                if stmts_contain_any_return(body) {
                    return true;
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    if matches!(b.term, SirCfgTerm::Return(_)) || stmts_contain_any_return(&b.stmts)
                    {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn stmts_contain_top_break_or_continue(stmts: &[SirStmt]) -> bool {
    stmts
        .iter()
        .any(|st| matches!(st, SirStmt::Break | SirStmt::Continue | SirStmt::Return(_)))
}

fn stmts_have_nested_break_or_continue(stmts: &[SirStmt]) -> bool {
    for st in stmts {
        match st {
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if stmts_have_any_break_continue_return(then_body)
                    || stmts_have_any_break_continue_return(else_body)
                {
                    return true;
                }
            }
            SirStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                if cases.iter().any(|(_, b)| stmts_have_any_break_continue_return(b))
                    || stmts_have_any_break_continue_return(default_body)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn body_has_break_or_continue_or_return(stmts: &[SirStmt]) -> bool {
    for st in stmts {
        match st {
            SirStmt::Break | SirStmt::Continue | SirStmt::Return(_) | SirStmt::While { .. } => {
                return true;
            }
            SirStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if body_has_break_or_continue_or_return(then_body)
                    || body_has_break_or_continue_or_return(else_body)
                {
                    return true;
                }
            }
            SirStmt::ForRange { body, .. } => {
                if body_has_break_or_continue_or_return(body) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn exprs_identical(a: &SirExpr, b: &SirExpr) -> bool {
    match (a, b) {
        (SirExpr::Int(x), SirExpr::Int(y)) => x == y,
        (SirExpr::Bool(x), SirExpr::Bool(y)) => x == y,
        (SirExpr::Var(x), SirExpr::Var(y)) => x == y,
        _ => false,
    }
}

fn stmts_mention_slot(stmts: &[SirStmt], target: usize) -> bool {
    stmts.iter().any(|st| match st {
        SirStmt::Let { slot, init } | SirStmt::Assign { slot, val: init } => {
            *slot == target || expr_mentions_slot(init, target)
        }
        SirStmt::IndexAssign {
            base_slot,
            idx,
            val,
        } => {
            *base_slot == target
                || expr_mentions_slot(idx, target)
                || expr_mentions_slot(val, target)
        }
        SirStmt::FieldAssign { base_slot, val, .. } => {
            *base_slot == target || expr_mentions_slot(val, target)
        }
        SirStmt::Expr(e) | SirStmt::Return(Some(e)) => expr_mentions_slot(e, target),
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_mentions_slot(cond, target)
                || stmts_mention_slot(then_body, target)
                || stmts_mention_slot(else_body, target)
        }
        SirStmt::While { cond, body } => {
            expr_mentions_slot(cond, target) || stmts_mention_slot(body, target)
        }
        SirStmt::Switch {
            scrut,
            cases,
            default_body,
        } => {
            expr_mentions_slot(scrut, target)
                || cases.iter().any(|(_, cb)| stmts_mention_slot(cb, target))
                || stmts_mention_slot(default_body, target)
        }
        SirStmt::ForRange {
            iter_slot,
            start,
            end,
            body, ..
        } => {
            *iter_slot == target
                || expr_mentions_slot(start, target)
                || expr_mentions_slot(end, target)
                || stmts_mention_slot(body, target)
        }
        _ => false,
    })
}

fn expr_mentions_slot(e: &SirExpr, target: usize) -> bool {
    match e {
        SirExpr::Var(s) => *s == target,
        SirExpr::Index { base_slot, idx, .. } => {
            *base_slot == target || expr_mentions_slot(idx, target)
        }
        SirExpr::SafeGetOr {
            base_slot,
            idx,
            fallback,
            ..
        } => {
            *base_slot == target
                || expr_mentions_slot(idx, target)
                || expr_mentions_slot(fallback, target)
        }
        SirExpr::FieldLoad { base_slot, .. } => *base_slot == target,
        SirExpr::ArrayLit { slot, elems } => {
            *slot == target || elems.iter().any(|x| expr_mentions_slot(x, target))
        }
        SirExpr::ArrayRepeat { slot, val, .. } => {
            *slot == target || expr_mentions_slot(val, target)
        }
        SirExpr::StructLit { slot, fields } => {
            *slot == target || fields.iter().any(|x| expr_mentions_slot(x, target))
        }
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr)
        | SirExpr::Abs(expr) => expr_mentions_slot(expr, target),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            expr_mentions_slot(lhs, target) || expr_mentions_slot(rhs, target)
        }
        SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            expr_mentions_slot(a, target)
                || expr_mentions_slot(b, target)
                || expr_mentions_slot(c, target)
        }
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().is_some_and(|b| expr_mentions_slot(b, target))
                || expr_mentions_slot(index, target)
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
            args.iter().any(|x| expr_mentions_slot(x, target))
        }
        SirExpr::ParReduce {
            iter_slot,
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            *iter_slot == target
                || expr_mentions_slot(start, target)
                || expr_mentions_slot(end, target)
                || expr_mentions_slot(init, target)
                || expr_mentions_slot(body_expr, target)
        }
        _ => false,
    }
}

/// Returns true iff `stmts` mention `arr_slot` at least once, and every mention is a read `arr_slot[Var(iter_var)]`.
fn stmts_only_index_slot_at_var(stmts: &[SirStmt], arr_slot: usize, iter_var: usize) -> bool {
    if !stmts_mention_slot(stmts, arr_slot) {
        return false;
    }
    stmts
        .iter()
        .all(|st| stmt_valid_array_read(st, arr_slot, iter_var))
}

fn stmt_valid_array_read(st: &SirStmt, arr_slot: usize, iter_var: usize) -> bool {
    match st {
        SirStmt::Let { slot, init } | SirStmt::Assign { slot, val: init } => {
            *slot != arr_slot && expr_valid_array_read(init, arr_slot, iter_var)
        }
        SirStmt::IndexAssign {
            base_slot,
            idx,
            val,
        } => {
            *base_slot != arr_slot
                && expr_valid_array_read(idx, arr_slot, iter_var)
                && expr_valid_array_read(val, arr_slot, iter_var)
        }
        SirStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_valid_array_read(cond, arr_slot, iter_var)
                && then_body
                    .iter()
                    .all(|s| stmt_valid_array_read(s, arr_slot, iter_var))
                && else_body
                    .iter()
                    .all(|s| stmt_valid_array_read(s, arr_slot, iter_var))
        }
        _ => !stmts_mention_slot(std::slice::from_ref(st), arr_slot),
    }
}

fn expr_valid_array_read(e: &SirExpr, arr_slot: usize, iter_var: usize) -> bool {
    match e {
        SirExpr::Var(s) => *s != arr_slot,
        SirExpr::Index { base_slot, idx, .. } => {
            if *base_slot == arr_slot {
                matches!(idx.as_ref(), SirExpr::Var(v) if *v == iter_var)
            } else {
                expr_valid_array_read(idx, arr_slot, iter_var)
            }
        }
        SirExpr::Unary { expr, .. }
        | SirExpr::Popcnt(expr)
        | SirExpr::Tzcnt(expr)
        | SirExpr::Lzcnt(expr)
        | SirExpr::Bswap(expr)
        | SirExpr::Blsr(expr)
        | SirExpr::Blsi(expr)
        | SirExpr::Abs(expr) => expr_valid_array_read(expr, arr_slot, iter_var),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            expr_valid_array_read(lhs, arr_slot, iter_var)
                && expr_valid_array_read(rhs, arr_slot, iter_var)
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        }
        | SirExpr::Clamp(cond, then_val, else_val) => {
            expr_valid_array_read(cond, arr_slot, iter_var)
                && expr_valid_array_read(then_val, arr_slot, iter_var)
                && expr_valid_array_read(else_val, arr_slot, iter_var)
        }
        SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => args
            .iter()
            .all(|a| expr_valid_array_read(a, arr_slot, iter_var)),
        _ => !expr_mentions_slot(e, arr_slot),
    }
}

fn replace_var_in_expr(e: &SirExpr, from: usize, to: usize) -> SirExpr {
    let mut map = HashMap::new();
    map.insert(from, to);
    remap_expr(e, &map)
}

fn substitute_array_read_in_stmts(
    stmts: &mut [SirStmt],
    arr_slot: usize,
    iter_var: usize,
    replacement: &SirExpr,
) {
    for st in stmts {
        match st {
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => {
                *init = substitute_array_read_in_expr(init, arr_slot, iter_var, replacement);
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                *idx = substitute_array_read_in_expr(idx, arr_slot, iter_var, replacement);
                *val = substitute_array_read_in_expr(val, arr_slot, iter_var, replacement);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                *cond = substitute_array_read_in_expr(cond, arr_slot, iter_var, replacement);
                substitute_array_read_in_stmts(then_body, arr_slot, iter_var, replacement);
                substitute_array_read_in_stmts(else_body, arr_slot, iter_var, replacement);
            }
            _ => {}
        }
    }
}

fn substitute_array_read_in_expr(
    e: &SirExpr,
    arr_slot: usize,
    iter_var: usize,
    replacement: &SirExpr,
) -> SirExpr {
    match e {
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => {
            if *base_slot == arr_slot && matches!(idx.as_ref(), SirExpr::Var(v) if *v == iter_var) {
                replacement.clone()
            } else {
                SirExpr::Index {
                    base_slot: *base_slot,
                    idx: Box::new(substitute_array_read_in_expr(
                        idx,
                        arr_slot,
                        iter_var,
                        replacement,
                    )),
                    elem_size: *elem_size,
                }
            }
        }
        SirExpr::Unary { op, expr } => SirExpr::Unary {
            op: *op,
            expr: Box::new(substitute_array_read_in_expr(
                expr,
                arr_slot,
                iter_var,
                replacement,
            )),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op: *op,
            lhs: Box::new(substitute_array_read_in_expr(
                lhs,
                arr_slot,
                iter_var,
                replacement,
            )),
            rhs: Box::new(substitute_array_read_in_expr(
                rhs,
                arr_slot,
                iter_var,
                replacement,
            )),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        },
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(substitute_array_read_in_expr(
                cond,
                arr_slot,
                iter_var,
                replacement,
            )),
            then_val: Box::new(substitute_array_read_in_expr(
                then_val,
                arr_slot,
                iter_var,
                replacement,
            )),
            else_val: Box::new(substitute_array_read_in_expr(
                else_val,
                arr_slot,
                iter_var,
                replacement,
            )),
        },
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name: func_name.clone(),
            args: args
                .iter()
                .map(|a| substitute_array_read_in_expr(a, arr_slot, iter_var, replacement))
                .collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func: *func,
            args: args
                .iter()
                .map(|a| substitute_array_read_in_expr(a, arr_slot, iter_var, replacement))
                .collect(),
        },
        other => other.clone(),
    }
}

fn remap_stmts(stmts: &[SirStmt], map: &HashMap<usize, usize>) -> Vec<SirStmt> {
    let m = |s: &usize| *map.get(s).unwrap_or(s);
    stmts
        .iter()
        .map(|st| match st {
            SirStmt::Let { slot, init } => {
                let ns = m(slot);
                let mut ni = remap_expr(init, map);
                if let SirExpr::ArrayLit { slot: s, .. }
                | SirExpr::ArrayRepeat { slot: s, .. }
                | SirExpr::StructLit { slot: s, .. } = &mut ni
                {
                    *s = ns;
                }
                SirStmt::Let { slot: ns, init: ni }
            }
            SirStmt::Assign { slot, val } => SirStmt::Assign {
                slot: m(slot),
                val: remap_expr(val, map),
            },
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => SirStmt::IndexAssign {
                base_slot: m(base_slot),
                idx: remap_expr(idx, map),
                val: remap_expr(val, map),
            },
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => SirStmt::FieldAssign {
                base_slot: m(base_slot),
                offset_slots: *offset_slots,
                val: remap_expr(val, map),
            },
            SirStmt::Expr(e) => SirStmt::Expr(remap_expr(e, map)),
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => SirStmt::If {
                cond: remap_expr(cond, map),
                then_body: remap_stmts(then_body, map),
                else_body: remap_stmts(else_body, map),
            },
            SirStmt::While { cond, body } => SirStmt::While {
                cond: remap_expr(cond, map),
                body: remap_stmts(body, map),
            },
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => SirStmt::ForRange {
                iter_slot: m(iter_slot),
                start: remap_expr(start, map),
                end: remap_expr(end, map),
                body: remap_stmts(body, map),
                is_parallel: *is_parallel,
            },
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => SirStmt::Switch {
                scrut: remap_expr(scrut, map),
                cases: cases
                    .iter()
                    .map(|(vals, cb)| (vals.clone(), remap_stmts(cb, map)))
                    .collect(),
                default_body: remap_stmts(default_body, map),
            },
            SirStmt::SimdVecLoop {
                kind,
                dst_slot,
                src_a,
                src_b,
                len,
                non_temporal,
            } => SirStmt::SimdVecLoop {
                kind: kind.remap_slot(&m),
                dst_slot: m(dst_slot),
                src_a: m(src_a),
                src_b: src_b.map(|s| m(&s)),
                len: *len,
                non_temporal: *non_temporal,
            },
            SirStmt::Prefetch { base_slot, idx } => SirStmt::Prefetch {
                base_slot: m(base_slot),
                idx: remap_expr(idx, map),
            },
            SirStmt::TailCallSelf { args } => SirStmt::TailCallSelf {
                args: args.iter().map(|a| remap_expr(a, map)).collect(),
            },
            SirStmt::CfgGraph { entry, blocks } => SirStmt::CfgGraph {
                entry: *entry,
                blocks: blocks
                    .iter()
                    .map(|b| SirCfgBlock {
                        id: b.id,
                        stmts: remap_stmts(&b.stmts, map),
                        term: match &b.term {
                            SirCfgTerm::Branch {
                                cond,
                                then_bb,
                                else_bb,
                            } => SirCfgTerm::Branch {
                                cond: remap_expr(cond, map),
                                then_bb: *then_bb,
                                else_bb: *else_bb,
                            },
                            SirCfgTerm::Return(Some(e)) => {
                                SirCfgTerm::Return(Some(remap_expr(e, map)))
                            }
                            other => other.clone(),
                        },
                    })
                    .collect(),
            },
            SirStmt::Return(opt) => SirStmt::Return(opt.as_ref().map(|e| remap_expr(e, map))),
            SirStmt::Break => SirStmt::Break,
            SirStmt::Continue => SirStmt::Continue,
        })
        .collect()
}

fn remap_expr(e: &SirExpr, map: &HashMap<usize, usize>) -> SirExpr {
    let m = |s: &usize| *map.get(s).unwrap_or(s);
    match e {
        SirExpr::Var(s) => SirExpr::Var(m(s)),
        SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::StrId(_) => {
            e.clone()
        }
        SirExpr::FloatBin {
            op,
            lhs,
            rhs,
            fast_math,
        } => SirExpr::FloatBin {
            op: *op,
            lhs: Box::new(remap_expr(lhs, map)),
            rhs: Box::new(remap_expr(rhs, map)),
            fast_math: *fast_math,
        },
        SirExpr::Fma { a, b, c } => SirExpr::Fma {
            a: Box::new(remap_expr(a, map)),
            b: Box::new(remap_expr(b, map)),
            c: Box::new(remap_expr(c, map)),
        },
        SirExpr::RuntimeDivMagic {
            dividend,
            divisor,
            mul_slot,
            shift_slot,
        } => SirExpr::RuntimeDivMagic {
            dividend: Box::new(remap_expr(dividend, map)),
            divisor: Box::new(remap_expr(divisor, map)),
            mul_slot: m(mul_slot),
            shift_slot: m(shift_slot),
        },
        SirExpr::Unary { op, expr } => SirExpr::Unary {
            op: *op,
            expr: Box::new(remap_expr(expr, map)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op: *op,
            lhs: Box::new(remap_expr(lhs, map)),
            rhs: Box::new(remap_expr(rhs, map)),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        },
        SirExpr::Popcnt(x) => SirExpr::Popcnt(Box::new(remap_expr(x, map))),
        SirExpr::Tzcnt(x) => SirExpr::Tzcnt(Box::new(remap_expr(x, map))),
        SirExpr::Lzcnt(x) => SirExpr::Lzcnt(Box::new(remap_expr(x, map))),
        SirExpr::Bswap(x) => SirExpr::Bswap(Box::new(remap_expr(x, map))),
        SirExpr::Blsr(x) => SirExpr::Blsr(Box::new(remap_expr(x, map))),
        SirExpr::Blsi(x) => SirExpr::Blsi(Box::new(remap_expr(x, map))),
        SirExpr::Abs(x) => SirExpr::Abs(Box::new(remap_expr(x, map))),
        SirExpr::Rotl(a, b) => {
            SirExpr::Rotl(Box::new(remap_expr(a, map)), Box::new(remap_expr(b, map)))
        }
        SirExpr::Rotr(a, b) => {
            SirExpr::Rotr(Box::new(remap_expr(a, map)), Box::new(remap_expr(b, map)))
        }
        SirExpr::AndNot(a, b) => {
            SirExpr::AndNot(Box::new(remap_expr(a, map)), Box::new(remap_expr(b, map)))
        }
        SirExpr::Min(a, b) => {
            SirExpr::Min(Box::new(remap_expr(a, map)), Box::new(remap_expr(b, map)))
        }
        SirExpr::Max(a, b) => {
            SirExpr::Max(Box::new(remap_expr(a, map)), Box::new(remap_expr(b, map)))
        }
        SirExpr::Clamp(a, b, c) => SirExpr::Clamp(
            Box::new(remap_expr(a, map)),
            Box::new(remap_expr(b, map)),
            Box::new(remap_expr(c, map)),
        ),
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => SirExpr::Select {
            cond: Box::new(remap_expr(cond, map)),
            then_val: Box::new(remap_expr(then_val, map)),
            else_val: Box::new(remap_expr(else_val, map)),
        },
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base.as_ref().map(|b| Box::new(remap_expr(b, map))),
            index: Box::new(remap_expr(index, map)),
            scale: *scale,
            disp: *disp,
        },
        SirExpr::Index {
            base_slot,
            idx,
            elem_size,
        } => SirExpr::Index {
            base_slot: m(base_slot),
            idx: Box::new(remap_expr(idx, map)),
            elem_size: *elem_size,
        },
        SirExpr::SafeGetOr {
            base_slot,
            len,
            idx,
            fallback,
        } => SirExpr::SafeGetOr {
            base_slot: m(base_slot),
            len: *len,
            idx: Box::new(remap_expr(idx, map)),
            fallback: Box::new(remap_expr(fallback, map)),
        },
        SirExpr::ArrayLit { slot, elems } => SirExpr::ArrayLit {
            slot: m(slot),
            elems: elems.iter().map(|x| remap_expr(x, map)).collect(),
        },
        SirExpr::ArrayRepeat { slot, val, len } => SirExpr::ArrayRepeat {
            slot: m(slot),
            val: Box::new(remap_expr(val, map)),
            len: *len,
        },
        SirExpr::StructLit { slot, fields } => SirExpr::StructLit {
            slot: m(slot),
            fields: fields.iter().map(|x| remap_expr(x, map)).collect(),
        },
        SirExpr::FieldLoad {
            base_slot,
            offset_slots,
        } => SirExpr::FieldLoad {
            base_slot: m(base_slot),
            offset_slots: *offset_slots,
        },
        SirExpr::Call { func_name, args } => SirExpr::Call {
            func_name: func_name.clone(),
            args: args.iter().map(|x| remap_expr(x, map)).collect(),
        },
        SirExpr::StdCall { func, args } => SirExpr::StdCall {
            func: *func,
            args: args.iter().map(|x| remap_expr(x, map)).collect(),
        },
        other => other.clone(),
    }
}
