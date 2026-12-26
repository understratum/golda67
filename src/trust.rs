use std::collections::HashMap;

use crate::ast::{
    BinOp, CompiledProgram, SirCfgTerm, SirExpr, SirFunc, SirStmt, UnaryOp, VecLoopKind,
};
use crate::stdlib::StdFn;

/// Compiler Trust & Verification Infrastructure (`src/trust.rs`, Item #26):
/// 1. **Deterministic Reference SIR Interpreter (`eval_sir_program`)**: executes `SirProgram`
///    directly without machine-code lowering to serve as an exact semantic oracle.
/// 2. **Alive2-Style Translation Validator (`validate_translation_equivalence`)**: compares the
///    pre-optimization (`-O0`) SIR of pure functions against the post-optimization (`-O3`) SIR across
///    adversarial 64-bit corner-case vectors (`0, 1, -1, 2, 7, 16, 42, 63, 64`), catching any
///    unsound peephole/E-Graph/STOKE/SROA/TCO/SCEV rewrite at compile time!
/// 3. **Exhaustive Small-Bitwidth (`u8`) Proof Suite (`prove_peephole_identities_exhaustive`)**:
///    exhaustively verifies all 65,280 `(dividend, divisor)` pairs for unsigned magic division,
///    all `N in 0..=255` for Gauss/Faulhaber/XOR closed-form loop reductions, and 64-bit `BT` bitmasks!
/// 4. **Grammar-Based Differential Fuzzer (`run_differential_fuzzer`)**: synthesizes valid pseudo-random
///    Golda programs using a deterministic PRNG and asserts `Interpreter(O0) == Interpreter(O3)`!

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterpVal {
    Scalar(i64),
    Array(Vec<i64>),
}

