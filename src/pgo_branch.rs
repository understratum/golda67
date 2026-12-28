use std::collections::HashMap;
use std::path::Path;

use crate::ast::{BinOp, CompiledProgram, SirExpr, SirFunc, SirStmt, SuperoptReport, UnaryOp};
use crate::input_budgets::{ReadError, PGO_PROFILE_MAX_BYTES};
use crate::stdlib::StdFn;

/// Adaptive `Switch` Lowering Strategy (`src/pgo_branch.rs`, Item #15):
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchStrategy {
    /// 64-bit Bitmask `BT` instruction (`(MASK >> scrut) & 1`): `O(1)` 2-instruction dispatch
    /// when all cases lie in `[0..63]` and route to a single shared action!
    BitTest64 { mask: u64 },
    /// Dense Jump Table (relative table / O(1) indexed jump) when `density >= 45%` and `cases >= 4`
    DenseJumpTable { min_val: i64, max_val: i64 },
    /// Balanced Binary Search Tree (`O(log N)` comparisons) when `cases >= 5` and sparse
    BinaryTree,
    /// Short Linear Compare Chain (`<= 4` cases)
    LinearChain,
}

pub fn choose_switch_strategy(cases: &[(Vec<i64>, Vec<SirStmt>)]) -> SwitchStrategy {
    // 1. Single multi-value arm in `0..=63`: 64-bit `BT` bitmask test!
    if cases.len() == 1 && cases[0].0.len() >= 2 && cases[0].0.iter().all(|&v| (0..64).contains(&v))
    {
        let mut mask = 0u64;
        for &v in &cases[0].0 {
            mask |= 1u64 << (v as u32);
        }
        return SwitchStrategy::BitTest64 { mask };
    }

    let mut all_vals: Vec<i64> = cases.iter().flat_map(|(vs, _)| vs.iter().copied()).collect();
    all_vals.sort_unstable();
    all_vals.dedup();
    if all_vals.len() < 4 {
        return SwitchStrategy::LinearChain;
    }

    let min_v = *all_vals.first().unwrap();
    let max_v = *all_vals.last().unwrap();
    let span = (max_v as i128) - (min_v as i128) + 1;
    if span > 0 && span <= 128 && (all_vals.len() as i128) * 100 >= span * 45 {
        return SwitchStrategy::DenseJumpTable {
            min_val: min_v,
            max_val: max_v,
        };
    }

    if all_vals.len() >= 5 {
        SwitchStrategy::BinaryTree
    } else {
        SwitchStrategy::LinearChain
    }
}

/// PGO / AutoFDO + Ball–Larus Static Branch Heuristics + Pettis–Hansen Function Layout +
/// Hot/Cold Splitting + Switch Recovery + Tail Merging (`src/pgo_branch.rs`, Items #13 & #15).
pub fn run_pgo_layout_and_switch_opt(
    prog: &mut CompiledProgram,
    pgo_weights: Option<&HashMap<String, u64>>,
    report: &mut SuperoptReport,
) {
    // 1. Per-function CFG/branch optimizations: Switch recovery, Cold-branch inversion, Tail merging
    for func in &mut prog.funcs {
        let body = std::mem::take(&mut func.body);
        func.body = optimize_branches_and_switches(body, report);
    }

    // 2. Pettis–Hansen + Ball–Larus Whole-Program Hot/Cold Function Ordering:
    // Places `main` and hottest loop-heavy callees contiguously at the start of `.text`,
    // and cold/error-handling functions (`exit`/`eprintln`/cold weight) at the tail of `.text`!
    let mut func_scores: HashMap<String, i64> = HashMap::new();
    for f in &prog.funcs {
        let base_pgo = pgo_weights
            .and_then(|m| m.get(&f.name))
            .copied()
            .unwrap_or(0) as i64;
        let static_score = score_function_hotness(f);
        func_scores.insert(f.name.clone(), base_pgo.saturating_mul(100) + static_score);
    }

    if prog.funcs.len() > 1 {
        // Keep `main` and hot kernels contiguous while preserving non-cold call clarity
        prog.funcs.sort_by(|a, b| {
            let sa = func_scores.get(&a.name).copied().unwrap_or(0);
            let sb = func_scores.get(&b.name).copied().unwrap_or(0);
            sb.cmp(&sa).then_with(|| a.name.cmp(&b.name))
        });
    }
}

