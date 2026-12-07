use crate::ast::{
    BinOp, Interval, LocalSlot, SirExpr, SirFunc, SirStmt, SuperoptReport, Type, VecLoopKind,
};
use crate::cpu::CpuFeatures;
use crate::stdlib::StdFn;

/// General Auto-Vectorizer + Dynamic `0..n` + Scalar Broadcast + Non-Temporal Store Selector (`src/vectorizer.rs`).
///
/// Transforms hot `ForRange` array loops into `SirStmt::SimdVecLoop` with:
/// - Static `0..N` elementwise `dst[i] = a[i] (+ | - | ^) b[i]` (`i64` and `float`/`f64`),
/// - Dynamic `0..n` runtime-trip-count elementwise `dst[i] = a[i] + b[i]` (`DynAddI64`, `DynAddF64`) with AVX2 + scalar cleanup tail,
/// - Scalar-broadcast affine `dst[i] = a[i] * K + B` (`ScaleBiasI64`, `ScaleBiasF64`) including SSA `Lea` forms,
/// - FMA elementwise `dst[i] = a[i] * b[i] + dst[i]` (`FmaF64`),
/// - Array copy `dst[i] = a[i]` (`CopyFillI64`),
/// - **Non-Temporal Streaming Stores (`VMOVNTDQ` + `SFENCE`)** when footprint `len * 8 >= 262_144` bytes (256 KiB),
/// - **Microarchitectural ZMM Downclock Avoidance** (`prefer_256bit_over_zmm`).
pub fn run_auto_vectorizer(func: &mut SirFunc, cpu: &CpuFeatures, report: &mut SuperoptReport) {
    let body = std::mem::take(&mut func.body);
    func.body = vectorize_stmts(body, &mut func.locals, cpu, report);
}

