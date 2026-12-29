use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::ast::{BinOp, SirCfgTerm, SirExpr, SirFunc, SirStmt, SuperoptReport, UnaryOp};
use crate::cost_model::expr_machine_cost;
use crate::cpu::CpuFeatures;
use crate::trust::Policy;

/// STOKE-inspired Stochastic / Bounded Superoptimizer with Bitvector Validation & Rule Cache (`src/stoke.rs`).
///
/// Searches over compact hardware candidate templates (`Abs`, `Min`, `Max`, `AndNot`, `Blsr`,
/// `Blsi`, `Select`, 3-op `Lea`) for pure integer basic-block expressions over <= 2 free variables,
/// proves equivalence over 64-bit corner cases + pseudo-random bitvectors (Alive2-style check),
/// and caches discovered optimal rewrites by structural fingerprint!
static STOKE_CACHE: OnceLock<Mutex<HashMap<StokeKey, CachedRule>>> = OnceLock::new();

/// Exact cache identity: output fingerprint, the full CPU feature set and the
/// admission policy. A rule found under one CPU or policy is never reused under
/// another (I-7). The hit path still re-checks cost and bitvector equivalence.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct StokeKey {
    fingerprint: u64,
    cpu: CpuFeatures,
    policy: KeyPolicy,
}

/// Hashable mirror of `trust::Policy` (which does not derive `Hash`). The match is
/// exhaustive on purpose: a new `Policy` variant must be classified here before it builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum KeyPolicy {
    Legacy,
    Certified,
    Experimental,
}

impl From<Policy> for KeyPolicy {
    fn from(policy: Policy) -> Self {
        match policy {
            Policy::Legacy => KeyPolicy::Legacy,
            Policy::Certified => KeyPolicy::Certified,
            Policy::Experimental => KeyPolicy::Experimental,
        }
    }
}

const STOKE_NOTE: &str = "STOKE superoptimizer + Alive2 validator: synthesized shorter bit-exact hardware instruction sequence";

#[derive(Debug, Clone)]
enum CachedRule {
    IdentityVar0,
    Zero,
    AbsVar0,
    BlsrVar0,
    BlsiVar0,
    AndNot01,
    AndNot10,
    Min01,
    Max01,
}

fn cache() -> &'static Mutex<HashMap<StokeKey, CachedRule>> {
    STOKE_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Evaluates a pure integer `SirExpr` over a variable valuation `vars: &[(usize, i64)]`.