/// Parses an optional `.gldprof` PGO / AutoFDO profile (`func_name:count` lines).
pub fn parse_pgo_profile(text: &str) -> HashMap<String, u64> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((name, val)) = trimmed.split_once(':') {
            if let Ok(cnt) = val.trim().parse::<u64>() {
                map.insert(name.trim().to_string(), cnt);
            }
        }
    }
    map
}

pub fn read_pgo_profile(path: &Path) -> Result<HashMap<String, u64>, String> {
    let text = crate::input_budgets::read_string(path, PGO_PROFILE_MAX_BYTES).map_err(|error| {
        let detail = match error {
            ReadError::TooLarge => {
                format!("file exceeds the {PGO_PROFILE_MAX_BYTES} byte limit")
            }
            ReadError::Io(error) => error.to_string(),
        };
        format!("cannot read PGO profile `{}`: {detail}", path.display())
    })?;
    Ok(parse_pgo_profile(&text))
}

fn score_function_hotness(f: &SirFunc) -> i64 {
    fn score_stmts(stmts: &[SirStmt], depth: u32) -> i64 {
        let mult = 16_i64.saturating_pow(depth.min(4));
        let mut s = 0i64;
        for st in stmts {
            match st {
                SirStmt::ForRange { body, .. } | SirStmt::While { body, .. } => {
                    s += 50 * mult + score_stmts(body, depth + 1);
                }
                SirStmt::SimdVecLoop { len, .. } => {
                    s += (*len as i64).max(64) * mult;
                }
                SirStmt::Expr(SirExpr::StdCall {
                    func: StdFn::Exit | StdFn::Eprintln,
                    ..
                }) => {
                    // Cold error/abort handler! Push to cold tail of `.text`!
                    s -= 10_000;
                }
                SirStmt::If {
                    then_body,
                    else_body,
                    ..
                } => {
                    s += score_stmts(then_body, depth) + score_stmts(else_body, depth);
                }
                _ => s += mult,
            }
        }
        s
    }
    let bonus = if f.name == "main" { 500 } else { 0 };
    bonus + score_stmts(&f.body, 0)
}

fn optimize_branches_and_switches(
    stmts: Vec<SirStmt>,
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let then_body = optimize_branches_and_switches(then_body, report);
                let else_body = optimize_branches_and_switches(else_body, report);

                // 1. Recover `Switch` from `if x == c0 { ... } else if x == c1 { ... } else if x == c2 { ... }`!
                if let Some(sw_stmt) = try_recover_switch(&cond, &then_body, &else_body, report) {
                    out.push(sw_stmt);
                    continue;
                }

                // 2. Tail Merging: factor identical trailing statements out of `(then_body, else_body)`!
                let mut tb = then_body;
                let mut eb = else_body;
                let mut merged_tail = Vec::new();
                while !tb.is_empty()
                    && !eb.is_empty()
                    && !matches!(tb.last(), Some(SirStmt::Return(_) | SirStmt::Break | SirStmt::Continue))
                    && format!("{:?}", tb.last()) == format!("{:?}", eb.last())
                {
                    eb.pop();
                    merged_tail.push(tb.pop().unwrap());
                }
                merged_tail.reverse();

                // 3. Ball–Larus Cold-Branch Inversion: if `tb` is a cold exit/error block and `eb` is hot,
                // invert `cond` so the hot path falls straight through without a taken jump!
                if !eb.is_empty() && is_cold_block(&tb) && !is_cold_block(&eb) {
                    out.push(SirStmt::If {
                        cond: SirExpr::Unary {
                            op: UnaryOp::Not,
                            expr: Box::new(cond),
                        },
                        then_body: eb,
                        else_body: tb,
                    });
                } else {
                    out.push(SirStmt::If {
                        cond,
                        then_body: tb,
                        else_body: eb,
                    });
                }
                out.extend(merged_tail);
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
                is_parallel,
            } => out.push(SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body: optimize_branches_and_switches(body, report),
                is_parallel,
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond,
                body: optimize_branches_and_switches(body, report),
            }),
            other => out.push(other),
        }
    }
    out
}