fn vectorize_stmts(
    stmts: Vec<SirStmt>,
    locals: &mut Vec<LocalSlot>,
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
                is_parallel,
            } => {
                let body = vectorize_stmts(body, locals, cpu, report);
                let fused_single = fuse_loop_let_into_single_stmt(&body, iter_slot);
                let single_ref: Option<&SirStmt> = if body.len() == 1 {
                    Some(&body[0])
                } else {
                    fused_single.as_ref()
                };
                if let (SirExpr::Int(0), SirExpr::Int(n)) = (&start, &end) {
                    if *n >= 4 {
                        if let Some(only_st) = single_ref {
                            let len = *n as usize;
                            if let Some(vec_stmt) =
                                try_match_simd_elementwise(iter_slot, len, only_st, locals, cpu, report)
                            {
                                out.push(vec_stmt);
                                continue;
                            }
                            if let Some(red_stmt) =
                                try_match_static_array_affine_reduction(iter_slot, len, only_st, locals, report)
                            {
                                out.push(red_stmt);
                                continue;
                            }
                        }
                    }
                } else if matches!(&start, SirExpr::Int(0)) {
                    if let Some(only_st) = single_ref {
                        if let Some(red_stmt) =
                            try_match_slice_affine_reduction(iter_slot, &end, only_st, locals, report)
                        {
                            out.push(red_stmt);
                            continue;
                        }
                        if let SirExpr::Var(len_slot) = &end {
                            if *len_slot != iter_slot {
                                if let Some(vec_stmt) =
                                    try_match_dynamic_simd(iter_slot, *len_slot, only_st, locals, report)
                                {
                                    out.push(vec_stmt);
                                    continue;
                                }
                            }
                        } else {
                            let tmp_slot = locals.len();
                            if let Some(vec_stmt) =
                                try_match_dynamic_simd(iter_slot, tmp_slot, only_st, locals, report)
                            {
                                locals.push(LocalSlot {
                                    name: format!("__vec_dyn_len_{tmp_slot}"),
                                    ty: Type::int(),
                                    qword_count: 1,
                                });
                                out.push(SirStmt::Let {
                                    slot: tmp_slot,
                                    init: end,
                                });
                                out.push(vec_stmt);
                                continue;
                            }
                        }
                    }
                }
                out.push(SirStmt::ForRange {
                    iter_slot,
                    start,
                    end,
                    body,
                    is_parallel,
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

fn is_qword_simd_elem(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Int(_) | Type::BitInt { bits: 64, .. } | Type::Float(_)
    )
}

fn check_qword_array_slot(locals: &[LocalSlot], slot: usize, min_len: usize, want_float: bool) -> bool {
    let Some(loc) = locals.get(slot) else {
        return false;
    };
    let Type::Array(ref elem_ty, arr_len) = loc.ty else {
        return false;
    };
    arr_len >= min_len && is_qword_simd_elem(elem_ty) && elem_ty.is_float() == want_float
}

fn try_match_dynamic_simd(
    iter_slot: usize,
    len_slot: usize,
    only_stmt: &SirStmt,
    locals: &[LocalSlot],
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
    if *dst_slot == len_slot || !matches!(dst_idx, SirExpr::Var(s) if *s == iter_slot) {
        return None;
    }
    let Type::Array(ref elem_ty, dst_len) = locals.get(*dst_slot)?.ty else {
        return None;
    };
    if dst_len < 4 || !is_qword_simd_elem(elem_ty) {
        return None;
    }
    let is_float = elem_ty.is_float();
    if !is_float {
        if let Some((src_a, mul_k, add_b)) = extract_affine_i64(val, iter_slot) {
            if check_qword_array_slot(locals, src_a, dst_len, false) {
                report.loops_auto_vectorized += 1;
                report.estimated_cycles_saved += (dst_len as u64) * 2;
                return Some(SirStmt::SimdVecLoop {
                    kind: VecLoopKind::ScaleBiasI64 {
                        mul_k,
                        add_b,
                        dyn_len_slot: Some(len_slot),
                    },
                    dst_slot: *dst_slot,
                    src_a,
                    src_b: None,
                    len: dst_len,
                    non_temporal: false,
                });
            }
        }
    } else if let Some((src_a, mul_bits, add_bits)) = extract_affine_f64(val, iter_slot) {
        if check_qword_array_slot(locals, src_a, dst_len, true) {
            report.loops_auto_vectorized += 1;
            report.estimated_cycles_saved += (dst_len as u64) * 3;
            return Some(SirStmt::SimdVecLoop {
                kind: VecLoopKind::ScaleBiasF64 {
                    mul_bits,
                    add_bits,
                    dyn_len_slot: Some(len_slot),
                },
                dst_slot: *dst_slot,
                src_a,
                src_b: None,
                len: dst_len,
                non_temporal: false,
            });
        }
    }
    match val {
        SirExpr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        }
        | SirExpr::Lea {
            base: Some(lhs),
            index: rhs,
            scale: 1,
            disp: 0,
        } if !is_float => {
            let (src_a, src_b) = extract_two_unit_loads(lhs, rhs, iter_slot)?;
            if !check_qword_array_slot(locals, src_a, dst_len, false)
                || !check_qword_array_slot(locals, src_b, dst_len, false)
            {
                return None;
            }
            report.loops_auto_vectorized += 1;
            report.estimated_cycles_saved += (dst_len as u64) * 2;
            report.notes.push(format!(
                "Auto-Vectorizer: vectorized dynamic `0..n` `DynAddI64` loop (cap={dst_len})"
            ));
            Some(SirStmt::SimdVecLoop {
                kind: VecLoopKind::DynAddI64 { len_slot },
                dst_slot: *dst_slot,
                src_a,
                src_b: Some(src_b),
                len: dst_len,
                non_temporal: false,
            })
        }
        SirExpr::FloatBin {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } if is_float => {
            let (src_a, src_b) = extract_two_unit_loads(lhs, rhs, iter_slot)?;
            if !check_qword_array_slot(locals, src_a, dst_len, true)
                || !check_qword_array_slot(locals, src_b, dst_len, true)
            {
                return None;
            }
            report.loops_auto_vectorized += 1;
            report.estimated_cycles_saved += (dst_len as u64) * 3;
            Some(SirStmt::SimdVecLoop {
                kind: VecLoopKind::DynAddF64 { len_slot },
                dst_slot: *dst_slot,
                src_a,
                src_b: Some(src_b),
                len: dst_len,
                non_temporal: false,
            })
        }
        _ => None,
    }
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

    // Check array bounds & ensure 64-bit (`i64`/`u64`/`float`) element layout
    let Type::Array(ref elem_ty, dst_len) = locals.get(*dst_slot)?.ty else {
        return None;
    };
    if len > dst_len || !is_qword_simd_elem(elem_ty) {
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
        if *src_a != *dst_slot
            && matches!(idx_a.as_ref(), SirExpr::Var(s) if *s == iter_slot)
            && check_qword_array_slot(locals, *src_a, len, is_float)
        {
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

    // 2. Scalar-broadcast affine loop: `dst[i] = src_a[i] * K + B` (`i64` or `f64`)
    if !is_float {
        if let Some((src_a, mul_k, add_b)) = extract_affine_i64(val, iter_slot) {
            if check_qword_array_slot(locals, src_a, len, false) {
                report.loops_auto_vectorized += 1;
                report.estimated_cycles_saved += (len as u64) * 3;
                report.notes.push(format!(
                    "Auto-Vectorizer: vectorized scalar-broadcast `ScaleBiasI64` (`* {mul_k} + {add_b}`, len={len})"
                ));
                return Some(SirStmt::SimdVecLoop {
                    kind: VecLoopKind::ScaleBiasI64 {
                        mul_k,
                        add_b,
                        dyn_len_slot: None,
                    },
                    dst_slot: *dst_slot,
                    src_a,
                    src_b: None,
                    len,
                    non_temporal,
                });
            }
        }
    } else if let Some((src_a, mul_bits, add_bits)) = extract_affine_f64(val, iter_slot) {
        if check_qword_array_slot(locals, src_a, len, true) {
            report.loops_auto_vectorized += 1;
            report.estimated_cycles_saved += (len as u64) * 4;
            report.notes.push(format!(
                "Auto-Vectorizer: vectorized scalar-broadcast `ScaleBiasF64` (len={len})"
            ));
            return Some(SirStmt::SimdVecLoop {
                kind: VecLoopKind::ScaleBiasF64 {
                    mul_bits,
                    add_bits,
                    dyn_len_slot: None,
                },
                dst_slot: *dst_slot,
                src_a,
                src_b: None,
                len,
                non_temporal,
            });
        }
    }

    // 3. Binary elementwise loop: `dst[i] = src_a[i] (+|-|^) src_b[i]` (including E-Graph `Lea` `a[i] + b[i]`!)
    if !is_float {
        if let SirExpr::Lea {
            base: Some(lhs),
            index: rhs,
            scale: 1,
            disp: 0,
        } = val
        {
            if let Some((src_a, src_b)) = extract_two_unit_loads(lhs, rhs, iter_slot) {
                if check_qword_array_slot(locals, src_a, len, false)
                    && check_qword_array_slot(locals, src_b, len, false)
                {
                    let chosen_bits = cpu.optimal_simd_bits_for_trip_count(Some(len));
                    report.loops_auto_vectorized += 1;
                    report.estimated_cycles_saved += (len as u64) * 3;
                    report.notes.push(format!(
                        "Auto-Vectorizer: vectorized `AddI64` loop (len={len}, width={chosen_bits}b, non_temporal={non_temporal})"
                    ));
                    return Some(SirStmt::SimdVecLoop {
                        kind: VecLoopKind::AddI64,
                        dst_slot: *dst_slot,
                        src_a,
                        src_b: Some(src_b),
                        len,
                        non_temporal,
                    });
                }
            }
        }
    }
    match val {
        SirExpr::Binary { op, lhs, rhs, .. } => {
            let (src_a, src_b) = extract_two_unit_loads(lhs, rhs, iter_slot)?;
            if !check_qword_array_slot(locals, src_a, len, is_float)
                || !check_qword_array_slot(locals, src_b, len, is_float)
            {
                return None;
            }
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
            if !check_qword_array_slot(locals, src_a, len, true)
                || !check_qword_array_slot(locals, src_b, len, true)
            {
                return None;
            }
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
            if !check_qword_array_slot(locals, src_a, len, true)
                || !check_qword_array_slot(locals, src_b, len, true)
            {
                return None;
            }
            if let SirExpr::Index {
                base_slot: acc_s,
                idx: acc_idx,
                ..
            } = c.as_ref()
            {
                if *acc_s == *dst_slot
                    && matches!(acc_idx.as_ref(), SirExpr::Var(s) if *s == iter_slot)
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

fn extract_unit_load(e: &SirExpr, iter_slot: usize) -> Option<usize> {
    if let SirExpr::Index { base_slot, idx, .. } = e {
        if matches!(idx.as_ref(), SirExpr::Var(s) if *s == iter_slot) {
            return Some(*base_slot);
        }
    }
    None
}

fn extract_affine_i64(e: &SirExpr, iter_slot: usize) -> Option<(usize, i64, i64)> {
    match e {
        SirExpr::Lea {
            base: None,
            index,
            scale,
            disp,
        } => {
            let s = extract_unit_load(index, iter_slot)?;
            Some((s, i64::from(*scale), i64::from(*disp)))
        }
        SirExpr::Lea {
            base: Some(b),
            index,
            scale,
            disp,
        } => {
            let s1 = extract_unit_load(b, iter_slot)?;
            let s2 = extract_unit_load(index, iter_slot)?;
            if s1 == s2 {
                Some((s1, 1 + i64::from(*scale), i64::from(*disp)))
            } else {
                None
            }
        }
        SirExpr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(c) = rhs.as_ref() {
                if let Some(s) = extract_unit_load(lhs, iter_slot) {
                    return Some((s, 1, *c));
                }
                if let Some((s, k, b0)) = extract_affine_i64(lhs, iter_slot) {
                    return Some((s, k, b0.wrapping_add(*c)));
                }
            }
            if let SirExpr::Int(c) = lhs.as_ref() {
                if let Some(s) = extract_unit_load(rhs, iter_slot) {
                    return Some((s, 1, *c));
                }
                if let Some((s, k, b0)) = extract_affine_i64(rhs, iter_slot) {
                    return Some((s, k, b0.wrapping_add(*c)));
                }
            }
            None
        }
        SirExpr::Binary {
            op: BinOp::Sub,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(c) = rhs.as_ref() {
                if let Some(s) = extract_unit_load(lhs, iter_slot) {
                    return Some((s, 1, c.wrapping_neg()));
                }
                if let Some((s, k, b0)) = extract_affine_i64(lhs, iter_slot) {
                    return Some((s, k, b0.wrapping_sub(*c)));
                }
            }
            None
        }
        SirExpr::Binary {
            op: BinOp::Mul,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(k) = rhs.as_ref() {
                if let Some(s) = extract_unit_load(lhs, iter_slot) {
                    return Some((s, *k, 0));
                }
            }
            if let SirExpr::Int(k) = lhs.as_ref() {
                if let Some(s) = extract_unit_load(rhs, iter_slot) {
                    return Some((s, *k, 0));
                }
            }
            None
        }
        SirExpr::Binary {
            op: BinOp::Shl,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(sh) = rhs.as_ref() {
                if (0..63).contains(sh) {
                    if let Some(s) = extract_unit_load(lhs, iter_slot) {
                        return Some((s, 1i64 << *sh, 0));
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_affine_f64(e: &SirExpr, iter_slot: usize) -> Option<(usize, u64, u64)> {
    match e {
        SirExpr::Fma { a, b, c } => {
            if let (Some(s), SirExpr::FloatBits(mb), SirExpr::FloatBits(ab)) =
                (extract_unit_load(a, iter_slot), b.as_ref(), c.as_ref())
            {
                return Some((s, *mb, *ab));
            }
            if let (SirExpr::FloatBits(mb), Some(s), SirExpr::FloatBits(ab)) =
                (a.as_ref(), extract_unit_load(b, iter_slot), c.as_ref())
            {
                return Some((s, *mb, *ab));
            }
            None
        }
        SirExpr::FloatBin {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::FloatBits(ab) = rhs.as_ref() {
                if let Some(s) = extract_unit_load(lhs, iter_slot) {
                    return Some((s, 1.0f64.to_bits(), *ab));
                }
                if let Some((s, mb, ab0)) = extract_affine_f64(lhs, iter_slot) {
                    if ab0 == 0.0f64.to_bits() {
                        return Some((s, mb, *ab));
                    }
                }
            }
            if let SirExpr::FloatBits(ab) = lhs.as_ref() {
                if let Some(s) = extract_unit_load(rhs, iter_slot) {
                    return Some((s, 1.0f64.to_bits(), *ab));
                }
            }
            None
        }
        SirExpr::FloatBin {
            op: BinOp::Mul,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::FloatBits(mb) = rhs.as_ref() {
                if let Some(s) = extract_unit_load(lhs, iter_slot) {
                    return Some((s, *mb, 0.0f64.to_bits()));
                }
            }
            if let SirExpr::FloatBits(mb) = lhs.as_ref() {
                if let Some(s) = extract_unit_load(rhs, iter_slot) {
                    return Some((s, *mb, 0.0f64.to_bits()));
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

fn bin_i64(op: BinOp, lhs: SirExpr, rhs: SirExpr) -> SirExpr {
    SirExpr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        lhs_iv: Interval::full_i64(),
        rhs_iv: Interval::full_i64(),
    }
}

fn extract_slice_unit_load_i64(e: &SirExpr, iter_slot: usize) -> Option<usize> {
    if let SirExpr::StdCall {
        func:
            StdFn::SliceGet {
                elem_size: 8,
                is_f32: false,
                ..
            },
        args,
    } = e
    {
        if args.len() == 2 {
            if let (SirExpr::Var(slice_slot), SirExpr::Var(ix)) = (&args[0], &args[1]) {
                if *ix == iter_slot {
                    return Some(*slice_slot);
                }
            }
        }
    }
    None
}

fn extract_affine_slice_i64(e: &SirExpr, iter_slot: usize) -> Option<(usize, i64, i64)> {
    if let Some(s) = extract_slice_unit_load_i64(e, iter_slot) {
        return Some((s, 1, 0));
    }
    match e {
        SirExpr::Lea {
            base: None,
            index,
            scale,
            disp,
        } => {
            let s = extract_slice_unit_load_i64(index, iter_slot)?;
            Some((s, i64::from(*scale), i64::from(*disp)))
        }
        SirExpr::Lea {
            base: Some(b),
            index,
            scale,
            disp,
        } => {
            let s1 = extract_slice_unit_load_i64(b, iter_slot)?;
            let s2 = extract_slice_unit_load_i64(index, iter_slot)?;
            if s1 == s2 {
                Some((s1, 1 + i64::from(*scale), i64::from(*disp)))
            } else {
                None
            }
        }
        SirExpr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(c) = rhs.as_ref() {
                let (s, k, b0) = extract_affine_slice_i64(lhs, iter_slot)?;
                return Some((s, k, b0.wrapping_add(*c)));
            }
            if let SirExpr::Int(c) = lhs.as_ref() {
                let (s, k, b0) = extract_affine_slice_i64(rhs, iter_slot)?;
                return Some((s, k, b0.wrapping_add(*c)));
            }
            None
        }
        SirExpr::Binary {
            op: BinOp::Sub,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(c) = rhs.as_ref() {
                let (s, k, b0) = extract_affine_slice_i64(lhs, iter_slot)?;
                return Some((s, k, b0.wrapping_sub(*c)));
            }
            None
        }
        SirExpr::Binary {
            op: BinOp::Mul,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(k) = rhs.as_ref() {
                let s = extract_slice_unit_load_i64(lhs, iter_slot)?;
                return Some((s, *k, 0));
            }
            if let SirExpr::Int(k) = lhs.as_ref() {
                let s = extract_slice_unit_load_i64(rhs, iter_slot)?;
                return Some((s, *k, 0));
            }
            None
        }
        SirExpr::Binary {
            op: BinOp::Shl,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(sh) = rhs.as_ref() {
                if (0..63).contains(sh) {
                    let s = extract_slice_unit_load_i64(lhs, iter_slot)?;
                    return Some((s, 1i64 << *sh, 0));
                }
            }
            None
        }
        _ => None,
    }
}

fn extract_acc_delta_term<F>(
    e: &SirExpr,
    acc_slot: usize,
    iter_slot: usize,
    term_extractor: &F,
) -> Option<(usize, i64, i64)>
where
    F: Fn(&SirExpr, usize) -> Option<(usize, i64, i64)>,
{
    match e {
        SirExpr::Lea {
            base: Some(b),
            index,
            scale,
            disp,
        } if matches!(b.as_ref(), SirExpr::Var(s) if *s == acc_slot) => {
            let (src_slot, k0, b0) = term_extractor(index, iter_slot)?;
            let scale_i64 = i64::from(*scale);
            Some((
                src_slot,
                k0.wrapping_mul(scale_i64),
                b0.wrapping_mul(scale_i64).wrapping_add(i64::from(*disp)),
            ))
        }
        SirExpr::Binary {
            op: BinOp::Add,
            lhs,
            rhs,
            ..
        } => {
            if matches!(lhs.as_ref(), SirExpr::Var(s) if *s == acc_slot) {
                return term_extractor(rhs, iter_slot);
            }
            if matches!(rhs.as_ref(), SirExpr::Var(s) if *s == acc_slot) {
                return term_extractor(lhs, iter_slot);
            }
            if let SirExpr::Int(c) = rhs.as_ref() {
                let (src_slot, k, b0) =
                    extract_acc_delta_term(lhs, acc_slot, iter_slot, term_extractor)?;
                return Some((src_slot, k, b0.wrapping_add(*c)));
            }
            if let SirExpr::Int(c) = lhs.as_ref() {
                let (src_slot, k, b0) =
                    extract_acc_delta_term(rhs, acc_slot, iter_slot, term_extractor)?;
                return Some((src_slot, k, b0.wrapping_add(*c)));
            }
            None
        }
        SirExpr::Binary {
            op: BinOp::Sub,
            lhs,
            rhs,
            ..
        } => {
            if let SirExpr::Int(c) = rhs.as_ref() {
                let (src_slot, k, b0) =
                    extract_acc_delta_term(lhs, acc_slot, iter_slot, term_extractor)?;
                return Some((src_slot, k, b0.wrapping_sub(*c)));
            }
            None
        }
        _ => None,
    }
}

fn try_match_static_array_affine_reduction(
    iter_slot: usize,
    len: usize,
    only_stmt: &SirStmt,
    locals: &[LocalSlot],
    report: &mut SuperoptReport,
) -> Option<SirStmt> {
    let SirStmt::Assign { slot: acc_slot, val } = only_stmt else {
        return None;
    };
    if *acc_slot == iter_slot {
        return None;
    }
    let acc_ty = &locals.get(*acc_slot)?.ty;
    if !matches!(acc_ty, Type::Int(_) | Type::BitInt { bits: 64, .. }) {
        return None;
    }
    let array_term = |expr: &SirExpr, it: usize| -> Option<(usize, i64, i64)> {
        if let Some(s) = extract_unit_load(expr, it) {
            Some((s, 1, 0))
        } else {
            extract_affine_i64(expr, it)
        }
    };
    let (arr_slot, mul_k, add_b) = extract_acc_delta_term(val, *acc_slot, iter_slot, &array_term)?;
    if arr_slot == *acc_slot {
        return None;
    }
    let Type::Array(ref elem_ty, arr_len) = locals.get(arr_slot)?.ty else {
        return None;
    };
    if arr_len != len || !matches!(elem_ty.as_ref(), Type::Int(_) | Type::BitInt { bits: 64, .. }) {
        return None;
    }

    let raw_sum = SirExpr::StdCall {
        func: StdFn::ArraySum,
        args: vec![SirExpr::Var(arr_slot)],
    };
    let scaled = if mul_k == 1 {
        raw_sum
    } else {
        bin_i64(BinOp::Mul, raw_sum, SirExpr::Int(mul_k))
    };
    let biased = if add_b == 0 {
        scaled
    } else {
        bin_i64(
            BinOp::Add,
            scaled,
            SirExpr::Int((len as i64).wrapping_mul(add_b)),
        )
    };
    report.loops_auto_vectorized += 1;
    report.estimated_cycles_saved += (len as u64) * 3;
    Some(SirStmt::Assign {
        slot: *acc_slot,
        val: bin_i64(BinOp::Add, SirExpr::Var(*acc_slot), biased),
    })
}

fn try_match_slice_affine_reduction(
    iter_slot: usize,
    end: &SirExpr,
    only_stmt: &SirStmt,
    locals: &[LocalSlot],
    report: &mut SuperoptReport,
) -> Option<SirStmt> {
    let SirExpr::StdCall {
        func: StdFn::SliceLen,
        args: len_args,
    } = end
    else {
        return None;
    };
    let [SirExpr::Var(len_slice_slot)] = len_args.as_slice() else {
        return None;
    };
    let SirStmt::Assign { slot: acc_slot, val } = only_stmt else {
        return None;
    };
    if *acc_slot == iter_slot || *acc_slot == *len_slice_slot {
        return None;
    }
    let acc_ty = &locals.get(*acc_slot)?.ty;
    if !matches!(acc_ty, Type::Int(_) | Type::BitInt { bits: 64, .. }) {
        return None;
    }
    let (slice_slot, mul_k, add_b) =
        extract_acc_delta_term(val, *acc_slot, iter_slot, &extract_affine_slice_i64)?;
    if slice_slot != *len_slice_slot {
        return None;
    }
    let Type::Slice { ref elem, .. } = locals.get(slice_slot)?.ty else {
        return None;
    };
    if !matches!(elem.as_ref(), Type::Int(_) | Type::BitInt { bits: 64, .. }) {
        return None;
    }

    let raw_sum = SirExpr::StdCall {
        func: StdFn::SliceSum {
            elem_size: 8,
            signed: true,
            bits: 64,
        },
        args: vec![SirExpr::Var(slice_slot)],
    };
    let scaled = if mul_k == 1 {
        raw_sum
    } else {
        bin_i64(BinOp::Mul, raw_sum, SirExpr::Int(mul_k))
    };
    let biased = if add_b == 0 {
        scaled
    } else {
        let len_expr = SirExpr::StdCall {
            func: StdFn::SliceLen,
            args: vec![SirExpr::Var(slice_slot)],
        };
        bin_i64(
            BinOp::Add,
            scaled,
            bin_i64(BinOp::Mul, len_expr, SirExpr::Int(add_b)),
        )
    };
    report.loops_auto_vectorized += 1;
    report.estimated_cycles_saved += 128;
    report.notes.push(format!(
        "Auto-Vectorizer: factored affine slice reduction (`*{mul_k} + {add_b}`) into 256-bit AVX2 `SliceSum`"
    ));
    Some(SirStmt::Assign {
        slot: *acc_slot,
        val: bin_i64(BinOp::Add, SirExpr::Var(*acc_slot), biased),
    })
}

fn subst_single_slot_in_expr(e: &SirExpr, target: usize, repl: &SirExpr) -> SirExpr {
    match e {
        SirExpr::Var(s) if *s == target => repl.clone(),
        SirExpr::Unary { op, expr: a } => SirExpr::Unary {
            op: *op,
            expr: Box::new(subst_single_slot_in_expr(a, target, repl)),
        },
        SirExpr::Binary {
            op,
            lhs,
            rhs,
            lhs_iv,
            rhs_iv,
        } => SirExpr::Binary {
            op: *op,
            lhs: Box::new(subst_single_slot_in_expr(lhs, target, repl)),
            rhs: Box::new(subst_single_slot_in_expr(rhs, target, repl)),
            lhs_iv: *lhs_iv,
            rhs_iv: *rhs_iv,
        },
        SirExpr::FloatBin {
            op,
            lhs,
            rhs,
            fast_math,
        } => SirExpr::FloatBin {
            op: *op,
            lhs: Box::new(subst_single_slot_in_expr(lhs, target, repl)),
            rhs: Box::new(subst_single_slot_in_expr(rhs, target, repl)),
            fast_math: *fast_math,
        },
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => SirExpr::Lea {
            base: base
                .as_ref()
                .map(|b| Box::new(subst_single_slot_in_expr(b, target, repl))),
            index: Box::new(subst_single_slot_in_expr(index, target, repl)),
            scale: *scale,
            disp: *disp,
        },
        other => other.clone(),
    }
}

/// Fuses chains of loop-local `Let` bindings (`let tmp = data[i]; acc = acc + tmp * 4 + 9`)
/// produced by inlining Futamura-specialized callees into a single `Assign` / `IndexAssign`!
fn fuse_loop_let_into_single_stmt(body: &[SirStmt], iter_slot: usize) -> Option<SirStmt> {
    if !(2..=6).contains(&body.len()) {
        return None;
    }
    let last = body.len() - 1;
    let mut cur = body[last].clone();
    for st in body[..last].iter().rev() {
        let SirStmt::Let { slot, init } = st else {
            return None;
        };
        if *slot == iter_slot {
            return None;
        }
        cur = match cur {
            SirStmt::Assign { slot: aslot, val } if aslot != *slot => SirStmt::Assign {
                slot: aslot,
                val: subst_single_slot_in_expr(&val, *slot, init),
            },
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } if base_slot != *slot => SirStmt::IndexAssign {
                base_slot,
                idx: subst_single_slot_in_expr(&idx, *slot, init),
                val: subst_single_slot_in_expr(&val, *slot, init),
            },
            _ => return None,
        };
    }
    Some(cur)
}