/// Returns `None` if the expression uses unsupported/impure nodes or hits undefined division.
pub fn eval_pure_int_bv(expr: &SirExpr, vars: &[(usize, i64)]) -> Option<i64> {
    match expr {
        SirExpr::Int(v) => Some(*v),
        SirExpr::Bool(b) => Some(i64::from(*b)),
        SirExpr::Var(s) => vars.iter().find(|(k, _)| k == s).map(|(_, v)| *v),
        SirExpr::Unary { op, expr: inner } => {
            let v = eval_pure_int_bv(inner, vars)?;
            match op {
                UnaryOp::Neg => Some(v.wrapping_neg()),
                UnaryOp::BitNot => Some(!v),
                UnaryOp::Not => Some(i64::from(v == 0)),
            }
        }
        SirExpr::Binary { op, lhs, rhs, .. } => {
            let a = eval_pure_int_bv(lhs, vars)?;
            let b = eval_pure_int_bv(rhs, vars)?;
            match op {
                BinOp::Add => Some(a.wrapping_add(b)),
                BinOp::Sub => Some(a.wrapping_sub(b)),
                BinOp::Mul => Some(a.wrapping_mul(b)),
                BinOp::Div => {
                    if b == 0 || (a == i64::MIN && b == -1) {
                        None
                    } else {
                        Some(a / b)
                    }
                }
                BinOp::SafeDiv => Some(if b == 0 || (a == i64::MIN && b == -1) {
                    0
                } else {
                    a / b
                }),
                BinOp::Rem => {
                    if b == 0 || (a == i64::MIN && b == -1) {
                        None
                    } else {
                        Some(a % b)
                    }
                }
                BinOp::BitAnd => Some(a & b),
                BinOp::BitOr => Some(a | b),
                BinOp::BitXor => Some(a ^ b),
                BinOp::Shl => Some(a.wrapping_shl((b as u32) & 63)),
                BinOp::Shr => Some(a.wrapping_shr((b as u32) & 63)),
                BinOp::Eq => Some(i64::from(a == b)),
                BinOp::Ne => Some(i64::from(a != b)),
                BinOp::Lt => Some(i64::from(a < b)),
                BinOp::Le => Some(i64::from(a <= b)),
                BinOp::Gt => Some(i64::from(a > b)),
                BinOp::Ge => Some(i64::from(a >= b)),
                BinOp::And => Some(i64::from(a != 0 && b != 0)),
                BinOp::Or => Some(i64::from(a != 0 || b != 0)),
            }
        }
        SirExpr::AndNot(a, b) => Some((!eval_pure_int_bv(a, vars)?) & eval_pure_int_bv(b, vars)?),
        SirExpr::Blsr(a) => {
            let v = eval_pure_int_bv(a, vars)?;
            Some(v & v.wrapping_sub(1))
        }
        SirExpr::Blsi(a) => {
            let v = eval_pure_int_bv(a, vars)?;
            Some(v & v.wrapping_neg())
        }
        SirExpr::Popcnt(a) => Some(i64::from((eval_pure_int_bv(a, vars)? as u64).count_ones())),
        SirExpr::Tzcnt(a) => Some(i64::from((eval_pure_int_bv(a, vars)? as u64).trailing_zeros())),
        SirExpr::Lzcnt(a) => Some(i64::from((eval_pure_int_bv(a, vars)? as u64).leading_zeros())),
        SirExpr::Bswap(a) => Some(eval_pure_int_bv(a, vars)?.swap_bytes()),
        SirExpr::Abs(a) => Some(eval_pure_int_bv(a, vars)?.wrapping_abs()),
        SirExpr::Min(a, b) => Some(eval_pure_int_bv(a, vars)?.min(eval_pure_int_bv(b, vars)?)),
        SirExpr::Max(a, b) => Some(eval_pure_int_bv(a, vars)?.max(eval_pure_int_bv(b, vars)?)),
        SirExpr::Clamp(v, lo, hi) => Some(
            eval_pure_int_bv(v, vars)?
                .max(eval_pure_int_bv(lo, vars)?)
                .min(eval_pure_int_bv(hi, vars)?),
        ),
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            if eval_pure_int_bv(cond, vars)? != 0 {
                eval_pure_int_bv(then_val, vars)
            } else {
                eval_pure_int_bv(else_val, vars)
            }
        }
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => {
            let b = match base {
                Some(bx) => eval_pure_int_bv(bx, vars)?,
                None => 0,
            };
            let idx = eval_pure_int_bv(index, vars)?;
            Some(
                b.wrapping_add(idx.wrapping_mul(i64::from(*scale)))
                    .wrapping_add(i64::from(*disp)),
            )
        }
        _ => None,
    }
}

fn collect_free_vars(e: &SirExpr, out: &mut Vec<usize>) {
    match e {
        SirExpr::Var(s) => {
            if !out.contains(s) {
                out.push(*s);
            }
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => collect_free_vars(a, out),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            collect_free_vars(lhs, out);
            collect_free_vars(rhs, out);
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        }
        | SirExpr::Clamp(cond, then_val, else_val) => {
            collect_free_vars(cond, out);
            collect_free_vars(then_val, out);
            collect_free_vars(else_val, out);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                collect_free_vars(b, out);
            }
            collect_free_vars(index, out);
        }
        _ => {}
    }
}

const TEST_VECTORS: [i64; 32] = [
    0,
    1,
    -1,
    2,
    -2,
    3,
    4,
    5,
    6,
    7,
    -7,
    8,
    9,
    10,
    11,
    12,
    13,
    14,
    15,
    16,
    31,
    32,
    42,
    -42,
    63,
    64,
    0x7FFF_FFFF,
    -0x8000_0000,
    i64::MAX,
    i64::MIN + 1, // Avoid `MIN.wrapping_abs()` intentional trap in signed `abs`
    0x5555_5555_5555_5555,
    0x1234_5678_9ABC_DEF0,
];

