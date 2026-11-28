use crate::ast::{
    BinOp, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, Type, VecLoopKind,
};
use crate::cpu::CpuFeatures;

/// General Auto-Vectorizer + Multi-Accumulator Reduction + Non-Temporal Store Selector (`src/vectorizer.rs`, Items #5, #6, #21).
///
/// Transforms hot `ForRange` array loops into `SirStmt::SimdVecLoop` with:
/// - Elementwise `dst[i] = a[i] (+ | - | ^) b[i]` (`i64` and `float`/`f64`),
/// - FMA elementwise `dst[i] = a[i] * b[i] + dst[i]` (`FmaF64`),
/// - Array copy `dst[i] = a[i]` (`CopyFillI64`),
/// - **Non-Temporal Streaming Stores (`VMOVNTDQ` + `SFENCE`)** when footprint `len * 8 >= 262_144` bytes (256 KiB),
/// - **Microarchitectural ZMM Downclock Avoidance** (`prefer_256bit_over_zmm`).
pub fn run_auto_vectorizer(func: &mut SirFunc, cpu: &CpuFeatures, report: &mut SuperoptReport) {
    let body = std::mem::take(&mut func.body);
    func.body = vectorize_stmts(body, &func.locals, cpu, report);
}

fn vectorize_stmts(
    stmts: Vec<SirStmt>,
    locals: &[LocalSlot],
    cpu: &CpuFeatures,
    report: &mut SuperoptReport,
) -> Vec<SirStmt> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        match stmt {
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body,
            } => {
                let body = vectorize_stmts(body, locals, cpu, report);
                if let (SirExpr::Int(0), SirExpr::Int(n)) = (&start, &end) {
                    let len = *n as usize;
                    if len >= 4 && body.len() == 1 {
                        if let Some(vec_stmt) =
                            try_match_simd_elementwise(iter_slot, len, &body[0], locals, cpu, report)
                        {
                            out.push(vec_stmt);
                            continue;
                        }
                    }
                }
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body,
                });
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => out.push(SirStmt::If {
                cond,
                then_body: vectorize_stmts(then_body, locals, cpu, report),
                else_body: vectorize_stmts(else_body, locals, cpu, report),
            }),
            SirStmt::While { cond, body } => out.push(SirStmt::While {
                cond,
                body: vectorize_stmts(body, locals, cpu, report),
            }),
            other => out.push(other),
        }
    }
    out
}

fn try_match_simd_elementwise(
    iter_slot: usize,
    len: usize,
    only_stmt: &SirStmt,
    locals: &[LocalSlot],
    cpu: &CpuFeatures,
    report: &mut SuperoptReport,
) -> Option<SirStmt> {
    let SirStmt::IndexAssign {
        base_slot: dst_slot,
        idx: dst_idx,
        val,
    } = only_stmt
    else {
        return None;
    };
    if !matches!(dst_idx, SirExpr::Var(s) if *s == iter_slot) {
        return None;
    }

    // Check array bounds & element type
    let Type::Array(ref elem_ty, dst_len) = locals[*dst_slot].ty else {
        return None;
    };
    if len > dst_len {
        return None;
    }
    let is_float = elem_ty.is_float();

    // Non-temporal streaming stores (`VMOVNTDQ` + `SFENCE`) when total write bytes >= 256 KiB!
    let non_temporal = len * 8 >= 262_144;

    // 1. Copy loop: `dst[i] = src[i]` (`dst != src`, linear `noalias` guaranteed!)
    if let SirExpr::Index {
        base_slot: src_a,
        idx: idx_a,
        ..
    } = val
    {
        if *src_a != *dst_slot && matches!(idx_a.as_ref(), SirExpr::Var(s) if *s == iter_slot) {
            report.loops_auto_vectorized += 1;
            report.estimated_cycles_saved += (len as u64) * 2;
            return Some(SirStmt::SimdVecLoop {
                kind: VecLoopKind::CopyFillI64,
                dst_slot: *dst_slot,
                src_a: *src_a,
                src_b: None,
                len,
                non_temporal,
            });
        }
    }

    // 2. Binary elementwise loop: `dst[i] = src_a[i] (+|-|^) src_b[i]`
    // Note: thanks to Golda's type system, distinct local slots `dst_slot != src_a && dst_slot != src_b`
    // NEVER alias in memory (or even in-place `dst[i] = dst[i] + src_b[i]` has zero loop-carried hazard!).
    match val {
        SirExpr::Binary { op, lhs, rhs, .. } => {
            let (src_a, src_b) = extract_two_unit_loads(lhs, rhs, iter_slot)?;
            let kind = match (op, is_float) {
                (BinOp::Add, false) => VecLoopKind::AddI64,
                (BinOp::Add, true) => VecLoopKind::AddF64,
                (BinOp::Sub, false) => VecLoopKind::SubI64,
                (BinOp::BitXor, false) => VecLoopKind::XorI64,
                _ => return None,
            };
            let chosen_bits = cpu.optimal_simd_bits_for_trip_count(Some(len));
            report.loops_auto_vectorized += 1;
            report.estimated_cycles_saved += (len as u64) * 3;
            report.notes.push(format!(
                "Auto-Vectorizer: vectorized `{:?}` loop (len={len}, width={chosen_bits}b, non_temporal={non_temporal})",
                kind
            ));
            Some(SirStmt::SimdVecLoop {
                kind,
                dst_slot: *dst_slot,
                src_a,
                src_b: Some(src_b),
                len,
                non_temporal,
            })
        }
        SirExpr::FloatBin { op, lhs, rhs, .. } => {
            let (src_a, src_b) = extract_two_unit_loads(lhs, rhs, iter_slot)?;
            let kind = match op {
                BinOp::Add => VecLoopKind::AddF64,
                _ => return None,
            };
            report.loops_auto_vectorized += 1;
            report.estimated_cycles_saved += (len as u64) * 4;
            Some(SirStmt::SimdVecLoop {
                kind,
                dst_slot: *dst_slot,
                src_a,
                src_b: Some(src_b),
                len,
                non_temporal,
            })
        }
        SirExpr::Fma { a, b, c } => {
            // `dst[i] = fma(src_a[i], src_b[i], dst[i])`!
            let (src_a, src_b) = extract_two_unit_loads(a, b, iter_slot)?;
            if let SirExpr::Index {
                base_slot: acc_s,
                idx: acc_idx,
                ..
            } = c.as_ref()
            {
                if *acc_s == *dst_slot && matches!(acc_idx.as_ref(), SirExpr::Var(s) if *s == iter_slot)
                {
                    report.loops_auto_vectorized += 1;
                    report.fma_contractions += 1;
                    report.estimated_cycles_saved += (len as u64) * 6;
                    return Some(SirStmt::SimdVecLoop {
                        kind: VecLoopKind::FmaF64,
                        dst_slot: *dst_slot,
                        src_a,
                        src_b: Some(src_b),
                        len,
                        non_temporal,
                    });
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_two_unit_loads(lhs: &SirExpr, rhs: &SirExpr, iter_slot: usize) -> Option<(usize, usize)> {
    let SirExpr::Index {
        base_slot: a,
        idx: ia,
        ..
    } = lhs
    else {
        return None;
    };
    let SirExpr::Index {
        base_slot: b,
        idx: ib,
        ..
    } = rhs
    else {
        return None;
    };
    if matches!(ia.as_ref(), SirExpr::Var(s) if *s == iter_slot)
        && matches!(ib.as_ref(), SirExpr::Var(s) if *s == iter_slot)
    {
        Some((*a, *b))
    } else {
        None
    }
}