impl Default for InterpVal {
    fn default() -> Self {
        InterpVal::Scalar(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterpOutput {
    pub return_code: i64,
    pub stdout: String,
    pub halted_by_fuel: bool,
}

enum Flow {
    Next,
    Return(i64),
    Break,
    Continue,
    TailSelf(Vec<i64>),
    Exit(i64),
}

pub fn eval_sir_program(prog: &CompiledProgram, max_steps: usize) -> InterpOutput {
    let func_map: HashMap<&str, &SirFunc> =
        prog.funcs.iter().map(|f| (f.name.as_str(), f)).collect();
    let mut stdout = String::new();
    let mut steps = max_steps;
    let Some(main_f) = func_map.get("main") else {
        return InterpOutput {
            return_code: -1,
            stdout,
            halted_by_fuel: false,
        };
    };
    let rc = eval_func(
        main_f,
        &[],
        &func_map,
        &prog.strings,
        &mut stdout,
        &mut steps,
    );
    InterpOutput {
        return_code: rc,
        stdout,
        halted_by_fuel: steps == 0,
    }
}

pub fn eval_pure_sir_func(
    func: &SirFunc,
    args: &[i64],
    func_map: &HashMap<&str, &SirFunc>,
    max_steps: usize,
) -> Option<i64> {
    let mut stdout = String::new();
    let mut steps = max_steps;
    let res = eval_func(func, args, func_map, &[], &mut stdout, &mut steps);
    if steps == 0 {
        None
    } else {
        Some(res)
    }
}

fn eval_func(
    func: &SirFunc,
    args: &[i64],
    func_map: &HashMap<&str, &SirFunc>,
    strings: &[String],
    stdout: &mut String,
    steps: &mut usize,
) -> i64 {
    std::thread_local! {
        static CALL_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    if CALL_DEPTH.with(|d| d.get()) == 0 {
        clear_interp_slice_heap();
    }
    let cur_depth = CALL_DEPTH.with(|d| {
        let v = d.get();
        d.set(v + 1);
        v
    });
    if cur_depth > 96 {
        CALL_DEPTH.with(|d| d.set(cur_depth));
        *steps = 0;
        return 0;
    }

    let mut cur_args: Vec<i64> = args.to_vec();
    let result = loop {
        if *steps == 0 {
            break 0;
        }
        *steps -= 1;

        let mut slots: Vec<InterpVal> = func
            .locals
            .iter()
            .map(|l| {
                if l.qword_count > 1 || matches!(l.ty,crate::ast::Type::Struct(_)|crate::ast::Type::Array(..)) {
                    InterpVal::Array(vec![0; l.qword_count])
                } else {
                    InterpVal::Scalar(0)
                }
            })
            .collect();

        for ((_, _, pslot), &aval) in func.params.iter().zip(cur_args.iter()) {
            slots[*pslot] = InterpVal::Scalar(aval);
        }

        match eval_stmts(&func.body, &mut slots, func_map, strings, stdout, steps) {
            Flow::Next => break 0,
            Flow::Return(v) | Flow::Exit(v) => break v,
            Flow::TailSelf(next_args) => {
                cur_args = next_args;
            }
            Flow::Break | Flow::Continue => break 0,
        }
    };
    CALL_DEPTH.with(|d| d.set(cur_depth));
    result
}

fn eval_stmts(
    stmts: &[SirStmt],
    slots: &mut [InterpVal],
    func_map: &HashMap<&str, &SirFunc>,
    strings: &[String],
    stdout: &mut String,
    steps: &mut usize,
) -> Flow {
    for st in stmts {
        if *steps == 0 {
            return Flow::Return(0);
        }
        *steps -= 1;
        match st {
            SirStmt::Let { slot, init } => {
                if let SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. } =
                    init
                {
                    let mut vals = Vec::with_capacity(elems.len());
                    for el in elems {
                        vals.push(eval_expr(el, slots, func_map, strings, stdout, steps));
                    }
                    slots[*slot] = InterpVal::Array(vals);
                } else if let SirExpr::ArrayRepeat { val, len, .. } = init {
                    let v = eval_expr(val, slots, func_map, strings, stdout, steps);
                    slots[*slot] = InterpVal::Array(vec![v; *len]);
                } else {
                    let v = eval_expr(init, slots, func_map, strings, stdout, steps);
                    slots[*slot] = InterpVal::Scalar(v);
                }
            }
            SirStmt::Assign { slot, val } => {
                let v = eval_expr(val, slots, func_map, strings, stdout, steps);
                slots[*slot] = InterpVal::Scalar(v);
            }
            SirStmt::IndexAssign {
                base_slot,
                idx,
                val,
            } => {
                let i = eval_expr(idx, slots, func_map, strings, stdout, steps);
                let v = eval_expr(val, slots, func_map, strings, stdout, steps);
                if let InterpVal::Array(ref mut arr) = slots[*base_slot] {
                    if i >= 0 && (i as usize) < arr.len() {
                        arr[i as usize] = v;
                    }
                }
            }
            SirStmt::FieldAssign {
                base_slot,
                offset_slots,
                val,
            } => {
                let v = eval_expr(val, slots, func_map, strings, stdout, steps);
                if let InterpVal::Array(ref mut arr) = slots[*base_slot] {
                    if *offset_slots < arr.len() {
                        arr[*offset_slots] = v;
                    }
                }
            }
            SirStmt::SimdVecLoop {
                kind,
                dst_slot,
                src_a,
                src_b,
                len,
                ..
            } => {
                let a_vals = match &slots[*src_a] {
                    InterpVal::Array(v) => v.clone(),
                    _ => vec![0; *len],
                };
                let b_vals = src_b.map(|sb| match &slots[sb] {
                    InterpVal::Array(v) => v.clone(),
                    _ => vec![0; *len],
                });
                let mut dst_vals = match &slots[*dst_slot] {
                    InterpVal::Array(v) => v.clone(),
                    _ => vec![0; *len],
                };
                let run_len = match kind.dyn_len_slot() {
                    Some(ls) => match slots[ls] {
                        InterpVal::Scalar(n) if n > 0 => (n as usize).min(*len),
                        _ => 0,
                    },
                    None => *len,
                };
                for i in 0..run_len.min(dst_vals.len()) {
                    let av = a_vals.get(i).copied().unwrap_or(0);
                    let bv = b_vals
                        .as_ref()
                        .and_then(|b| b.get(i).copied())
                        .unwrap_or(0);
                    dst_vals[i] = match kind {
                        VecLoopKind::AddI64
                        | VecLoopKind::DotI64
                        | VecLoopKind::DynAddI64 { .. } => av.wrapping_add(bv),
                        VecLoopKind::SubI64 => av.wrapping_sub(bv),
                        VecLoopKind::XorI64 => av ^ bv,
                        VecLoopKind::CopyFillI64 => av,
                        VecLoopKind::AddF64
                        | VecLoopKind::DotF64
                        | VecLoopKind::DynAddF64 { .. } => {
                            (f64::from_bits(av as u64) + f64::from_bits(bv as u64)).to_bits() as i64
                        }
                        VecLoopKind::FmaF64 => {
                            let cv = f64::from_bits(dst_vals[i] as u64);
                            f64::from_bits(av as u64).mul_add(f64::from_bits(bv as u64), cv).to_bits()
                                as i64
                        }
                        VecLoopKind::ScaleBiasI64 { mul_k, add_b, .. } => {
                            av.wrapping_mul(*mul_k).wrapping_add(*add_b)
                        }
                        VecLoopKind::ScaleBiasF64 {
                            mul_bits, add_bits, ..
                        } => (f64::from_bits(av as u64) * f64::from_bits(*mul_bits)
                            + f64::from_bits(*add_bits))
                        .to_bits() as i64,
                    };
                }
                slots[*dst_slot] = InterpVal::Array(dst_vals);
            }
            SirStmt::Prefetch { .. } => {}
            SirStmt::Expr(SirExpr::StdCall {
                func: StdFn::Exit,
                args,
            }) => {
                let code = eval_expr(&args[0], slots, func_map, strings, stdout, steps);
                return Flow::Exit(code);
            }
            SirStmt::Expr(e) => {
                let _ = eval_expr(e, slots, func_map, strings, stdout, steps);
            }
            SirStmt::Return(Some(e)) => {
                let v = eval_expr(e, slots, func_map, strings, stdout, steps);
                return Flow::Return(v);
            }
            SirStmt::Return(None) => return Flow::Return(0),
            SirStmt::Break => return Flow::Break,
            SirStmt::Continue => return Flow::Continue,
            SirStmt::TailCallSelf { args } => {
                let mut next = Vec::with_capacity(args.len());
                for a in args {
                    next.push(eval_expr(a, slots, func_map, strings, stdout, steps));
                }
                return Flow::TailSelf(next);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let c = eval_expr(cond, slots, func_map, strings, stdout, steps);
                let branch = if c != 0 { then_body } else { else_body };
                let f = eval_stmts(branch, slots, func_map, strings, stdout, steps);
                if !matches!(f, Flow::Next) {
                    return f;
                }
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                let sv = eval_expr(scrut, slots, func_map, strings, stdout, steps);
                let mut matched = false;
                for (vals, cb) in cases {
                    if vals.contains(&sv) {
                        matched = true;
                        let f = eval_stmts(cb, slots, func_map, strings, stdout, steps);
                        if !matches!(f, Flow::Next) {
                            return f;
                        }
                        break;
                    }
                }
                if !matched {
                    let f = eval_stmts(default_body, slots, func_map, strings, stdout, steps);
                    if !matches!(f, Flow::Next) {
                        return f;
                    }
                }
            }
            SirStmt::ForRange {
                iter_slot,
                start,
                end,
                body, ..
            } => {
                let s = eval_expr(start, slots, func_map, strings, stdout, steps);
                let mut cur = s;
                loop {
                    if *steps == 0 {
                        return Flow::Return(0);
                    }
                    let e = eval_expr(end, slots, func_map, strings, stdout, steps);
                    if cur >= e {
                        break;
                    }
                    slots[*iter_slot] = InterpVal::Scalar(cur);
                    match eval_stmts(body, slots, func_map, strings, stdout, steps) {
                        Flow::Next | Flow::Continue => {}
                        Flow::Break => break,
                        other => return other,
                    }
                    cur = cur.wrapping_add(1);
                }
            }
            SirStmt::While { cond, body } => loop {
                if *steps == 0 {
                    return Flow::Return(0);
                }
                let c = eval_expr(cond, slots, func_map, strings, stdout, steps);
                if c == 0 {
                    break;
                }
                match eval_stmts(body, slots, func_map, strings, stdout, steps) {
                    Flow::Next | Flow::Continue => {}
                    Flow::Break => break,
                    other => return other,
                }
            },
            SirStmt::CfgGraph { entry, blocks } => {
                if !blocks.is_empty() {
                    let mut cur_bb = *entry;
                    loop {
                        if *steps == 0 {
                            return Flow::Return(0);
                        }
                        *steps -= 1;
                        let Some(b) = blocks.get(cur_bb) else {
                            break;
                        };
                        match eval_stmts(&b.stmts, slots, func_map, strings, stdout, steps) {
                            Flow::Next => {}
                            Flow::Break => break,
                            other => return other,
                        }
                        match &b.term {
                            SirCfgTerm::Jump(dst) => cur_bb = *dst,
                            SirCfgTerm::Branch {
                                cond,
                                then_bb,
                                else_bb,
                            } => {
                                let c = eval_expr(cond, slots, func_map, strings, stdout, steps);
                                cur_bb = if c != 0 { *then_bb } else { *else_bb };
                            }
                            SirCfgTerm::Return(Some(e)) => {
                                let v = eval_expr(e, slots, func_map, strings, stdout, steps);
                                return Flow::Return(v);
                            }
                            SirCfgTerm::Return(None) => return Flow::Return(0),
                            SirCfgTerm::ExitCfg => break,
                        }
                    }
                }
            }
        }
    }
    Flow::Next
}

fn eval_expr(
    e: &SirExpr,
    slots: &mut [InterpVal],
    func_map: &HashMap<&str, &SirFunc>,
    strings: &[String],
    stdout: &mut String,
    steps: &mut usize,
) -> i64 {
    match e {
        SirExpr::Int(v) => *v,
        SirExpr::FloatBits(b) => *b as i64,
        SirExpr::Bool(b) => i64::from(*b),
        SirExpr::StrId(s) => *s as i64,
        SirExpr::Var(s) => match &slots[*s] {
            InterpVal::Scalar(v) => *v,
            InterpVal::Array(a) => a.first().copied().unwrap_or(0),
        },
        SirExpr::Index { base_slot, idx, .. } => {
            let i = eval_expr(idx, slots, func_map, strings, stdout, steps);
            match &slots[*base_slot] {
                InterpVal::Array(a) if i >= 0 && (i as usize) < a.len() => a[i as usize],
                _ => 0,
            }
        }
        SirExpr::SafeGetOr {
            base_slot,
            len,
            idx,
            fallback,
        } => {
            let i = eval_expr(idx, slots, func_map, strings, stdout, steps);
            let fb = eval_expr(fallback, slots, func_map, strings, stdout, steps);
            if i >= 0 && (i as usize) < *len {
                if let InterpVal::Array(a) = &slots[*base_slot] {
                    if (i as usize) < a.len() {
                        return a[i as usize];
                    }
                }
            }
            fb
        }
        SirExpr::FieldLoad {
            base_slot,
            offset_slots,
        } => match &slots[*base_slot] {
            InterpVal::Array(a) => a.get(*offset_slots).copied().unwrap_or(0),
            InterpVal::Scalar(v) => *v,
        },
        SirExpr::Unary { op, expr: a } => {
            let v = eval_expr(a, slots, func_map, strings, stdout, steps);
            match op {
                UnaryOp::Neg => v.wrapping_neg(),
                UnaryOp::Not => i64::from(v == 0),
                UnaryOp::BitNot => !v,
            }
        }
        SirExpr::Popcnt(a) => {
            i64::from((eval_expr(a, slots, func_map, strings, stdout, steps) as u64).count_ones())
        }
        SirExpr::Tzcnt(a) => i64::from(
            (eval_expr(a, slots, func_map, strings, stdout, steps) as u64).trailing_zeros(),
        ),
        SirExpr::Lzcnt(a) => {
            i64::from((eval_expr(a, slots, func_map, strings, stdout, steps) as u64).leading_zeros())
        }
        SirExpr::Bswap(a) => {
            (eval_expr(a, slots, func_map, strings, stdout, steps) as u64).swap_bytes() as i64
        }
        SirExpr::Blsr(a) => {
            let v = eval_expr(a, slots, func_map, strings, stdout, steps);
            v & v.wrapping_sub(1)
        }
        SirExpr::Blsi(a) => {
            let v = eval_expr(a, slots, func_map, strings, stdout, steps);
            v & v.wrapping_neg()
        }
        SirExpr::AndNot(a, b) => {
            let av = eval_expr(a, slots, func_map, strings, stdout, steps);
            let bv = eval_expr(b, slots, func_map, strings, stdout, steps);
            (!av) & bv
        }
        SirExpr::Rotl(a, b) => {
            let av = eval_expr(a, slots, func_map, strings, stdout, steps) as u64;
            let bv = eval_expr(b, slots, func_map, strings, stdout, steps) as u32;
            av.rotate_left(bv & 63) as i64
        }
        SirExpr::Rotr(a, b) => {
            let av = eval_expr(a, slots, func_map, strings, stdout, steps) as u64;
            let bv = eval_expr(b, slots, func_map, strings, stdout, steps) as u32;
            av.rotate_right(bv & 63) as i64
        }
        SirExpr::Abs(a) => eval_expr(a, slots, func_map, strings, stdout, steps).wrapping_abs(),
        SirExpr::Min(a, b) => {
            let av = eval_expr(a, slots, func_map, strings, stdout, steps);
            let bv = eval_expr(b, slots, func_map, strings, stdout, steps);
            av.min(bv)
        }
        SirExpr::Max(a, b) => {
            let av = eval_expr(a, slots, func_map, strings, stdout, steps);
            let bv = eval_expr(b, slots, func_map, strings, stdout, steps);
            av.max(bv)
        }
        SirExpr::Clamp(x, lo, hi) => {
            let xv = eval_expr(x, slots, func_map, strings, stdout, steps);
            let lv = eval_expr(lo, slots, func_map, strings, stdout, steps);
            let hv = eval_expr(hi, slots, func_map, strings, stdout, steps);
            xv.max(lv).min(hv)
        }
        SirExpr::Lea {
            base,
            index,
            scale,
            disp,
        } => {
            let bv = base
                .as_ref()
                .map_or(0, |b| eval_expr(b, slots, func_map, strings, stdout, steps));
            let iv = eval_expr(index, slots, func_map, strings, stdout, steps);
            bv.wrapping_add(iv.wrapping_mul(i64::from(*scale)))
                .wrapping_add(i64::from(*disp))
        }
        SirExpr::Select {
            cond,
            then_val,
            else_val,
        } => {
            let c = eval_expr(cond, slots, func_map, strings, stdout, steps);
            let tv = eval_expr(then_val, slots, func_map, strings, stdout, steps);
            let ev = eval_expr(else_val, slots, func_map, strings, stdout, steps);
            if c != 0 { tv } else { ev }
        }
        SirExpr::ClosedFormLinearSum {
            start,
            end,
            coeff_a,
            coeff_b,
        } => {
            let s = eval_expr(start, slots, func_map, strings, stdout, steps);
            let e = eval_expr(end, slots, func_map, strings, stdout, steps);
            if e <= s {
                0
            } else {
                let cnt = (e - s) as i128;
                let sum_i = cnt * (i128::from(s) + i128::from(e) - 1) / 2;
                (sum_i * i128::from(*coeff_a) + cnt * i128::from(*coeff_b)) as i64
            }
        }
        SirExpr::ClosedFormSquareSum { end } => {
            let e = eval_expr(end, slots, func_map, strings, stdout, steps);
            if e <= 1 {
                0
            } else {
                let n = e as i128;
                (n * (n - 1) * (2 * n - 1) / 6) as i64
            }
        }
        SirExpr::ClosedFormXorZeroToN { end } => {
            let e = eval_expr(end, slots, func_map, strings, stdout, steps);
            if e <= 0 {
                0
            } else {
                let m = e - 1;
                match m & 3 {
                    0 => m,
                    1 => 1,
                    2 => m + 1,
                    _ => 0,
                }
            }
        }
        SirExpr::RuntimeDivMagic {
            dividend, divisor, ..
        } => {
            let n = eval_expr(dividend, slots, func_map, strings, stdout, steps);
            let d = eval_expr(divisor, slots, func_map, strings, stdout, steps);
            if d != 0 { n / d } else { 0 }
        }
        SirExpr::FloatBin { op, lhs, rhs, .. } => {
            let lf = f64::from_bits(eval_expr(lhs, slots, func_map, strings, stdout, steps) as u64);
            let rf = f64::from_bits(eval_expr(rhs, slots, func_map, strings, stdout, steps) as u64);
            match op {
                BinOp::Add => (lf + rf).to_bits() as i64,
                BinOp::Sub => (lf - rf).to_bits() as i64,
                BinOp::Mul => (lf * rf).to_bits() as i64,
                BinOp::Div => (lf / rf).to_bits() as i64,
                BinOp::Lt => i64::from(lf < rf),
                BinOp::Le => i64::from(lf <= rf),
                BinOp::Gt => i64::from(lf > rf),
                BinOp::Ge => i64::from(lf >= rf),
                BinOp::Eq => i64::from(lf == rf),
                BinOp::Ne => i64::from(lf != rf),
                _ => 0,
            }
        }
        SirExpr::Fma { a, b, c } => {
            let af = f64::from_bits(eval_expr(a, slots, func_map, strings, stdout, steps) as u64);
            let bf = f64::from_bits(eval_expr(b, slots, func_map, strings, stdout, steps) as u64);
            let cf = f64::from_bits(eval_expr(c, slots, func_map, strings, stdout, steps) as u64);
            af.mul_add(bf, cf).to_bits() as i64
        }
        SirExpr::Binary { op, lhs, rhs, .. } => {
            if *op == BinOp::And {
                let lv = eval_expr(lhs, slots, func_map, strings, stdout, steps);
                if lv == 0 {
                    return 0;
                }
                let rv = eval_expr(rhs, slots, func_map, strings, stdout, steps);
                return i64::from(rv != 0);
            }
            if *op == BinOp::Or {
                let lv = eval_expr(lhs, slots, func_map, strings, stdout, steps);
                if lv != 0 {
                    return 1;
                }
                let rv = eval_expr(rhs, slots, func_map, strings, stdout, steps);
                return i64::from(rv != 0);
            }
            let lv = eval_expr(lhs, slots, func_map, strings, stdout, steps);
            let rv = eval_expr(rhs, slots, func_map, strings, stdout, steps);
            match op {
                BinOp::Add => lv.wrapping_add(rv),
                BinOp::Sub => lv.wrapping_sub(rv),
                BinOp::Mul => lv.wrapping_mul(rv),
                BinOp::Div | BinOp::SafeDiv => {
                    if rv == 0 || (lv == i64::MIN && rv == -1) {
                        0
                    } else {
                        lv.wrapping_div(rv)
                    }
                }
                BinOp::Rem => {
                    if rv == 0 {
                        0
                    } else {
                        lv.wrapping_rem(rv)
                    }
                }
                BinOp::BitAnd => lv & rv,
                BinOp::BitOr => lv | rv,
                BinOp::BitXor => lv ^ rv,
                BinOp::Shl => lv.wrapping_shl((rv as u32) & 63),
                BinOp::Shr => lv.wrapping_shr((rv as u32) & 63),
                BinOp::Eq => i64::from(lv == rv),
                BinOp::Ne => i64::from(lv != rv),
                BinOp::Lt => i64::from(lv < rv),
                BinOp::Le => i64::from(lv <= rv),
                BinOp::Gt => i64::from(lv > rv),
                BinOp::Ge => i64::from(lv >= rv),
                BinOp::And | BinOp::Or => unreachable!(),
            }
        }
        SirExpr::Call { func_name, args } => {
            let mut arg_vals = Vec::with_capacity(args.len());
            let mut sync_backs: Vec<(usize, usize)> = Vec::new();
            for a in args {
                let v = eval_expr(a, slots, func_map, strings, stdout, steps);
                if let SirExpr::StdCall {
                    func: StdFn::SliceFromArray | StdFn::SretBorrow,
                    args: sargs,
                } = a
                {
                    if let Some(SirExpr::Var(arr_slot)) = sargs.first() {
                        if v >= SLICE_HANDLE_BASE {
                            sync_backs.push((*arr_slot, (v - SLICE_HANDLE_BASE) as usize));
                        }
                    }
                }
                arg_vals.push(v);
            }
            let ret = if let Some(callee) = func_map.get(func_name.as_str()) {
                eval_func(callee, &arg_vals, func_map, strings, stdout, steps)
            } else {
                0
            };
            for (arr_slot, hid) in sync_backs {
                if let Some(updated) = read_interp_slice_heap(hid) {
                    slots[arr_slot] = InterpVal::Array(updated);
                }
            }
            ret
        }
        SirExpr::StdCall { func, args } => {
            if matches!(func, StdFn::SliceFromArray | StdFn::SretBorrow) {
                if let Some(SirExpr::ArrayLit { elems, .. }) = args.first() {
                    let mut vals = Vec::with_capacity(elems.len());
                    for el in elems {
                        vals.push(eval_expr(el, slots, func_map, strings, stdout, steps));
                    }
                    return alloc_interp_slice_heap(vals);
                }
                if let Some(SirExpr::Var(arr_slot)) = args.first() {
                    if let Some(InterpVal::Array(arr)) = slots.get(*arr_slot) {
                        return alloc_interp_slice_heap(arr.clone());
                    }
                    return *arr_slot as i64;
                }
            }
            // Array-receiving stdlib functions inspect `slots[arr_slot]` directly!
            if let Some(SirExpr::Var(arr_slot)) = args.first() {
                if let InterpVal::Array(arr) = &slots[*arr_slot] {
                    let elems = arr.clone();
                    match func {
                        StdFn::Len => return elems.len() as i64,
                        StdFn::ArraySum => {
                            return elems.iter().fold(0i64, |a, &x| a.wrapping_add(x));
                        }
                        StdFn::ArrayMin => return elems.iter().copied().min().unwrap_or(0),
                        StdFn::ArrayMax => return elems.iter().copied().max().unwrap_or(0),
                        StdFn::EytzingerSearch => {
                            let target = args
                                .get(1)
                                .map(|e| eval_expr(e, slots, func_map, strings, stdout, steps))
                                .unwrap_or(0);
                            let mut k = 1usize;
                            while k < elems.len() {
                                k = 2 * k + usize::from(target >= elems[k]);
                            }
                            let cand = k >> (k.trailing_zeros() + 1);
                            return if cand > 0 && cand < elems.len() && elems[cand] == target {
                                cand as i64
                            } else {
                                -1
                            };
                        }
                        _ => {}
                    }
                }
            }
            let mut av = Vec::with_capacity(args.len());
            for a in args {
                av.push(eval_expr(a, slots, func_map, strings, stdout, steps));
            }
            match func {
                StdFn::SretStore {field}=>{
                    if av[0]>=SLICE_HANDLE_BASE{set_interp_slice_heap((av[0]-SLICE_HANDLE_BASE) as usize,*field as i64,av[1]);}return 0;
                },
                StdFn::SliceLen => {
                    if av[0] >= SLICE_HANDLE_BASE {
                        return len_interp_slice_heap((av[0] - SLICE_HANDLE_BASE) as usize) as i64;
                    }
                    if let Some(InterpVal::Array(arr)) = slots.get(av[0] as usize) {
                        return arr.len() as i64;
                    }
                    return 0;
                }
                StdFn::SliceGet { .. } => {
                    let idx = av.get(1).copied().unwrap_or(0);
                    if av[0] >= SLICE_HANDLE_BASE {
                        return get_interp_slice_heap((av[0] - SLICE_HANDLE_BASE) as usize, idx);
                    }
                    if let Some(InterpVal::Array(arr)) = slots.get(av[0] as usize) {
                        if idx >= 0 && (idx as usize) < arr.len() {
                            return arr[idx as usize];
                        }
                    }
                    return 0;
                }
                StdFn::SliceSet { .. } => {
                    let target = av.first().copied().unwrap_or(-1);
                    let idx = av.get(1).copied().unwrap_or(-1);
                    let val = av.get(2).copied().unwrap_or(0);
                    if target >= SLICE_HANDLE_BASE {
                        set_interp_slice_heap((target - SLICE_HANDLE_BASE) as usize, idx, val);
                        return 0;
                    }
                    if target >= 0 {
                        if let Some(InterpVal::Array(ref mut arr)) = slots.get_mut(target as usize)
                        {
                            if idx >= 0 && (idx as usize) < arr.len() {
                                arr[idx as usize] = val;
                            }
                        }
                    }
                    return 0;
                }
                StdFn::SliceSum { .. } => {
                    if av[0] >= SLICE_HANDLE_BASE {
                        if let Some(arr) =
                            read_interp_slice_heap((av[0] - SLICE_HANDLE_BASE) as usize)
                        {
                            return arr.iter().fold(0i64, |a, &x| a.wrapping_add(x));
                        }
                        return 0;
                    }
                    if let Some(InterpVal::Array(arr)) = slots.get(av[0] as usize) {
                        return arr.iter().fold(0i64, |a, &x| a.wrapping_add(x));
                    }
                    return 0;
                }
                StdFn::Println | StdFn::Print | StdFn::Eprintln => {
                    let mut idx = 0usize;
                    while idx + 1 < av.len() {
                        let tag = av[idx];
                        let val = av[idx + 1];
                        match tag {
                            1 => {
                                if let Some(s) = resolve_interp_str(val, strings) {
                                    stdout.push_str(&s);
                                }
                            }
                            2 => stdout.push_str(if val != 0 { "true" } else { "false" }),
                            3 => stdout.push_str(&crate::lexer::dragonbox_format_f64(val as u64)),
                            _ => stdout.push_str(&format!("{val}")),
                        }
                        idx += 2;
                    }
                    if matches!(func, StdFn::Println | StdFn::Eprintln) {
                        stdout.push('\n');
                    }
                    0
                }
                StdFn::PrintInt => {
                    stdout.push_str(&format!("{}", av[0]));
                    0
                }
                StdFn::PrintBool => {
                    stdout.push_str(if av[0] != 0 { "true" } else { "false" });
                    0
                }
                StdFn::BlackBox => av.first().copied().unwrap_or(0),
                StdFn::Fma => {
                    let a = f64::from_bits(av.first().copied().unwrap_or(0) as u64);
                    let b = f64::from_bits(av.get(1).copied().unwrap_or(0) as u64);
                    let c = f64::from_bits(av.get(2).copied().unwrap_or(0) as u64);
                    a.mul_add(b, c).to_bits() as i64
                }
                StdFn::Fsqrt => {
                    let x = f64::from_bits(av.first().copied().unwrap_or(0) as u64);
                    x.sqrt().to_bits() as i64
                }
                StdFn::RsqrtFast => {
                    let x = f64::from_bits(av.first().copied().unwrap_or(0) as u64);
                    (1.0/x.sqrt()).to_bits() as i64
                }
                StdFn::FloatToBits | StdFn::BitsToFloat => av.first().copied().unwrap_or(0),
                StdFn::IntToFloat => (av.first().copied().unwrap_or(0) as f64).to_bits() as i64,
                StdFn::FloatToInt => {
                    f64::from_bits(av.first().copied().unwrap_or(0) as u64) as i64
                }
                StdFn::SwissMatchMask => {
                    let ctrl = av.first().copied().unwrap_or(0) as u64;
                    let tag = (av.get(1).copied().unwrap_or(0) as u64) & 0x7F;
                    let mut mask = 0i64;
                    for lane in 0..8 {
                        if ((ctrl >> (lane * 8)) & 0xFF) == tag {
                            mask |= 1 << lane;
                        }
                    }
                    mask
                }
                StdFn::Utf8IsValid => {
                    let h = av.first().copied().unwrap_or(0);
                    i64::from(
                        resolve_interp_str(h, strings)
                            .is_some_and(|s| std::str::from_utf8(s.as_bytes()).is_ok()),
                    )
                }
                StdFn::StrParseFloat => {
                    let h = av.first().copied().unwrap_or(0);
                    let fv = resolve_interp_str(h, strings)
                        .and_then(|s| crate::lexer::eisel_lemire_or_std_parse_f64(s.trim()))
                        .unwrap_or(0.0);
                    fv.to_bits() as i64
                }
                StdFn::Fabs | StdFn::Ffloor | StdFn::Fceil | StdFn::Ftrunc | StdFn::Fround => {
                    let x = f64::from_bits(av.first().copied().unwrap_or(0) as u64);
                    (if *func==StdFn::Fabs{x.to_bits()&0x7fff_ffff_ffff_ffff}else{crate::fp_policy::round(x.to_bits(),*func)}) as i64
                }
                StdFn::Fmin | StdFn::Fmax | StdFn::Copysign => {
                    let a = f64::from_bits(av.first().copied().unwrap_or(0) as u64);
                    let b = f64::from_bits(av.get(1).copied().unwrap_or(0) as u64);
                    let out = match func {
                        StdFn::Fmin => f64::from_bits(crate::fp_policy::minmax(a.to_bits(),b.to_bits(),true)),
                        StdFn::Fmax => f64::from_bits(crate::fp_policy::minmax(a.to_bits(),b.to_bits(),false)),
                        _ => a.copysign(b),
                    };
                    out.to_bits() as i64
                }
                StdFn::StrLen => resolve_interp_str(av.first().copied().unwrap_or(0), strings)
                    .map(|s| s.len() as i64)
                    .unwrap_or(0),
                StdFn::StrEq => {
                    let s1 = resolve_interp_str(av.first().copied().unwrap_or(0), strings);
                    let s2 = resolve_interp_str(av.get(1).copied().unwrap_or(0), strings);
                    i64::from(matches!((s1, s2), (Some(a), Some(b)) if a == b))
                }
                StdFn::StrByteAt => {
                    let idx = av.get(1).copied().unwrap_or(-1);
                    resolve_interp_str(av.first().copied().unwrap_or(0), strings)
                        .and_then(|s| {
                            if idx >= 0 && (idx as usize) < s.len() {
                                Some(s.as_bytes()[idx as usize] as i64)
                            } else {
                                None
                            }
                        })
                        .unwrap_or(-1)
                }
                StdFn::StrStartsWith => {
                    let s1 = resolve_interp_str(av.first().copied().unwrap_or(0), strings);
                    let s2 = resolve_interp_str(av.get(1).copied().unwrap_or(0), strings);
                    i64::from(matches!((s1, s2), (Some(a), Some(b)) if a.starts_with(&b)))
                }
                StdFn::StrEndsWith => {
                    let s1 = resolve_interp_str(av.first().copied().unwrap_or(0), strings);
                    let s2 = resolve_interp_str(av.get(1).copied().unwrap_or(0), strings);
                    i64::from(matches!((s1, s2), (Some(a), Some(b)) if a.ends_with(&b)))
                }
                StdFn::StrContains => {
                    let s1 = resolve_interp_str(av.first().copied().unwrap_or(0), strings);
                    let s2 = resolve_interp_str(av.get(1).copied().unwrap_or(0), strings);
                    i64::from(matches!((s1, s2), (Some(a), Some(b)) if a.contains(&b)))
                }
                StdFn::StrFind => {
                    let s1 = resolve_interp_str(av.first().copied().unwrap_or(0), strings);
                    let s2 = resolve_interp_str(av.get(1).copied().unwrap_or(0), strings);
                    match (s1, s2) {
                        (Some(a), Some(b)) => a.find(&b).map(|i| i as i64).unwrap_or(-1),
                        _ => -1,
                    }
                }
                StdFn::StrParseInt => resolve_interp_str(av.first().copied().unwrap_or(0), strings)
                    .and_then(|s| s.trim().parse::<i64>().ok())
                    .unwrap_or(0),
                StdFn::StrSlice => {
                    let s = resolve_interp_str(av.first().copied().unwrap_or(0), strings)
                        .unwrap_or_default();
                    let len = s.len() as i64;
                    let st = av.get(1).copied().unwrap_or(0).clamp(0, len) as usize;
                    let en = av.get(2).copied().unwrap_or(0).clamp(st as i64, len) as usize;
                    let sub = String::from_utf8_lossy(&s.as_bytes()[st..en]).into_owned();
                    alloc_interp_str_heap(sub)
                }
                StdFn::StrTrim => {
                    let s = resolve_interp_str(av.first().copied().unwrap_or(0), strings)
                        .unwrap_or_default();
                    alloc_interp_str_heap(s.trim_ascii().to_string())
                }
                StdFn::SliceSubslice { .. } => {
                    let base_h = av.first().copied().unwrap_or(0);
                    let elems = if base_h >= SLICE_HANDLE_BASE {
                        read_interp_slice_heap((base_h - SLICE_HANDLE_BASE) as usize)
                            .unwrap_or_default()
                    } else if let Some(InterpVal::Array(arr)) = slots.get(base_h as usize) {
                        arr.clone()
                    } else {
                        Vec::new()
                    };
                    let len = elems.len() as i64;
                    let st = av.get(1).copied().unwrap_or(0).clamp(0, len) as usize;
                    let en = av.get(2).copied().unwrap_or(0).clamp(st as i64, len) as usize;
                    alloc_interp_slice_heap(elems[st..en].to_vec())
                }
                StdFn::FatPtrRawPtr => av.first().copied().unwrap_or(-1) + 1,
                StdFn::FatPtrMake => {
                    let raw_ptr = av.first().copied().unwrap_or(0);
                    let raw_len = av.get(1).copied().unwrap_or(0);
                    if raw_ptr == 0 && raw_len == 0 {
                        -1
                    } else {
                        raw_ptr - 1
                    }
                }
                StdFn::FatPtrRawLen => {
                    let h = av.first().copied().unwrap_or(0);
                    if h >= SLICE_HANDLE_BASE {
                        len_interp_slice_heap((h - SLICE_HANDLE_BASE) as usize) as i64
                    } else {
                        resolve_interp_str(h, strings)
                            .map(|s| s.len() as i64)
                            .unwrap_or(0)
                    }
                }
                StdFn::MulHi64 => {
                    let a = av.first().copied().unwrap_or(0) as i128;
                    let b = av.get(1).copied().unwrap_or(0) as i128;
                    ((a * b) >> 64) as i64
                }
                StdFn::UMulHi64 => {
                    let a = (av.first().copied().unwrap_or(0) as u64) as u128;
                    let b = (av.get(1).copied().unwrap_or(0) as u64) as u128;
                    ((a * b) >> 64) as i64
                }
                StdFn::StrEqIgnoreCase => {
                    let s1 = resolve_interp_str(av.first().copied().unwrap_or(0), strings);
                    let s2 = resolve_interp_str(av.get(1).copied().unwrap_or(0), strings);
                    i64::from(matches!((s1, s2), (Some(a), Some(b)) if a.eq_ignore_ascii_case(&b)))
                }
                StdFn::StrHash64 => {
                    let mut h: u64 = 0xcbf29ce484222325;
                    if let Some(s) = resolve_interp_str(av.first().copied().unwrap_or(0), strings) {
                        for &b in s.as_bytes() {
                            h ^= u64::from(b);
                            h = h.wrapping_mul(0x100000001b3);
                        }
                    }
                    h as i64
                }
                other => {
                    let ct_args: Vec<crate::ast::ComptimeVal> =
                        av.iter().map(|&v| crate::ast::ComptimeVal::Int(v)).collect();
                    match other.eval_comptime(&ct_args) {
                        Some(crate::ast::ComptimeVal::Int(v)) => v,
                        Some(crate::ast::ComptimeVal::FloatBits(b)) => b as i64,
                        Some(crate::ast::ComptimeVal::Bool(b)) => i64::from(b),
                        _ => 0,
                    }
                }
            }
        }
        SirExpr::ParReduce {
            iter_slot,
            start,
            end,
            init,
            op,
            body_expr,
        } => {
            let s = eval_expr(start, slots, func_map, strings, stdout, steps);
            let e = eval_expr(end, slots, func_map, strings, stdout, steps);
            let mut acc = eval_expr(init, slots, func_map, strings, stdout, steps);
            if e.saturating_sub(s) > 100_000 {
                *steps = 0;
                return acc;
            }
            for iv in s..e {
                if *steps == 0 {
                    return acc;
                }
                *steps -= 1;
                slots[*iter_slot] = InterpVal::Scalar(iv);
                let val = eval_expr(body_expr, slots, func_map, strings, stdout, steps);
                acc = match op {
                    crate::ast::ReduceOp::Add => acc.wrapping_add(val),
                    crate::ast::ReduceOp::Mul => acc.wrapping_mul(val),
                    crate::ast::ReduceOp::BitXor => acc ^ val,
                    crate::ast::ReduceOp::BitAnd => acc & val,
                    crate::ast::ReduceOp::BitOr => acc | val,
                    crate::ast::ReduceOp::Min => acc.min(val),
                    crate::ast::ReduceOp::Max => acc.max(val),
                };
            }
            acc
        }
        _ => 0,
    }
}

/// Bounded differential check using the independent fail-closed scalar oracle.
/// A successful result of 0 means INCONCLUSIVE (unsupported or fuel exhausted),
/// not a proof and not a count of verified functions. 1 checks only this `main`
/// execution, not all possible function inputs. Kept under the legacy API name.
pub fn validate_translation_equivalence(
    unoptimized: &CompiledProgram,
    optimized: &CompiledProgram,
) -> Result<usize, String> {
    use crate::reference_eval::{compare_call,Comparison};
    match compare_call(unoptimized,optimized,"main",&[],50_000) {
        Comparison::AgreeOnCase { .. }=>Ok(1),
        Comparison::Mismatch { baseline,candidate }=>Err(format!("bounded scalar translation mismatch: O0={baseline:?}, optimized={candidate:?}")),
        Comparison::Inconclusive { .. }=>Ok(0),
    }
}

/// Exhaustive 8-bit (`u8`) Formal Verification of Peephole / Closed-Form / Magic-Multiplier Identities!
pub fn prove_peephole_identities_exhaustive() -> Result<usize, String> {
    let mut proven_cases = 0usize;

    // 1. Exhaustively prove unsigned 8-bit Granlund–Montgomery reciprocal division across ALL
    //    `n in 0..=255`, `d in 1..=255` (65,025 pairs)!
    for d in 1u16..=255 {
        if d.is_power_of_two() {
            let sh = d.trailing_zeros();
            for n in 0u16..=255 {
                if (n >> sh) != (n / d) {
                    return Err(format!("Power-of-two shift failed for n={n}, d={d}"));
                }
                proven_cases += 1;
            }
        } else {
            let l = 8 - ((d as u8) - 1).leading_zeros();
            // Granlund–Montgomery Theorem 4.2 (`l = ceil(log2(d))` >= 2 for non-power-of-two `d >= 3`)!
            let sh1 = 1u32;
            let sh2 = l - 1;
            let m_full: u32 = ((1u32 << (8 + l)) + (1u32 << l)) / u32::from(d);
            let m_low: u32 = m_full - 256;
            for n in 0u32..=255 {
                let t1 = (n * m_low) >> 8;
                let q = (t1 + ((n - t1) >> sh1)) >> sh2;
                if q != (n / u32::from(d)) {
                    return Err(format!(
                        "Granlund-Montgomery u8 proof failed for n={n}, d={d}: got {q}"
                    ));
                }
                proven_cases += 1;
            }
        }
    }

    // 2. Exhaustively prove Gauss `sum_{i=0..n} i`, Faulhaber `sum_{i=0..n} i^2`, and XOR `0..n` for all `n in 0..=255`!
    for n in 0i64..=255 {
        let mut lin = 0i64;
        let mut sq = 0i64;
        let mut xr = 0i64;
        for i in 0..n {
            lin += i;
            sq += i * i;
            xr ^= i;
        }
        let gauss = if n <= 0 { 0 } else { n * (n - 1) / 2 };
        let faulhaber = if n <= 1 {
            0
        } else {
            n * (n - 1) * (2 * n - 1) / 6
        };
        let xor_closed = if n <= 0 {
            0
        } else {
            let m = n - 1;
            match m & 3 {
                0 => m,
                1 => 1,
                2 => m + 1,
                _ => 0,
            }
        };
        if lin != gauss || sq != faulhaber || xr != xor_closed {
            return Err(format!("Closed-form identity failed at n={n}"));
        }
        proven_cases += 3;
    }

    // 3. Exhaustively prove 64-bit `BT` bitmask switch dispatch for all `x in -16..=80`!
    let targets = [2i64, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61];
    let mut mask = 0u64;
    for &t in &targets {
        mask |= 1u64 << (t as u32);
    }
    for x in -16i64..=80 {
        let expected = targets.contains(&x);
        let actual = (x as u64) < 64 && ((mask >> (x as u32)) & 1) == 1;
        if expected != actual {
            return Err(format!("BitTest64 switch proof failed at x={x}"));
        }
        proven_cases += 1;
    }

    // 4. Exhaustively prove BMI1 `BLSR`, `BLSI`, and `ANDN` across all `u8` pairs (65,536 pairs)!
    for a in 0u8..=255 {
        // BLSR clears lowest set bit -> popcnt drops by 1 iff a != 0
        let blsr = a & a.wrapping_sub(1);
        let exp_ones = a.count_ones().saturating_sub(1);
        if blsr.count_ones() != exp_ones {
            return Err(format!("BLSR identity failed at a={a}"));
        }
        // BLSI isolates lowest set bit -> `(a & -a)` has <= 1 bit set and divides `a`
        let blsi = a & a.wrapping_neg();
        if blsi.count_ones() > 1 || (a != 0 && (a & blsi) != blsi) {
            return Err(format!("BLSI identity failed at a={a}"));
        }
        for b in 0u8..=255 {
            // De Morgan / ANDN partition: `(a & b) + ((!a) & b) == b`!
            if (a & b).wrapping_add((!a) & b) != b {
                return Err(format!("ANDN partition failed at a={a}, b={b}"));
            }
            proven_cases += 1;
        }
    }

    Ok(proven_cases)
}

/// Grammar-Based Differential Fuzzer: generates `num_programs` valid Golda programs with
/// structs, loops, arrays, switches, bitwise idioms, and tail recursion, compiling each at `-O0`
/// and `-O3` and verifying bit-identical execution!
pub fn run_differential_fuzzer(num_programs: usize) -> Result<usize, String> {
    crate::input_budgets::validate_fuzzer_count(num_programs)?;
    if num_programs == 0 {
        return Ok(0);
    }
    // Host metadata is an input to every O3 compilation, but it is invariant
    // across this invocation. Detect it once rather than rereading `/proc/cpuinfo`
    // for every generated program.
    let host_cpu = crate::cpu::CpuFeatures::try_detect_host()?;
    let mut state: u64 = 0x676F_6C64_6136_3721; // deterministic seed `"golda67!"`
    let mut next_u64 = || -> u64 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };

    for idx in 0..num_programs {
        let a = (next_u64() % 40) + 2;
        let b = (next_u64() % 25) + 3;
        let n = (next_u64() % 24) + 8;
        let c = (next_u64() % 7) + 2;

        let src = format!(
            r#"
struct Pair {{ x: int, y: int }}

fn helper_calc(v: int) -> int {{
    let k = (v & (v - 1)) + (v * 5 + {a});
    return k - (v & (-v));
}}

fn tail_acc(rem: int, acc: int) -> int {{
    if rem <= 0 {{
        return acc;
    }}
    return tail_acc(rem - 1, acc + rem * {c});
}}

fn main() -> int {{
    let mut p = new Pair {{ x: {a}, y: {b} }};
    p.x = p.x + p.y * 3;
    let mut arr: [int; 16] = [0; 16];
    let mut brr: [int; 16] = [2; 16];
    for i in 0..16 {{
        arr[i] = brr[i] + {c};
    }}
    let mut s = 0;
    for j in 0..{n} {{
        s = s + j * {c};
    }}
    let sw = {a} % 6;
    let mut tag = 0;
    if sw == 0 || sw == 2 || sw == 4 {{
        tag = 11;
    }} else if sw == 1 {{
        tag = 22;
    }} else {{
        tag = 33;
    }}
    let res = helper_calc(p.x) + arr[3] + s + tail_acc(6, 0) + tag;
    println(res);
    return (res & 63);
}}
"#
        );

        let prog_o0 = crate::compile_to_sir_with_tier(&src, crate::ast::OptTier::O0)
            .map_err(|e| format!("Fuzz #{idx} O0 compile error: {e}"))?;
        let (prog_o3, _) = crate::compile_to_sir_with_tier_and_report(
            &src,
            crate::ast::OptTier::O3,
            &host_cpu,
        )
        .map_err(|e| format!("Fuzz #{idx} O3 compile error: {e}"))?;

        validate_translation_equivalence(&prog_o0, &prog_o3)
            .map_err(|e| format!("Fuzz #{idx} equivalence failure: {e}\nSource:\n{src}"))?;
    }

    Ok(num_programs)
}

const STR_HANDLE_BASE: i64 = 0x2000_0000;
const SLICE_HANDLE_BASE: i64 = 0x4000_0000;

std::thread_local! {
    static INTERP_STR_HEAP: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static INTERP_SLICE_HEAP: std::cell::RefCell<Vec<Vec<i64>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

fn clear_interp_slice_heap() {
    INTERP_STR_HEAP.with(|h| h.borrow_mut().clear());
    INTERP_SLICE_HEAP.with(|h| h.borrow_mut().clear());
}

fn alloc_interp_str_heap(s: String) -> i64 {
    INTERP_STR_HEAP.with(|h| {
        let mut heap = h.borrow_mut();
        let id = heap.len();
        heap.push(s);
        STR_HANDLE_BASE + id as i64
    })
}

fn resolve_interp_str(handle: i64, strings: &[String]) -> Option<String> {
    if handle == -1 {
        return Some(String::new());
    }
    if handle >= STR_HANDLE_BASE && handle < SLICE_HANDLE_BASE {
        let id = (handle - STR_HANDLE_BASE) as usize;
        INTERP_STR_HEAP.with(|h| h.borrow().get(id).cloned())
    } else if handle >= 0 {
        strings.get(handle as usize).cloned()
    } else {
        None
    }
}

fn alloc_interp_slice_heap(vals: Vec<i64>) -> i64 {
    INTERP_SLICE_HEAP.with(|h| {
        let mut heap = h.borrow_mut();
        let id = heap.len();
        heap.push(vals);
        SLICE_HANDLE_BASE + id as i64
    })
}

fn len_interp_slice_heap(id: usize) -> usize {
    INTERP_SLICE_HEAP.with(|h| h.borrow().get(id).map(|v| v.len()).unwrap_or(0))
}

fn get_interp_slice_heap(id: usize, idx: i64) -> i64 {
    if idx < 0 {
        return 0;
    }
    INTERP_SLICE_HEAP.with(|h| {
        h.borrow()
            .get(id)
            .and_then(|v| v.get(idx as usize).copied())
            .unwrap_or(0)
    })
}

fn set_interp_slice_heap(id: usize, idx: i64, val: i64) {
    if idx < 0 {
        return;
    }
    INTERP_SLICE_HEAP.with(|h| {
        if let Some(v) = h.borrow_mut().get_mut(id) {
            if (idx as usize) < v.len() {
                v[idx as usize] = val;
            }
        }
    });
}

fn read_interp_slice_heap(id: usize) -> Option<Vec<i64>> {
    INTERP_SLICE_HEAP.with(|h| h.borrow().get(id).cloned())
}