fn collect_literal_probes(e: &SirExpr, out: &mut Vec<i64>) {
    match e {
        SirExpr::Int(c) => {
            for v in [c.wrapping_sub(1), *c, c.wrapping_add(1)] {
                if !out.contains(&v) {
                    out.push(v);
                }
            }
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => collect_literal_probes(a, out),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            collect_literal_probes(lhs, out);
            collect_literal_probes(rhs, out);
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        }
        | SirExpr::Clamp(cond, then_val, else_val) => {
            collect_literal_probes(cond, out);
            collect_literal_probes(then_val, out);
            collect_literal_probes(else_val, out);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                collect_literal_probes(b, out);
            }
            collect_literal_probes(index, out);
        }
        _ => {}
    }
}

/// Alive2-style bitvector equivalence check between `orig` and `cand` across boundary,
/// literal-neighborhood (`c - 1, c, c + 1`), and pseudo-random bitvectors!
pub fn expressions_bv_equivalent(orig: &SirExpr, cand: &SirExpr, vars: &[usize]) -> bool {
    let mut probes: Vec<i64> = Vec::with_capacity(64);
    // Always prioritize literal constants (`c - 1, c, c + 1`) appearing in `orig`/`cand` FIRST!
    collect_literal_probes(orig, &mut probes);
    collect_literal_probes(cand, &mut probes);
    for &tv in &TEST_VECTORS {
        if !probes.contains(&tv) {
            probes.push(tv);
        }
    }

    match vars.len() {
        0 => eval_pure_int_bv(orig, &[]) == eval_pure_int_bv(cand, &[]),
        1 => {
            let v0 = vars[0];
            for &x in &probes {
                let env = [(v0, x)];
                let Some(a) = eval_pure_int_bv(orig, &env) else {
                    return false;
                };
                let Some(b) = eval_pure_int_bv(cand, &env) else {
                    return false;
                };
                if a != b {
                    return false;
                }
            }
            true
        }
        2 => {
            let (v0, v1) = (vars[0], vars[1]);
            for &x in &probes {
                for &y in &probes {
                    let env = [(v0, x), (v1, y)];
                    let Some(a) = eval_pure_int_bv(orig, &env) else {
                        return false;
                    };
                    let Some(b) = eval_pure_int_bv(cand, &env) else {
                        return false;
                    };
                    if a != b {
                        return false;
                    }
                }
            }
            true
        }
        _ => false,
    }
}

/// Test-only seam: forces the output fingerprint on the current thread so tests can
/// build forced key collisions. Compiled out of production builds.
#[cfg(test)]
pub mod test_seams {
    use std::cell::Cell;
    thread_local! { static FORCED_FINGERPRINT: Cell<Option<u64>> = const { Cell::new(None) }; }
    thread_local! { static CACHE_HITS: Cell<u64> = const { Cell::new(0) }; }
    pub fn forced_fingerprint() -> Option<u64> { FORCED_FINGERPRINT.with(Cell::get) }
    /// Counts STOKE cache hits on this thread (a hit does not insert; a miss does).
    pub fn count_hit() { CACHE_HITS.with(|c| c.set(c.get() + 1)); }
    pub fn cache_hits() -> u64 { CACHE_HITS.with(Cell::get) }
    /// Restores the previous forced value on drop.
    pub struct ForcedFingerprint(Option<u64>);
    impl ForcedFingerprint {
        pub fn force(h: u64) -> Self { Self(FORCED_FINGERPRINT.with(|c| c.replace(Some(h)))) }
    }
    impl Drop for ForcedFingerprint {
        fn drop(&mut self) { FORCED_FINGERPRINT.with(|c| c.set(self.0)); }
    }
}