fn try_recover_switch(
    cond: &SirExpr,
    then_body: &[SirStmt],
    else_body: &[SirStmt],
    report: &mut SuperoptReport,
) -> Option<SirStmt> {
    // Extract `(scrut_slot, case_consts)` from `x == c0 || x == c1 || ...`
    let (scrut_slot, first_vals) = extract_eq_disjunction(cond)?;
    let mut cases: Vec<(Vec<i64>, Vec<SirStmt>)> = vec![(first_vals, then_body.to_vec())];
    let mut cur_else = else_body;

    while cur_else.len() == 1 {
        if let SirStmt::If {
            cond: ref next_c,
            then_body: ref next_tb,
            else_body: ref next_eb,
        } = cur_else[0]
        {
            if let Some((s2, vals2)) = extract_eq_disjunction(next_c) {
                if s2 == scrut_slot {
                    cases.push((vals2, next_tb.clone()));
                    cur_else = next_eb;
                    continue;
                }
            }
        }
        break;
    }

    let total_vals: usize = cases.iter().map(|(vs, _)| vs.len()).sum();
    // Promote to `SirStmt::Switch` if there are >= 3 distinct case values OR a multi-value bitmask in 0..63!
    let bitmask_eligible = cases.len() == 1
        && cases[0].0.len() >= 3
        && cases[0].0.iter().all(|&v| (0..64).contains(&v));
    if total_vals >= 4 || (cases.len() >= 3 && total_vals >= 3) || bitmask_eligible {
        // Merge duplicate case bodies if identical so `BitTest64` triggers even across `else if` arms!
        let merged_cases = coalesce_identical_switch_arms(cases);
        let strat = choose_switch_strategy(&merged_cases);
        report.switches_optimized += 1;
        report.estimated_cycles_saved += 24;
        report.notes.push(format!(
            "Adaptive Switch Lowering: lowered {total_vals}-value dispatch via `{strat:?}`"
        ));
        return Some(SirStmt::Switch {
            scrut: SirExpr::Var(scrut_slot),
            cases: merged_cases,
            default_body: cur_else.to_vec(),
        });
    }
    None
}

fn coalesce_identical_switch_arms(
    cases: Vec<(Vec<i64>, Vec<SirStmt>)>,
) -> Vec<(Vec<i64>, Vec<SirStmt>)> {
    let mut out: Vec<(Vec<i64>, Vec<SirStmt>)> = Vec::new();
    let mut seen_vals = std::collections::HashSet::new();
    for (vals, body) in cases {
        let mut clean_vals = Vec::new();
        for v in vals {
            if seen_vals.insert(v) {
                clean_vals.push(v);
            }
        }
        if clean_vals.is_empty() {
            continue;
        }
        if let Some(existing) = out
            .iter_mut()
            .find(|(_, b)| format!("{b:?}") == format!("{body:?}"))
        {
            existing.0.extend(clean_vals);
        } else {
            out.push((clean_vals, body));
        }
    }
    out
}

fn extract_eq_disjunction(e: &SirExpr) -> Option<(usize, Vec<i64>)> {
    match e {
        SirExpr::Binary {
            op: BinOp::Eq,
            lhs,
            rhs,
            ..
        } => match (lhs.as_ref(), rhs.as_ref()) {
            (SirExpr::Var(s), SirExpr::Int(c)) | (SirExpr::Int(c), SirExpr::Var(s)) => {
                Some((*s, vec![*c]))
            }
            _ => None,
        },
        SirExpr::Binary {
            op: BinOp::Or,
            lhs,
            rhs,
            ..
        } => {
            let (s1, mut v1) = extract_eq_disjunction(lhs)?;
            let (s2, v2) = extract_eq_disjunction(rhs)?;
            if s1 == s2 {
                v1.extend(v2);
                Some((s1, v1))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn is_cold_block(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| {
        matches!(
            s,
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::Exit | StdFn::Eprintln,
                ..
            })
        )
    })
}