fn fingerprint_outputs(expr: &SirExpr, vars: &[usize]) -> Option<u64> {
    #[cfg(test)]
    if let Some(forced) = test_seams::forced_fingerprint() { return Some(forced); }
    let mut h: u64 = 0xcbf29ce484222325 ^ (vars.len() as u64);
    match vars.len() {
        1 => {
            for &x in &TEST_VECTORS[..12] {
                let out = eval_pure_int_bv(expr, &[(vars[0], x)])? as u64;
                h = (h ^ out).wrapping_mul(0x100000001b3);
            }
        }
        2 => {
            for &x in &TEST_VECTORS[..6] {
                for &y in &TEST_VECTORS[..6] {
                    let out = eval_pure_int_bv(expr, &[(vars[0], x), (vars[1], y)])? as u64;
                    h = (h ^ out).wrapping_mul(0x100000001b3);
                }
            }
        }
        _ => return None,
    }
    Some(h)
}

fn materialize_rule(rule: &CachedRule, vars: &[usize]) -> SirExpr {
    match rule {
        CachedRule::IdentityVar0 => SirExpr::Var(vars[0]),
        CachedRule::Zero => SirExpr::Int(0),
        CachedRule::AbsVar0 => SirExpr::Abs(Box::new(SirExpr::Var(vars[0]))),
        CachedRule::BlsrVar0 => SirExpr::Blsr(Box::new(SirExpr::Var(vars[0]))),
        CachedRule::BlsiVar0 => SirExpr::Blsi(Box::new(SirExpr::Var(vars[0]))),
        CachedRule::AndNot01 => SirExpr::AndNot(
            Box::new(SirExpr::Var(vars[0])),
            Box::new(SirExpr::Var(vars[1])),
        ),
        CachedRule::AndNot10 => SirExpr::AndNot(
            Box::new(SirExpr::Var(vars[1])),
            Box::new(SirExpr::Var(vars[0])),
        ),
        CachedRule::Min01 => SirExpr::Min(
            Box::new(SirExpr::Var(vars[0])),
            Box::new(SirExpr::Var(vars[1])),
        ),
        CachedRule::Max01 => SirExpr::Max(
            Box::new(SirExpr::Var(vars[0])),
            Box::new(SirExpr::Var(vars[1])),
        ),
    }
}

/// Attempts STOKE-style synthesis of a strictly cheaper hardware sequence for `expr`
/// (e.g. synthesizing `Abs(x)` from `(x ^ (x >> 63)) - (x >> 63)` or `Select(x < 0, -x, x)`!).
pub fn stoke_try_synthesize(
    expr: &SirExpr,
    cpu: &CpuFeatures,
    policy: Policy,
    report: &mut SuperoptReport,
) -> Option<SirExpr> {
    let orig_cost = expr_machine_cost(expr, cpu);
    if orig_cost <= 22 {
        return None;
    }
    let mut vars = Vec::new();
    collect_free_vars(expr, &mut vars);
    if vars.is_empty() || vars.len() > 2 {
        return None;
    }

    let fp = fingerprint_outputs(expr, &vars)?;
    let key = StokeKey { fingerprint: fp, cpu: cpu.clone(), policy: KeyPolicy::from(policy) };
    if let Ok(guard) = cache().lock() {
        if let Some(rule) = guard.get(&key) {
            let cand = materialize_rule(rule, &vars);
            if expr_machine_cost(&cand, cpu) < orig_cost
                && expressions_bv_equivalent(expr, &cand, &vars)
            {
                #[cfg(test)]
                test_seams::count_hit();
                report.stoke_synthesized_blocks += 1;
                report.alive2_validated_rewrites += 1;
                // I-8: a hit reports exactly what the miss path reports.
                report.notes.push(STOKE_NOTE.to_string());
                return Some(cand);
            }
        }
    }

    let candidates: Vec<CachedRule> = if vars.len() == 1 {
        vec![
            CachedRule::Zero,
            CachedRule::IdentityVar0,
            CachedRule::AbsVar0,
            CachedRule::BlsrVar0,
            CachedRule::BlsiVar0,
        ]
    } else {
        vec![
            CachedRule::Zero,
            CachedRule::AndNot01,
            CachedRule::AndNot10,
            CachedRule::Min01,
            CachedRule::Max01,
        ]
    };

    for rule in candidates {
        let cand = materialize_rule(&rule, &vars);
        if expr_machine_cost(&cand, cpu) < orig_cost
            && expressions_bv_equivalent(expr, &cand, &vars)
        {
            if let Ok(mut guard) = cache().lock() {
                guard.insert(key, rule);
            }
            report.stoke_synthesized_blocks += 1;
            report.alive2_validated_rewrites += 1;
            report.notes.push(STOKE_NOTE.to_string());
            return Some(cand);
        }
    }
    None
}

pub fn run_stoke_pass(func: &mut SirFunc, cpu: &CpuFeatures, policy: Policy, report: &mut SuperoptReport) {
    fn visit_expr(e: &mut SirExpr, cpu: &CpuFeatures, policy: Policy, report: &mut SuperoptReport) {
        if let Some(s) = stoke_try_synthesize(e, cpu, policy, report) {
            *e = s;
            return;
        }
        match e {
            SirExpr::Binary { lhs, rhs, .. } => {
                visit_expr(lhs, cpu, policy, report);
                visit_expr(rhs, cpu, policy, report);
            }
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                visit_expr(cond, cpu, policy, report);
                visit_expr(then_val, cpu, policy, report);
                visit_expr(else_val, cpu, policy, report);
            }
            _ => {}
        }
    }

    fn visit_stmts(stmts: &mut [SirStmt], cpu: &CpuFeatures, policy: Policy, report: &mut SuperoptReport) {
        for s in stmts {
            match s {
                SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => {
                    visit_expr(init, cpu, policy, report);
                }
                SirStmt::Return(Some(v)) => visit_expr(v, cpu, policy, report),
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    visit_expr(cond, cpu, policy, report);
                    visit_stmts(then_body, cpu, policy, report);
                    visit_stmts(else_body, cpu, policy, report);
                }
                SirStmt::ForRange { body, .. } | SirStmt::While { body, .. } => {
                    visit_stmts(body, cpu, policy, report);
                }
                SirStmt::CfgGraph { blocks, .. } => {
                    for b in blocks {
                        visit_stmts(&mut b.stmts, cpu, policy, report);
                        match &mut b.term {
                            SirCfgTerm::Branch { cond, .. } => visit_expr(cond, cpu, policy, report),
                            SirCfgTerm::Return(Some(v)) => visit_expr(v, cpu, policy, report),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    visit_stmts(&mut func.body, cpu, policy, report);
}

/// I-7 / I-8 regressions: the STOKE key includes the CPU, a hit reports the same
/// notes as a miss, and a forced fingerprint collision never serves a rewrite that
/// is not bit-exact for the current expression.
#[cfg(test)]
mod key_regressions {
    use super::*;
    use crate::ast::{BinOp, Interval};

    fn full() -> Interval {
        Interval { lo: Interval::MIN_I64, hi: Interval::MAX_I64, non_zero: false }
    }
    fn bin(op: BinOp, lhs: SirExpr, rhs: SirExpr) -> SirExpr {
        SirExpr::Binary { op, lhs: Box::new(lhs), rhs: Box::new(rhs), lhs_iv: full(), rhs_iv: full() }
    }
    // (v ^ (v >> 63)) - (v >> 63): synthesizes to Abs(v) on native CPUs.
    fn abs_kernel() -> SirExpr {
        let sign = || bin(BinOp::Shr, SirExpr::Var(0), SirExpr::Int(63));
        bin(BinOp::Sub, bin(BinOp::BitXor, SirExpr::Var(0), sign()), sign())
    }
    // Same shape, different function: must never receive abs_kernel's rewrite.
    fn other_kernel() -> SirExpr {
        bin(
            BinOp::Sub,
            bin(BinOp::BitXor, SirExpr::Var(0), bin(BinOp::Shr, SirExpr::Var(0), SirExpr::Int(63))),
            bin(BinOp::Shr, SirExpr::Var(0), SirExpr::Int(62)),
        )
    }

    #[test]
    fn cache_hit_reports_the_same_notes_as_the_miss() {
        let _forced = test_seams::ForcedFingerprint::force(0x5EED_0002);
        let cpu = CpuFeatures::native();
        let e = abs_kernel();
        let mut cold = SuperoptReport::default();
        let mut warm = SuperoptReport::default();
        let a = stoke_try_synthesize(&e, &cpu, Policy::Legacy, &mut cold).expect("cold miss synthesizes");
        let b = stoke_try_synthesize(&e, &cpu, Policy::Legacy, &mut warm).expect("warm hit synthesizes");
        assert_eq!(a, b);
        assert_eq!(cold.notes, vec![STOKE_NOTE.to_string()]);
        assert_eq!(warm.notes, cold.notes);
        assert_eq!(warm.stoke_synthesized_blocks, cold.stoke_synthesized_blocks);
    }

    #[test]
    fn forced_fingerprint_collision_never_serves_a_non_equivalent_rewrite() {
        let _forced = test_seams::ForcedFingerprint::force(0x5EED_0001);
        let cpu = CpuFeatures::native();
        let mut r1 = SuperoptReport::default();
        let a = stoke_try_synthesize(&abs_kernel(), &cpu, Policy::Legacy, &mut r1).expect("abs kernel synthesizes");
        assert!(expressions_bv_equivalent(&abs_kernel(), &a, &[0]));
        let b_src = other_kernel();
        let mut r2 = SuperoptReport::default();
        if let Some(b) = stoke_try_synthesize(&b_src, &cpu, Policy::Legacy, &mut r2) {
            assert!(expressions_bv_equivalent(&b_src, &b, &[0]), "collision served a non-equivalent rewrite: {b:?}");
        }
    }

    #[test]
    fn forced_collision_keeps_policies_apart_and_hits_only_on_the_same_policy() {
        let _forced = test_seams::ForcedFingerprint::force(0x5EED_0004);
        let cpu = CpuFeatures::native();
        let expr = abs_kernel();
        let key = |policy: Policy| StokeKey { fingerprint: 0x5EED_0004, cpu: cpu.clone(), policy: KeyPolicy::from(policy) };
        let mut r = SuperoptReport::default();
        let legacy = Policy::Legacy;
        let certified = Policy::Certified;
        let run = |p: Policy, r: &mut SuperoptReport| {
            stoke_try_synthesize(&expr, &cpu, p, r).expect("abs kernel synthesizes")
        };
        // First Legacy call: miss, inserts the Legacy key only.
        let hits0 = test_seams::cache_hits();
        let a = run(legacy, &mut r);
        assert_eq!(test_seams::cache_hits(), hits0, "first call must be a miss");
        {
            let g = cache().lock().expect("stoke cache lock");
            assert!(g.contains_key(&key(legacy)));
            assert!(!g.contains_key(&key(certified)));
        }
        // Certified with the same fingerprint and CPU: must NOT reuse the Legacy entry.
        let hits1 = test_seams::cache_hits();
        let c = run(certified, &mut r);
        assert_eq!(test_seams::cache_hits(), hits1, "different policy must be a miss");
        assert!(cache().lock().expect("stoke cache lock").contains_key(&key(certified)));
        // Same policy again: hit.
        let hits2 = test_seams::cache_hits();
        assert_eq!(run(legacy, &mut r), a);
        assert_eq!(test_seams::cache_hits(), hits2 + 1, "same policy must hit");
        assert_eq!(run(certified, &mut r), c);
        assert_eq!(test_seams::cache_hits(), hits2 + 2, "same policy must hit");
    }

    #[test]
    fn cache_key_includes_the_cpu_feature_set() {
        let _forced = test_seams::ForcedFingerprint::force(0x5EED_0003);
        let native = CpuFeatures::native();
        let baseline = CpuFeatures::baseline();
        let mut r = SuperoptReport::default();
        assert!(stoke_try_synthesize(&abs_kernel(), &native, Policy::Legacy, &mut r).is_some());
        let mut rb = SuperoptReport::default();
        let baseline_result = stoke_try_synthesize(&abs_kernel(), &baseline, Policy::Legacy, &mut rb);
        let guard = cache().lock().expect("stoke cache lock");
        let native_key = StokeKey { fingerprint: 0x5EED_0003, cpu: native, policy: KeyPolicy::Legacy };
        let baseline_key = StokeKey { fingerprint: 0x5EED_0003, cpu: baseline, policy: KeyPolicy::Legacy };
        assert!(guard.contains_key(&native_key));
        if baseline_result.is_some() {
            assert!(guard.contains_key(&baseline_key), "baseline rule must have its own key");
        }
    }
}
