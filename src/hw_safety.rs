use std::collections::{HashMap, HashSet};

use crate::ast::{
    BinOp, Interval, SirCfgTerm, SirExpr, SirFunc, SirStmt, TargetOs, Type, UnaryOp,
};
use crate::diag::Diagnostic;
use crate::regalloc::allocate_registers_and_frame;
use crate::span::Span;
use crate::stdlib::StdFn;

/// Hardware MMIO register access permission mode (`rw`, `ro`, `wo`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegMode {
    ReadWrite,
    ReadOnly,
    WriteOnly,
}

impl RegMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            RegMode::ReadWrite => "rw",
            RegMode::ReadOnly => "ro",
            RegMode::WriteOnly => "wo",
        }
    }

    pub fn allows_read(&self) -> bool {
        matches!(self, RegMode::ReadWrite | RegMode::ReadOnly)
    }

    pub fn allows_write(&self) -> bool {
        matches!(self, RegMode::ReadWrite | RegMode::WriteOnly)
    }
}

/// Verified hardware register inside a physical MMIO `device` aperture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegDef {
    pub name: String,
    pub offset: u64,
    pub mode: RegMode,
    pub ty: Type,
    pub byte_width: u8,
    pub is_signed: bool,
    pub write_mask: Option<u64>,
    pub span: Span,
}

/// Verified physical MMIO peripheral aperture (`device Name @ BASE..END { ... }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceDef {
    pub name: String,
    pub base_addr: u64,
    pub end_addr: u64,
    pub regs: Vec<RegDef>,
    pub span: Span,
}

/// Verified interrupt controller (`irq_controller Name @ BASE..END { vectors N }`).
/// A linear exclusive capability grants masked/vectored access to an IRQ controller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IrqControllerDef {
    pub name: String,
    pub base_addr: u64,
    pub end_addr: u64,
    pub num_vectors: u64,
    pub span: Span,
}

/// Symbolic expression inside `requires` / `ensures` function contracts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractExpr {
    Int(i64),
    Bool(bool),
    Var(String),
    Unary {
        op: UnaryOp,
        expr: Box<ContractExpr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<ContractExpr>,
        rhs: Box<ContractExpr>,
    },
}

#[derive(Debug, Clone)]
pub struct ContractClause {
    pub expr: ContractExpr,
    pub source_text: String,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Truth {
    True,
    False,
    Unknown,
}

/// Converts a scalar hardware register `Type` to `(byte_width, is_signed)` or returns `None` if invalid.
pub fn hw_reg_scalar_layout(ty: &Type) -> Option<(u8, bool)> {
    match ty {
        Type::BitInt { bits: 8, signed } => Some((1, *signed)),
        Type::BitInt { bits: 16, signed } => Some((2, *signed)),
        Type::BitInt { bits: 32, signed } => Some((4, *signed)),
        Type::BitInt { bits: 64, signed } => Some((8, *signed)),
        Type::Int(_) => Some((8, true)),
        _ => None,
    }
}

/// Validates a newly declared `device Name @ BASE..END { ... }` against all previously declared
/// devices (`E0501` disjoint physical MMIO apertures) and validates every register's bounds,
/// natural bus alignment, and intra-device non-overlap (`E0502`).
pub fn validate_device_decl(
    existing: &[DeviceDef],
    dev: &DeviceDef,
) -> Result<(), Diagnostic> {
    if dev.base_addr >= dev.end_addr {
        return Err(Diagnostic::error(
            "E0501",
            format!(
                "invalid MMIO aperture `0x{:x}..0x{:x}` on device `{}`",
                dev.base_addr, dev.end_addr, dev.name
            ),
            dev.span,
            "aperture start address must be strictly less than end address",
        )
        .with_why(
            "Every hardware `device` capability owns a non-empty half-open physical MMIO range `[BASE, END)`.",
        )
        .with_fix(format!(
            "specify an end address greater than `0x{:x}` (e.g. `0x{:x}..0x{:x}`)",
            dev.base_addr,
            dev.base_addr,
            dev.base_addr.saturating_add(0x100)
        )));
    }

    for prev in existing {
        if prev.name == dev.name {
            return Err(Diagnostic::error(
                "E0501",
                format!("duplicate hardware device declaration `{}`", dev.name),
                dev.span,
                "device with this name was already declared",
            ));
        }
        let overlap_lo = prev.base_addr.max(dev.base_addr);
        let overlap_hi = prev.end_addr.min(dev.end_addr);
        if overlap_lo < overlap_hi {
            return Err(Diagnostic::error(
                "E0501",
                format!(
                    "MMIO device `{}` (`0x{:x}..0x{:x}`) overlaps physical aperture of `{}` (`0x{:x}..0x{:x}`)",
                    dev.name,
                    dev.base_addr,
                    dev.end_addr,
                    prev.name,
                    prev.base_addr,
                    prev.end_addr
                ),
                dev.span,
                format!("aliasing MMIO range `0x{overlap_lo:x}..0x{overlap_hi:x}`"),
            )
            .with_why(
                "Unlike Rust `unsafe` raw pointers, Golda proves at compile time that all hardware `device` capabilities own pairwise-disjoint physical MMIO regions.",
            )
            .with_fix("assign non-overlapping physical base..end ranges to each `device`"));
        }
    }

    let aperture_len = dev.end_addr - dev.base_addr;
    for (i, r) in dev.regs.iter().enumerate() {
        let end_off = r
            .offset
            .checked_add(u64::from(r.byte_width))
            .ok_or_else(|| {
                Diagnostic::error(
                    "E0502",
                    format!("register `{}.{}` offset overflows 64-bit address space", dev.name, r.name),
                    r.span,
                    "register offset overflow",
                )
            })?;
        if end_off > aperture_len {
            return Err(Diagnostic::error(
                "E0502",
                format!(
                    "register `{}.{}` at offset `0x{:x}` ({} bytes) exceeds device aperture size `0x{:x}`",
                    dev.name, r.name, r.offset, r.byte_width, aperture_len
                ),
                r.span,
                format!(
                    "needs `0x{end_off:x}` bytes, but `{}` aperture is `0x{aperture_len:x}` bytes",
                    dev.name
                ),
            )
            .with_why(
                "Every MMIO register access must lie strictly inside its parent `device` physical aperture.",
            )
            .with_fix(format!(
                "reduce the register offset or enlarge `device {} @ 0x{:x}..0x{:x}`",
                dev.name,
                dev.base_addr,
                dev.base_addr.saturating_add(end_off)
            )));
        }

        let phys = dev.base_addr.wrapping_add(r.offset);
        if phys % u64::from(r.byte_width) != 0 {
            return Err(Diagnostic::error(
                "E0502",
                format!(
                    "misaligned `{}` register `{}.{}` at physical address `0x{phys:x}` (requires {}-byte alignment)",
                    r.ty.display(),
                    dev.name,
                    r.name,
                    r.byte_width
                ),
                r.span,
                format!("not {}-byte aligned", r.byte_width),
            )
            .with_why(
                "Unaligned MMIO transactions trigger PCIe/AXI bus faults or split non-atomic bus cycles on bare-metal hardware.",
            )
            .with_fix(format!(
                "align offset `0x{:x}` to a multiple of {} bytes",
                r.offset, r.byte_width
            )));
        }

        for prev_r in &dev.regs[..i] {
            if prev_r.name == r.name {
                return Err(Diagnostic::error(
                    "E0502",
                    format!("duplicate register `{}` in device `{}`", r.name, dev.name),
                    r.span,
                    "duplicate register name",
                ));
            }
            let p_lo = prev_r.offset;
            let p_hi = prev_r.offset + u64::from(prev_r.byte_width);
            let c_lo = r.offset;
            let c_hi = r.offset + u64::from(r.byte_width);
            if p_lo.max(c_lo) < p_hi.min(c_hi) {
                // Allow classic hardware `(ro, wo)` shadow register pair at the exact same offset & width (e.g. 16550 UART RBR/THR)!
                let is_shadow_pair = p_lo == c_lo
                    && prev_r.byte_width == r.byte_width
                    && ((prev_r.mode == RegMode::ReadOnly && r.mode == RegMode::WriteOnly)
                        || (prev_r.mode == RegMode::WriteOnly && r.mode == RegMode::ReadOnly));
                if !is_shadow_pair {
                    return Err(Diagnostic::error(
                        "E0502",
                        format!(
                            "register `{}.{}` (`0x{:x}..0x{:x}`, `{}`) overlaps `{}.{}` (`0x{:x}..0x{:x}`, `{}`)",
                            dev.name,
                            r.name,
                            c_lo,
                            c_hi,
                            r.mode.as_str(),
                            dev.name,
                            prev_r.name,
                            p_lo,
                            p_hi,
                            prev_r.mode.as_str()
                        ),
                        r.span,
                        "overlapping MMIO register offsets",
                    )
                    .with_why(
                        "Registers within a `device` must occupy disjoint byte offsets unless forming a matched `(ro, wo)` hardware shadow pair.",
                    )
                    .with_fix("place registers at non-overlapping offsets"));
                }
            }
        }
    }

    Ok(())
}

/// Validates a newly declared `irq_controller Name @ BASE..END { vectors N }` against all
/// previously declared controllers (`E0511` disjoint apertures, no duplicates, `vectors >= 1`).
pub fn validate_irq_controller_decl(
    existing: &[IrqControllerDef],
    ctrl: &IrqControllerDef,
) -> Result<(), Diagnostic> {
    if ctrl.base_addr >= ctrl.end_addr {
        return Err(Diagnostic::error(
            "E0511",
            format!(
                "invalid IRQ controller aperture `0x{:x}..0x{:x}` on `{}`",
                ctrl.base_addr, ctrl.end_addr, ctrl.name
            ),
            ctrl.span,
            "aperture start address must be strictly less than end address",
        )
        .with_why(
            "Every interrupt-controller capability owns a non-empty half-open physical MMIO range `[BASE, END)`.",
        )
        .with_fix(format!(
            "specify an end address greater than `0x{:x}`",
            ctrl.base_addr
        )));
    }
    if ctrl.num_vectors == 0 {
        return Err(Diagnostic::error(
            "E0511",
            format!("interrupt controller `{}` declares zero vectors", ctrl.name),
            ctrl.span,
            "expected `vectors N` with `N >= 1`",
        )
        .with_why("An IRQ controller must expose at least one vector for `irq_enable`/`irq_disable`."));
    }
    for prev in existing {
        if prev.name == ctrl.name {
            return Err(Diagnostic::error(
                "E0511",
                format!("duplicate interrupt controller declaration `{}`", ctrl.name),
                ctrl.span,
                "controller with this name was already declared",
            ));
        }
        let overlap_lo = prev.base_addr.max(ctrl.base_addr);
        let overlap_hi = prev.end_addr.min(ctrl.end_addr);
        if overlap_lo < overlap_hi {
            return Err(Diagnostic::error(
                "E0511",
                format!(
                    "IRQ controller `{}` (`0x{:x}..0x{:x}`) overlaps physical aperture of `{}` (`0x{:x}..0x{:x}`)",
                    ctrl.name, ctrl.base_addr, ctrl.end_addr, prev.name, prev.base_addr, prev.end_addr
                ),
                ctrl.span,
                format!("aliasing MMIO range `0x{overlap_lo:x}..0x{overlap_hi:x}`"),
            )
            .with_why(
                "Golda proves at compile time that all interrupt-controller capabilities own pairwise-disjoint physical MMIO regions.",
            )
            .with_fix("assign non-overlapping physical base..end ranges to each `irq_controller`"));
        }
    }
    Ok(())
}

/// Validates an IRQ vector index against a controller's vector count (`E0512`).
pub fn validate_irq_vector(ctrl: &IrqControllerDef, vector: i64, span: Span) -> Result<(), Diagnostic> {
    if vector < 0 || vector as u64 >= ctrl.num_vectors {
        return Err(Diagnostic::error(
            "E0512",
            format!(
                "IRQ vector `{vector}` is out of range for controller `{}` (declared `vectors {}`)",
                ctrl.name, ctrl.num_vectors
            ),
            span,
            format!("valid vectors are `0..{}`", ctrl.num_vectors),
        )
        .with_why(
            "Masking or acknowledging an undefined vector would alias another controller's interrupt line; Golda proves vector bounds at compile time.",
        )
        .with_fix(format!(
            "use a vector in `0..{}` on controller `{}`",
            ctrl.num_vectors, ctrl.name
        )));
    }
    Ok(())
}

/// Validates `mmio_read(dev, "REG")`: checks register existence and readable mode (`rw` or `ro`, `E0504`).
pub fn validate_mmio_read<'a>(
    dev: &'a DeviceDef,
    reg_name: &str,
    span: Span,
) -> Result<&'a RegDef, Diagnostic> {
    let Some(reg) = dev.regs.iter().find(|r| r.name == reg_name) else {
        let valid: Vec<&str> = dev.regs.iter().map(|r| r.name.as_str()).collect();
        return Err(Diagnostic::error(
            "E0504",
            format!("device `{}` has no register named `{reg_name}`", dev.name),
            span,
            "unknown hardware register",
        )
        .with_fix(format!(
            "available registers on `{}`: `{}`",
            dev.name,
            valid.join("`, `")
        )));
    };
    if !reg.mode.allows_read() {
        return Err(Diagnostic::error(
            "E0504",
            format!(
                "cannot read write-only (`wo`) hardware register `{}.{}`",
                dev.name, reg.name
            ),
            span,
            "register is declared `wo` (write-only)",
        )
        .with_why(
            "Reading a write-only peripheral register returns undefined bus noise or triggers unintended hardware FIFO side effects.",
        )
        .with_fix(format!(
            "read from a readable (`ro` or `rw`) status/RX register on `{}` instead",
            dev.name
        )));
    }
    Ok(reg)
}

/// Validates `mmio_write(dev, "REG", val)`: checks writable mode (`rw` or `wo`, `E0504`) AND
/// proves via 128-bit `Interval` analysis that `val` never sets reserved hardware bits outside `write_mask` (`E0505`).
pub fn validate_mmio_write<'a>(
    dev: &'a DeviceDef,
    reg_name: &str,
    val_iv: Interval,
    span: Span,
) -> Result<&'a RegDef, Diagnostic> {
    let Some(reg) = dev.regs.iter().find(|r| r.name == reg_name) else {
        let valid: Vec<&str> = dev.regs.iter().map(|r| r.name.as_str()).collect();
        return Err(Diagnostic::error(
            "E0504",
            format!("device `{}` has no register named `{reg_name}`", dev.name),
            span,
            "unknown hardware register",
        )
        .with_fix(format!(
            "available registers on `{}`: `{}`",
            dev.name,
            valid.join("`, `")
        )));
    };
    if !reg.mode.allows_write() {
        return Err(Diagnostic::error(
            "E0504",
            format!(
                "cannot write to read-only (`ro`) hardware register `{}.{}`",
                dev.name, reg.name
            ),
            span,
            "register is declared `ro` (read-only)",
        )
        .with_why(
            "Writing to a read-only hardware status register is silently ignored or triggers a peripheral bus error.",
        )
        .with_fix(format!(
            "write to a `wo` or `rw` control/TX register on `{}` instead",
            dev.name
        )));
    }

    if let Some(mask) = reg.write_mask {
        // Prove every value in `[val_iv.lo, val_iv.hi]` has `0` in all bits outside `mask`!
        let proven_safe = if let Some(c) = val_iv.as_const() {
            c >= 0 && ((c as u64) & !mask) == 0
        } else if val_iv.lo >= 0 && val_iv.hi >= 0 && val_iv.hi <= u64::MAX as i128 {
            // Sound conservative superset of all bits that CAN be 1 across `[0, hi]`:
            // `(1 << (64 - hi.leading_zeros())) - 1` covers every bit up to MSB(hi)!
            let hi_u = val_iv.hi as u64;
            let max_possible_bits = if hi_u == 0 {
                0u64
            } else if hi_u.leading_zeros() == 0 {
                u64::MAX
            } else {
                (1u64 << (64 - hi_u.leading_zeros())) - 1
            };
            (max_possible_bits & !mask) == 0
        } else {
            false
        };

        if !proven_safe {
            return Err(Diagnostic::error(
                "E0505",
                format!(
                    "MMIO write to `{}.{}` may set reserved hardware bits outside mask `0x{mask:x}` (value interval `{}..{}`)",
                    dev.name, reg.name, val_iv.lo, val_iv.hi
                ),
                span,
                format!("reserved bits outside `0x{mask:x}` are not proven zero"),
            )
            .with_why(
                "Setting reserved bits in hardware control registers causes undefined peripheral state or bus faults.",
            )
            .with_fix(format!(
                "mask the value with `val & 0x{mask:x}` before calling `mmio_write` so Golda proves reserved bits are zero"
            )));
        }
    }

    Ok(reg)
}

// ==================== AFFINE + INTERVAL CONTRACT PROVER (`E0507`, `E0508`) ====================

/// Linear affine form `coeff * var + offset` for relational cancellation (`x + 1 > x` even on unbounded `x`!).
#[derive(Debug, Clone, PartialEq, Eq)]
struct AffineForm {
    var: Option<String>,
    coeff: i128,
    offset: i128,
}

impl AffineForm {
    fn constant(c: i128) -> Self {
        Self {
            var: None,
            coeff: 0,
            offset: c,
        }
    }

    fn variable(name: &str) -> Self {
        Self {
            var: Some(name.to_string()),
            coeff: 1,
            offset: 0,
        }
    }

    fn add(&self, other: &Self) -> Option<Self> {
        let off = self.offset.checked_add(other.offset)?;
        match (&self.var, &other.var) {
            (None, None) => Some(Self::constant(off)),
            (Some(v), None) => Some(Self {
                var: Some(v.clone()),
                coeff: self.coeff,
                offset: off,
            }),
            (None, Some(v)) => Some(Self {
                var: Some(v.clone()),
                coeff: other.coeff,
                offset: off,
            }),
            (Some(v1), Some(v2)) if v1 == v2 => {
                let c = self.coeff.checked_add(other.coeff)?;
                if c == 0 {
                    Some(Self::constant(off))
                } else {
                    Some(Self {
                        var: Some(v1.clone()),
                        coeff: c,
                        offset: off,
                    })
                }
            }
            _ => None,
        }
    }

    fn sub(&self, other: &Self) -> Option<Self> {
        let neg_other = Self {
            var: other.var.clone(),
            coeff: other.coeff.checked_neg()?,
            offset: other.offset.checked_neg()?,
        };
        self.add(&neg_other)
    }

    fn scale(&self, k: i128) -> Option<Self> {
        if k == 0 {
            return Some(Self::constant(0));
        }
        Some(Self {
            var: self.var.clone(),
            coeff: self.coeff.checked_mul(k)?,
            offset: self.offset.checked_mul(k)?,
        })
    }
}

fn to_affine(
    e: &ContractExpr,
    subst: &HashMap<String, ContractExpr>,
    depth: usize,
) -> Option<AffineForm> {
    if depth > 16 {
        return None;
    }
    match e {
        ContractExpr::Int(v) => Some(AffineForm::constant(*v as i128)),
        ContractExpr::Bool(b) => Some(AffineForm::constant(i128::from(*b))),
        ContractExpr::Var(name) => {
            if let Some(rep) = subst.get(name) {
                to_affine(rep, subst, depth + 1)
            } else {
                Some(AffineForm::variable(name))
            }
        }
        ContractExpr::Unary {
            op: UnaryOp::Neg,
            expr,
        } => to_affine(expr, subst, depth + 1)?.scale(-1),
        ContractExpr::Binary { op, lhs, rhs } => {
            let la = to_affine(lhs, subst, depth + 1)?;
            let ra = to_affine(rhs, subst, depth + 1)?;
            match op {
                BinOp::Add => la.add(&ra),
                BinOp::Sub => la.sub(&ra),
                BinOp::Mul => {
                    if la.var.is_none() {
                        ra.scale(la.offset)
                    } else if ra.var.is_none() {
                        la.scale(ra.offset)
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }
}

pub fn eval_contract_interval(
    e: &ContractExpr,
    env: &HashMap<String, Interval>,
    subst: &HashMap<String, ContractExpr>,
    depth: usize,
) -> Interval {
    if depth > 24 {
        return Interval::full_i64();
    }
    match e {
        ContractExpr::Int(v) => Interval::exact(*v),
        ContractExpr::Bool(b) => Interval::exact(i64::from(*b)),
        ContractExpr::Var(name) => {
            let base_iv = env.get(name).copied().unwrap_or_else(Interval::full_i64);
            if let Some(rep) = subst.get(name) {
                let rep_iv = eval_contract_interval(rep, env, subst, depth + 1);
                // Intersect both bounds for maximum precision!
                let lo = base_iv.lo.max(rep_iv.lo);
                let hi = base_iv.hi.min(rep_iv.hi);
                if lo <= hi {
                    Interval::range(lo, hi)
                } else {
                    base_iv
                }
            } else {
                base_iv
            }
        }
        ContractExpr::Unary { op, expr } => {
            let inner = eval_contract_interval(expr, env, subst, depth + 1);
            match op {
                UnaryOp::Neg => Interval::exact(0).sub(inner),
                UnaryOp::Not => {
                    if inner.lo > 0 || inner.hi < 0 {
                        Interval::exact(0)
                    } else if inner.lo == 0 && inner.hi == 0 {
                        Interval::exact(1)
                    } else {
                        Interval::range(0, 1)
                    }
                }
                UnaryOp::BitNot => {
                    if let Some(c) = inner.as_const() {
                        Interval::exact(!c)
                    } else {
                        Interval::full_i64()
                    }
                }
            }
        }
        ContractExpr::Binary { op, lhs, rhs } => {
            let li = eval_contract_interval(lhs, env, subst, depth + 1);
            let ri = eval_contract_interval(rhs, env, subst, depth + 1);
            match op {
                BinOp::Add => li.add(ri),
                BinOp::Sub => li.sub(ri),
                BinOp::Mul => li.mul(ri),
                BinOp::Div | BinOp::SafeDiv => {
                    if let (Some(a), Some(b)) = (li.as_const(), ri.as_const()) {
                        if *op == BinOp::SafeDiv && (b == 0 || (a == i64::MIN && b == -1)) { return Interval::exact(0); }
                        if let Some(q) = a.checked_div(b) { return Interval::exact(q); }
                    }
                    if li.lo >= 0 && ri.lo >= 1 {
                        Interval::range(li.lo / ri.hi, li.hi / ri.lo)
                    } else {
                        Interval::full_i64()
                    }
                }
                BinOp::Rem => {
                    if let (Some(a), Some(b)) = (li.as_const(), ri.as_const()) {
                        if b != 0 {
                            return Interval::exact(a.wrapping_rem(b));
                        }
                    }
                    if ri.lo >= 1 {
                        if li.lo >= 0 {
                            Interval::range(0, (ri.hi - 1).min(li.hi))
                        } else {
                            Interval::range(-(ri.hi - 1), ri.hi - 1)
                        }
                    } else {
                        Interval::full_i64()
                    }
                }
                BinOp::BitAnd => {
                    if let (Some(a), Some(b)) = (li.as_const(), ri.as_const()) {
                        Interval::exact(a & b)
                    } else if ri.lo >= 0 {
                        let hi = if li.lo >= 0 { li.hi.min(ri.hi) } else { ri.hi };
                        Interval::range(0, hi)
                    } else if li.lo >= 0 {
                        Interval::range(0, li.hi)
                    } else {
                        Interval::full_i64()
                    }
                }
                BinOp::BitOr => {
                    if let (Some(a), Some(b)) = (li.as_const(), ri.as_const()) {
                        Interval::exact(a | b)
                    } else if li.lo >= 0 && ri.lo >= 0 {
                        let max_or = (li.hi.saturating_add(ri.hi)).min(Interval::MAX_I64);
                        Interval::range(li.lo.max(ri.lo), max_or)
                    } else {
                        Interval::full_i64()
                    }
                }
                BinOp::BitXor => {
                    if let (Some(a), Some(b)) = (li.as_const(), ri.as_const()) {
                        Interval::exact(a ^ b)
                    } else {
                        Interval::full_i64()
                    }
                }
                BinOp::Shl => {
                    if let (Some(a), Some(b)) = (li.as_const(), ri.as_const()) {
                        if (0..64).contains(&b) {
                            return Interval::exact(a.wrapping_shl(b as u32));
                        }
                    }
                    if let Some(sh) = ri.as_const() {
                        if (0..=30).contains(&sh) && li.lo >= -0x4000_0000 && li.hi <= 0x4000_0000 {
                            return Interval::range(li.lo << sh, li.hi << sh);
                        }
                    }
                    Interval::full_i64()
                }
                BinOp::Shr => {
                    if let (Some(a), Some(b)) = (li.as_const(), ri.as_const()) {
                        if (0..64).contains(&b) {
                            return Interval::exact(a >> b);
                        }
                    }
                    if let Some(sh) = ri.as_const() {
                        if (0..63).contains(&sh) {
                            return Interval::range(li.lo >> sh, li.hi >> sh);
                        }
                    }
                    Interval::full_i64()
                }
                _ => match eval_contract_truth(e, env, subst) {
                    Truth::True => Interval::exact(1),
                    Truth::False => Interval::exact(0),
                    Truth::Unknown => Interval::range(0, 1),
                },
            }
        }
    }
}

pub fn eval_contract_truth(
    e: &ContractExpr,
    env: &HashMap<String, Interval>,
    subst: &HashMap<String, ContractExpr>,
) -> Truth {
    match e {
        ContractExpr::Bool(b) => {
            if *b {
                Truth::True
            } else {
                Truth::False
            }
        }
        ContractExpr::Int(v) => {
            if *v != 0 {
                Truth::True
            } else {
                Truth::False
            }
        }
        ContractExpr::Var(_) => {
            let iv = eval_contract_interval(e, env, subst, 0);
            if iv.lo > 0 || iv.hi < 0 {
                Truth::True
            } else if iv.lo == 0 && iv.hi == 0 {
                Truth::False
            } else {
                Truth::Unknown
            }
        }
        ContractExpr::Unary {
            op: UnaryOp::Not,
            expr,
        } => match eval_contract_truth(expr, env, subst) {
            Truth::True => Truth::False,
            Truth::False => Truth::True,
            Truth::Unknown => Truth::Unknown,
        },
        ContractExpr::Binary {
            op: BinOp::And,
            lhs,
            rhs,
        } => {
            let lt = eval_contract_truth(lhs, env, subst);
            if lt == Truth::False {
                return Truth::False;
            }
            let rt = eval_contract_truth(rhs, env, subst);
            match (lt, rt) {
                (Truth::True, Truth::True) => Truth::True,
                (_, Truth::False) => Truth::False,
                _ => Truth::Unknown,
            }
        }
        ContractExpr::Binary {
            op: BinOp::Or,
            lhs,
            rhs,
        } => {
            let lt = eval_contract_truth(lhs, env, subst);
            if lt == Truth::True {
                return Truth::True;
            }
            let rt = eval_contract_truth(rhs, env, subst);
            match (lt, rt) {
                (_, Truth::True) => Truth::True,
                (Truth::False, Truth::False) => Truth::False,
                _ => Truth::Unknown,
            }
        }
        ContractExpr::Binary {
            op:
                op @ (BinOp::Eq
                | BinOp::Ne
                | BinOp::Lt
                | BinOp::Le
                | BinOp::Gt
                | BinOp::Ge),
            lhs,
            rhs,
        } => {
            // 1. Affine relational cancellation (`(lhs - rhs)` reduces to `coeff * v + offset`)!
            if let (Some(la), Some(ra)) = (to_affine(lhs, subst, 0), to_affine(rhs, subst, 0)) {
                if let Some(diff) = la.sub(&ra) {
                    let diff_iv = if let Some(ref vname) = diff.var {
                        let viv = env.get(vname).copied().unwrap_or_else(Interval::full_i64);
                        // Avoid overflow wrap hazard if unbounded and `|coeff| > 1`
                        Interval::exact(0)
                            .add(Interval::range(diff.offset, diff.offset))
                            .add(viv.mul(Interval::range(diff.coeff, diff.coeff)))
                    } else {
                        Interval::range(diff.offset, diff.offset)
                    };
                    let res = eval_cmp_against_zero(*op, diff_iv);
                    if res != Truth::Unknown {
                        return res;
                    }
                }
            }

            // 2. General 128-bit interval comparison
            let li = eval_contract_interval(lhs, env, subst, 0);
            let ri = eval_contract_interval(rhs, env, subst, 0);
            match op {
                BinOp::Eq => {
                    if li.lo == li.hi && ri.lo == ri.hi && li.lo == ri.lo {
                        Truth::True
                    } else if li.hi < ri.lo || ri.hi < li.lo {
                        Truth::False
                    } else {
                        Truth::Unknown
                    }
                }
                BinOp::Ne => {
                    if li.hi < ri.lo || ri.hi < li.lo {
                        Truth::True
                    } else if li.lo == li.hi && ri.lo == ri.hi && li.lo == ri.lo {
                        Truth::False
                    } else {
                        Truth::Unknown
                    }
                }
                BinOp::Lt => {
                    if li.hi < ri.lo {
                        Truth::True
                    } else if li.lo >= ri.hi {
                        Truth::False
                    } else {
                        Truth::Unknown
                    }
                }
                BinOp::Le => {
                    if li.hi <= ri.lo {
                        Truth::True
                    } else if li.lo > ri.hi {
                        Truth::False
                    } else {
                        Truth::Unknown
                    }
                }
                BinOp::Gt => {
                    if li.lo > ri.hi {
                        Truth::True
                    } else if li.hi <= ri.lo {
                        Truth::False
                    } else {
                        Truth::Unknown
                    }
                }
                BinOp::Ge => {
                    if li.lo >= ri.hi {
                        Truth::True
                    } else if li.hi < ri.lo {
                        Truth::False
                    } else {
                        Truth::Unknown
                    }
                }
                _ => unreachable!(),
            }
        }
        _ => {
            let iv = eval_contract_interval(e, env, subst, 0);
            if iv.lo > 0 || iv.hi < 0 {
                Truth::True
            } else if iv.lo == 0 && iv.hi == 0 {
                Truth::False
            } else {
                Truth::Unknown
            }
        }
    }
}

fn eval_cmp_against_zero(op: BinOp, diff: Interval) -> Truth {
    match op {
        BinOp::Eq => {
            if diff.lo == 0 && diff.hi == 0 {
                Truth::True
            } else if diff.hi < 0 || diff.lo > 0 {
                Truth::False
            } else {
                Truth::Unknown
            }
        }
        BinOp::Ne => {
            if diff.hi < 0 || diff.lo > 0 {
                Truth::True
            } else if diff.lo == 0 && diff.hi == 0 {
                Truth::False
            } else {
                Truth::Unknown
            }
        }
        BinOp::Lt => {
            if diff.hi < 0 {
                Truth::True
            } else if diff.lo >= 0 {
                Truth::False
            } else {
                Truth::Unknown
            }
        }
        BinOp::Le => {
            if diff.hi <= 0 {
                Truth::True
            } else if diff.lo > 0 {
                Truth::False
            } else {
                Truth::Unknown
            }
        }
        BinOp::Gt => {
            if diff.lo > 0 {
                Truth::True
            } else if diff.hi <= 0 {
                Truth::False
            } else {
                Truth::Unknown
            }
        }
        BinOp::Ge => {
            if diff.lo >= 0 {
                Truth::True
            } else if diff.hi < 0 {
                Truth::False
            } else {
                Truth::Unknown
            }
        }
        _ => Truth::Unknown,
    }
}

/// Refines variable intervals in `env` assuming `clause` holds true (used both to assume
/// `requires` inside the callee body AND to assume proven `ensures` on `result` at call sites!).
pub fn assume_contract_true(e: &ContractExpr, env: &mut HashMap<String, Interval>) {
    let empty_subst = HashMap::new();
    match e {
        ContractExpr::Binary {
            op: BinOp::And,
            lhs,
            rhs,
        } => {
            assume_contract_true(lhs, env);
            assume_contract_true(rhs, env);
        }
        ContractExpr::Binary { op, lhs, rhs } => {
            if let ContractExpr::Var(v) = lhs.as_ref() {
                let riv = eval_contract_interval(rhs, env, &empty_subst, 0);
                let cur = env.get(v).copied().unwrap_or_else(Interval::full_i64);
                let next = match op {
                    BinOp::Eq => Interval::range(cur.lo.max(riv.lo), cur.hi.min(riv.hi)),
                    BinOp::Ge => Interval::range(cur.lo.max(riv.lo), cur.hi),
                    BinOp::Gt => Interval::range(cur.lo.max(riv.lo.saturating_add(1)), cur.hi),
                    BinOp::Le => Interval::range(cur.lo, cur.hi.min(riv.hi)),
                    BinOp::Lt => Interval::range(cur.lo, cur.hi.min(riv.hi.saturating_sub(1))),
                    BinOp::Ne => {
                        if riv.lo == 0 && riv.hi == 0 {
                            cur.with_non_zero(true)
                        } else {
                            cur
                        }
                    }
                    _ => cur,
                };
                if next.lo <= next.hi {
                    env.insert(v.clone(), next);
                }
            } else if let ContractExpr::Var(v) = rhs.as_ref() {
                let liv = eval_contract_interval(lhs, env, &empty_subst, 0);
                let cur = env.get(v).copied().unwrap_or_else(Interval::full_i64);
                let next = match op {
                    BinOp::Eq => Interval::range(cur.lo.max(liv.lo), cur.hi.min(liv.hi)),
                    BinOp::Le => Interval::range(cur.lo.max(liv.lo), cur.hi),
                    BinOp::Lt => Interval::range(cur.lo.max(liv.lo.saturating_add(1)), cur.hi),
                    BinOp::Ge => Interval::range(cur.lo, cur.hi.min(liv.hi)),
                    BinOp::Gt => Interval::range(cur.lo, cur.hi.min(liv.hi.saturating_sub(1))),
                    _ => cur,
                };
                if next.lo <= next.hi {
                    env.insert(v.clone(), next);
                }
            }
        }
        _ => {}
    }
}

/// Converts a `SirExpr` over local slots into a symbolic `ContractExpr` when possible so
/// `ensures` proofs can perform relational affine cancellation (`return x + 1` -> `result > x`)!
pub fn sir_to_contract_expr(e: &SirExpr, slot_names: &HashMap<usize, String>) -> Option<ContractExpr> {
    match e {
        SirExpr::Int(v) => Some(ContractExpr::Int(*v)),
        SirExpr::Bool(b) => Some(ContractExpr::Bool(*b)),
        SirExpr::Var(s) => slot_names.get(s).cloned().map(ContractExpr::Var),
        SirExpr::Unary { op, expr } => Some(ContractExpr::Unary {
            op: *op,
            expr: Box::new(sir_to_contract_expr(expr, slot_names)?),
        }),
        SirExpr::Binary { op, lhs, rhs, .. } => Some(ContractExpr::Binary {
            op: *op,
            lhs: Box::new(sir_to_contract_expr(lhs, slot_names)?),
            rhs: Box::new(sir_to_contract_expr(rhs, slot_names)?),
        }),
        _ => None,
    }
}

// ==================== IRQ-SAFE VERIFIER (`E0509`) & CALL-GRAPH STACK PROVER (`E0510`) ====================

/// Returns `Some(reason)` if `sfn` is forbidden inside an `irq_safe fn` (heap allocation, OS I/O,
/// filesystem syscalls, sleep/clock syscalls, or process exit).
pub fn std_fn_irq_violation(sfn: StdFn) -> Option<&'static str> {
    match sfn {
        StdFn::EmptyBuf | StdFn::TryResizeBuf | StdFn::AllocBuf | StdFn::FreeBuf => Some("heap/arena buffer allocation (`alloc_buf`/`free_buf`)"),
        StdFn::DmaAlloc | StdFn::DmaFree => Some("dynamic DMA buffer allocation (`dma_alloc`/`dma_free`)"),
        StdFn::Print
        | StdFn::Println
        | StdFn::Eprintln
        | StdFn::PrintInt
        | StdFn::PrintHex
        | StdFn::PrintBool
        | StdFn::PrintJsonKvInt
        | StdFn::PrintJsonKvStr => Some("blocking OS console I/O syscall (`print`/`println`)"),
        StdFn::WriteFile => Some("blocking filesystem syscall (`write_file`)"),
        StdFn::HostCreateNew | StdFn::HostRenameNew => Some("exclusive filesystem publication syscall"),
        StdFn::ScopedExecute {..} | StdFn::ScopedRun {..} | StdFn::ScopedWordCreate | StdFn::ScopedWordDrop | StdFn::ScopedWordLoad | StdFn::ScopedWordStore | StdFn::ScopedWordCas | StdFn::ScopedWordWait | StdFn::ScopedWordWake => Some("scoped Linux futex operation"),
        StdFn::HostClockRead => Some("checked OS clock syscall (`host_clock_read`)"),
        StdFn::HostClockRes => Some("checked OS clock resolution syscall (`host_clock_res`)"),
        StdFn::HostClockSleep => Some("sleeping OS clock syscall (`clock_nanosleep`)"),
        StdFn::HostGetrandom => Some("Linux getrandom entropy query syscall"),
        StdFn::HostIdentity | StdFn::HostSessionQuery => Some("Linux process identity query syscall (read-only, no liveness claim)"),
        StdFn::HostStatx | StdFn::HostFstatat | StdFn::HostStatfs | StdFn::HostFstatfs => Some("Linux file metadata/filesystem-state query syscall (read-only)"),
        StdFn::HostAccess | StdFn::HostFaccessat | StdFn::HostFaccessat2 => Some("Linux path access-check query syscall (real/effective id policy)"),
        StdFn::HostFchmod | StdFn::HostFchmodat => Some("Linux descriptor/path permission mutation syscall"),
        StdFn::HostFchown | StdFn::HostFchownat | StdFn::HostLchown => Some("Linux descriptor/path ownership mutation syscall"),
        StdFn::HostMkdirat => Some("Linux directory creation syscall (`mkdirat`)"),
        StdFn::HostTruncatePath => Some("Linux path-based length mutation syscall (`truncate`)"),
        StdFn::HostResIds | StdFn::HostGroups | StdFn::HostGroupsCount => Some("Linux credential/group query syscall (read-only)"),
        StdFn::HostRlimit | StdFn::HostRusage => Some("Linux resource-limit/usage query syscall (read-only, no setter)"),
        StdFn::HostReadlink => Some("Linux readlinkat path query syscall"),
        StdFn::HostSymlink => Some("Linux symlinkat filesystem publication syscall"),
        StdFn::HostLinkat => Some("Linux linkat hardlink publication syscall"),
        StdFn::HostGetcwd => Some("Linux getcwd working-directory query syscall"),
        StdFn::HostGetcpu | StdFn::HostSysinfo | StdFn::HostTimes | StdFn::HostGetpriority | StdFn::HostIoprioGet | StdFn::HostSchedGetscheduler | StdFn::HostSchedGetparam | StdFn::HostSchedGetPriorityMin | StdFn::HostSchedGetPriorityMax | StdFn::HostSchedRrGetInterval | StdFn::HostSchedGetattr | StdFn::HostCapget => Some("Linux read-only process/scheduler query syscall"),
        StdFn::HostUname => Some("Linux uname system information query syscall"),
        StdFn::HostPollOne | StdFn::HostPollMany => Some("blocking Linux readiness syscall (`ppoll`)"),
        StdFn::HostSigsuspend | StdFn::HostSigtimedwait | StdFn::HostPselect | StdFn::HostWaitid => Some("blocking Linux signal-mask/readiness/child-wait syscall"),
        StdFn::HostTgkill | StdFn::HostSigqueue | StdFn::HostTgSigqueue => Some("Linux signal delivery syscall"),
        StdFn::HostSignalfd => Some("Linux signalfd descriptor creation syscall"),
        StdFn::HostXattrGet | StdFn::HostXattrSet | StdFn::HostXattrList | StdFn::HostXattrRemove => Some("Linux descriptor xattr syscall"),
        StdFn::HostInotifyOpen | StdFn::HostInotifyAdd | StdFn::HostInotifyRemove => Some("Linux inotify syscall"),
        StdFn::HostReadv2 | StdFn::HostWritev2 | StdFn::HostPread | StdFn::HostPwrite | StdFn::HostPreadv | StdFn::HostPwritev | StdFn::HostPreadv2 | StdFn::HostPwritev2 | StdFn::HostSplice | StdFn::HostVmsplice | StdFn::HostTee | StdFn::HostFdDup3 | StdFn::HostFdPipe | StdFn::HostFdDup | StdFn::HostFdSync | StdFn::HostFdDataSync | StdFn::HostSeek | StdFn::HostSendfile | StdFn::HostCopyFileRange => Some("Linux descriptor and file I/O syscall"),
        StdFn::HostFallocate | StdFn::HostFadvise64 | StdFn::HostSyncFileRange | StdFn::HostSyncfs | StdFn::HostFlock => Some("Linux file allocation, advisory, and sync syscall"),
        StdFn::Msync | StdFn::Mincore | StdFn::Mlock | StdFn::Munlock => Some("Linux mapped-range sync, residency, and lock syscall"),
        StdFn::HostTimerfdCreate | StdFn::HostTimerfdSettime | StdFn::HostTimerfdGettime => Some("Linux timerfd descriptor and timer state syscall"),
        StdFn::HostEpollOpen | StdFn::HostEpollCtl | StdFn::HostEpollWait | StdFn::HostEpollPwait | StdFn::HostEpollPwait2 => Some("Linux epoll readiness descriptor and blocking readiness wait"),        StdFn::HostMemfdCreate | StdFn::HostMemfdGetSeals | StdFn::HostMemfdAddSeal => Some("Linux memfd IPC syscall"),
        StdFn::HostEventfdOpen => Some("Linux eventfd IPC syscall"),
        StdFn::HostPidfdOpen | StdFn::HostPidfdSendSignal => Some("Linux pidfd process syscall"),
        StdFn::HostSocketOpen | StdFn::HostSocketOpen6 | StdFn::HostSocketError | StdFn::HostSocketDisconnect | StdFn::HostSocketConnect | StdFn::HostSocketBind | StdFn::HostSocketConnect6 | StdFn::HostSocketMulticast | StdFn::HostSocketBind6 | StdFn::HostSocketListen | StdFn::HostSocketShutdown | StdFn::HostSocketNonblocking | StdFn::HostSocketLocal | StdFn::HostSocketPeer | StdFn::HostSocketAccept | StdFn::HostSocketPair | StdFn::HostSocketOption | StdFn::HostSocketTimeout | StdFn::HostSocketMulticastInterface | StdFn::HostSocketIpOption | StdFn::HostSocketSend | StdFn::HostSocketSendTo | StdFn::HostSocketRecvFrom | StdFn::HostSocketRecv => Some("blocking network socket syscall"),
        StdFn::ClockNs => Some("OS clock syscall (`clock_ns`)"),
        StdFn::Exit => Some("process termination syscall (`exit`)"),
        _ => None,
    }
}

fn check_irq_expr(
    e: &SirExpr,
    fn_name: &str,
    span: Span,
    irq_safe_fns: &HashSet<String>,
    callees_out: &mut Vec<String>,
) -> Result<(), Diagnostic> {
    match e {
        SirExpr::ParReduce { .. } => {
            return Err(Diagnostic::error(
                "E0509",
                format!("`irq_safe fn {fn_name}` cannot spawn worker threads via `par_reduce`"),
                span,
                "thread spawning is forbidden in interrupt context",
            )
            .with_why(
                "Interrupt handlers execute with preemption/interrupts masked and cannot invoke `clone` or wait on worker threads.",
            )
            .with_fix("use bounded sequential or SIMD operations inside `irq_safe fn`"));
        }
        SirExpr::StdCall { func, args } => {
            if let Some(reason) = std_fn_irq_violation(*func) {
                return Err(Diagnostic::error(
                    "E0509",
                    format!("`irq_safe fn {fn_name}` performs forbidden operation: {reason}"),
                    span,
                    "not interrupt-safe",
                )
                .with_why(
                    "Functions marked `irq_safe` are statically proven free of allocations, blocking syscalls, I/O, and unbounded waits.",
                )
                .with_fix(
                    "pre-allocate buffers outside the ISR and restrict `irq_safe fn` to MMIO, registers, slices, atomics, and pure arithmetic",
                ));
            }
            for a in args {
                check_irq_expr(a, fn_name, span, irq_safe_fns, callees_out)?;
            }
        }
        SirExpr::Call { func_name, args } => {
            if !irq_safe_fns.contains(func_name) {
                return Err(Diagnostic::error(
                    "E0509",
                    format!(
                        "`irq_safe fn {fn_name}` calls non-`irq_safe` function `{func_name}`"
                    ),
                    span,
                    format!("`{func_name}` is not marked `irq_safe`"),
                )
                .with_why(
                    "`irq_safe` is a transitive static capability across the call graph: every callee of an ISR must also be proven `irq_safe`.",
                )
                .with_fix(format!("mark `irq_safe fn {func_name}(...)`")));
            }
            if !callees_out.contains(func_name) {
                callees_out.push(func_name.clone());
            }
            for a in args {
                check_irq_expr(a, fn_name, span, irq_safe_fns, callees_out)?;
            }
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a)
        | SirExpr::Index { idx: a, .. } => {
            check_irq_expr(a, fn_name, span, irq_safe_fns, callees_out)?;
        }
        SirExpr::SafeGetOr { idx, fallback, .. } => {
            check_irq_expr(idx, fn_name, span, irq_safe_fns, callees_out)?;
            check_irq_expr(fallback, fn_name, span, irq_safe_fns, callees_out)?;
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            check_irq_expr(lhs, fn_name, span, irq_safe_fns, callees_out)?;
            check_irq_expr(rhs, fn_name, span, irq_safe_fns, callees_out)?;
        }
        SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c }
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            check_irq_expr(a, fn_name, span, irq_safe_fns, callees_out)?;
            check_irq_expr(b, fn_name, span, irq_safe_fns, callees_out)?;
            check_irq_expr(c, fn_name, span, irq_safe_fns, callees_out)?;
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                check_irq_expr(b, fn_name, span, irq_safe_fns, callees_out)?;
            }
            check_irq_expr(index, fn_name, span, irq_safe_fns, callees_out)?;
        }
        SirExpr::ArrayLit { elems, .. } | SirExpr::StructLit { fields: elems, .. } => {
            for el in elems {
                check_irq_expr(el, fn_name, span, irq_safe_fns, callees_out)?;
            }
        }
        SirExpr::ArrayRepeat { val, .. } => {
            check_irq_expr(val, fn_name, span, irq_safe_fns, callees_out)?;
        }
        _ => {}
    }
    Ok(())
}

fn check_irq_stmts(
    stmts: &[SirStmt],
    fn_name: &str,
    span: Span,
    irq_safe_fns: &HashSet<String>,
    callees_out: &mut Vec<String>,
) -> Result<(), Diagnostic> {
    for s in stmts {
        match s {
            SirStmt::Let { init: e, .. }
            | SirStmt::Assign { val: e, .. }
            | SirStmt::Expr(e)
            | SirStmt::FieldAssign { val: e, .. }
            | SirStmt::Prefetch { idx: e, .. } => {
                check_irq_expr(e, fn_name, span, irq_safe_fns, callees_out)?;
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                check_irq_expr(idx, fn_name, span, irq_safe_fns, callees_out)?;
                check_irq_expr(val, fn_name, span, irq_safe_fns, callees_out)?;
            }
            SirStmt::Return(Some(e)) => {
                check_irq_expr(e, fn_name, span, irq_safe_fns, callees_out)?;
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                check_irq_expr(cond, fn_name, span, irq_safe_fns, callees_out)?;
                check_irq_stmts(then_body, fn_name, span, irq_safe_fns, callees_out)?;
                check_irq_stmts(else_body, fn_name, span, irq_safe_fns, callees_out)?;
            }
            SirStmt::While { cond, body } => {
                check_irq_expr(cond, fn_name, span, irq_safe_fns, callees_out)?;
                check_irq_stmts(body, fn_name, span, irq_safe_fns, callees_out)?;
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                check_irq_expr(start, fn_name, span, irq_safe_fns, callees_out)?;
                check_irq_expr(end, fn_name, span, irq_safe_fns, callees_out)?;
                check_irq_stmts(body, fn_name, span, irq_safe_fns, callees_out)?;
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                check_irq_expr(scrut, fn_name, span, irq_safe_fns, callees_out)?;
                for (_, cb) in cases {
                    check_irq_stmts(cb, fn_name, span, irq_safe_fns, callees_out)?;
                }
                check_irq_stmts(default_body, fn_name, span, irq_safe_fns, callees_out)?;
            }
            SirStmt::TailCallSelf { args } => {
                callees_out.push(fn_name.to_string());
                for a in args {
                    check_irq_expr(a, fn_name, span, irq_safe_fns, callees_out)?;
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    check_irq_stmts(&b.stmts, fn_name, span, irq_safe_fns, callees_out)?;
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => {
                            check_irq_expr(cond, fn_name, span, irq_safe_fns, callees_out)?;
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            check_irq_expr(e, fn_name, span, irq_safe_fns, callees_out)?;
                        }
                        _ => {}
                    }
                }
            }
            SirStmt::SimdVecLoop { .. }
            | SirStmt::Return(None)
            | SirStmt::Break
            | SirStmt::Continue => {}
        }
    }
    Ok(())
}

fn collect_all_callees_expr(e: &SirExpr, self_name: &str, out: &mut Vec<String>) {
    match e {
        SirExpr::Call { func_name, args } => {
            if !out.contains(func_name) {
                out.push(func_name.clone());
            }
            for a in args {
                collect_all_callees_expr(a, self_name, out);
            }
        }
        SirExpr::StdCall { args, .. }
        | SirExpr::ArrayLit { elems: args, .. }
        | SirExpr::StructLit { fields: args, .. } => {
            for a in args {
                collect_all_callees_expr(a, self_name, out);
            }
        }
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a)
        | SirExpr::Index { idx: a, .. }
        | SirExpr::ArrayRepeat { val: a, .. } => collect_all_callees_expr(a, self_name, out),
        SirExpr::SafeGetOr { idx, fallback, .. } => {
            collect_all_callees_expr(idx, self_name, out);
            collect_all_callees_expr(fallback, self_name, out);
        }
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => {
            collect_all_callees_expr(lhs, self_name, out);
            collect_all_callees_expr(rhs, self_name, out);
        }
        SirExpr::Clamp(a, b, c)
        | SirExpr::Fma { a, b, c }
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => {
            collect_all_callees_expr(a, self_name, out);
            collect_all_callees_expr(b, self_name, out);
            collect_all_callees_expr(c, self_name, out);
        }
        SirExpr::Lea { base, index, .. } => {
            if let Some(b) = base {
                collect_all_callees_expr(b, self_name, out);
            }
            collect_all_callees_expr(index, self_name, out);
        }
        SirExpr::ParReduce {
            start,
            end,
            init,
            body_expr,
            ..
        } => {
            collect_all_callees_expr(start, self_name, out);
            collect_all_callees_expr(end, self_name, out);
            collect_all_callees_expr(init, self_name, out);
            collect_all_callees_expr(body_expr, self_name, out);
        }
        _ => {}
    }
}

pub fn collect_all_callees_stmts(stmts: &[SirStmt], self_name: &str, out: &mut Vec<String>) {
    for s in stmts {
        match s {
            SirStmt::Let { init: e, .. }
            | SirStmt::Assign { val: e, .. }
            | SirStmt::Expr(e)
            | SirStmt::FieldAssign { val: e, .. }
            | SirStmt::Prefetch { idx: e, .. }
            | SirStmt::Return(Some(e)) => collect_all_callees_expr(e, self_name, out),
            SirStmt::IndexAssign { idx, val, .. } => {
                collect_all_callees_expr(idx, self_name, out);
                collect_all_callees_expr(val, self_name, out);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_all_callees_expr(cond, self_name, out);
                collect_all_callees_stmts(then_body, self_name, out);
                collect_all_callees_stmts(else_body, self_name, out);
            }
            SirStmt::While { cond, body } => {
                collect_all_callees_expr(cond, self_name, out);
                collect_all_callees_stmts(body, self_name, out);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                collect_all_callees_expr(start, self_name, out);
                collect_all_callees_expr(end, self_name, out);
                collect_all_callees_stmts(body, self_name, out);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                collect_all_callees_expr(scrut, self_name, out);
                for (_, cb) in cases {
                    collect_all_callees_stmts(cb, self_name, out);
                }
                collect_all_callees_stmts(default_body, self_name, out);
            }
            SirStmt::TailCallSelf { args } => {
                if !out.contains(&self_name.to_string()) {
                    out.push(self_name.to_string());
                }
                for a in args {
                    collect_all_callees_expr(a, self_name, out);
                }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    collect_all_callees_stmts(&b.stmts, self_name, out);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => {
                            collect_all_callees_expr(cond, self_name, out);
                        }
                        SirCfgTerm::Return(Some(e)) => {
                            collect_all_callees_expr(e, self_name, out);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// Verifies all `irq_safe fn` declarations in `funcs` (`E0509`: no allocations, no syscalls/I/O,
/// no thread spawning, transitive `irq_safe` callees, and zero direct/mutual recursion).
pub fn verify_all_irq_safe_functions(
    funcs: &[SirFunc],
    irq_safe_names: &HashSet<String>,
) -> Result<(), Diagnostic> {
    if irq_safe_names.is_empty() {
        return Ok(());
    }
    let mut call_graph: HashMap<String, (Span, Vec<String>)> = HashMap::new();
    for f in funcs {
        if irq_safe_names.contains(&f.name) {
            let mut callees = Vec::new();
            check_irq_stmts(&f.body, &f.name, f.span, irq_safe_names, &mut callees)?;
            call_graph.insert(f.name.clone(), (f.span, callees));
        }
    }

    // Prove call subgraph of `irq_safe` functions is strictly acyclic (zero unbounded stack recursion!)
    for start_name in irq_safe_names {
        if let Some(cycle) = find_call_cycle(start_name, &call_graph) {
            let span = call_graph
                .get(start_name)
                .map(|(sp, _)| *sp)
                .unwrap_or_else(|| Span::new(0, 1));
            return Err(Diagnostic::error(
                "E0509",
                format!(
                    "`irq_safe fn {start_name}` has recursive call cycle `{}`",
                    cycle.join(" -> ")
                ),
                span,
                "recursion is forbidden in `irq_safe` interrupt handlers",
            )
            .with_why(
                "Kernel and bare-metal interrupt stacks are fixed-size (typically 4 KB–16 KB); recursion makes worst-case ISR stack usage unbounded.",
            )
            .with_fix("replace recursion with a bounded loop inside `irq_safe fn`"));
        }
    }
    Ok(())
}

/// Iterative cycle finder for the `irq_safe` call graph. Non-recursive (avoids
/// stack overflow on deep call chains) and O(V+E): colors nodes white/gray/black
/// and detects a back edge to a gray node, returning the cycle path.
fn find_call_cycle(
    start: &str,
    graph: &HashMap<String, (Span, Vec<String>)>,
) -> Option<Vec<String>> {
    struct Frame<'a> {
        callees: std::slice::Iter<'a, String>,
    }
    let mut color: HashMap<String, u8> = HashMap::new(); // 0=white, 1=gray, 2=black
    let mut path: Vec<String> = Vec::new(); // gray nodes on the current DFS path
    let Some((_, start_callees)) = graph.get(start) else {
        return None;
    };
    color.insert(start.to_string(), 1);
    path.push(start.to_string());
    let mut stack: Vec<Frame> = vec![Frame {
        callees: start_callees.iter(),
    }];
    while let Some(frame) = stack.last_mut() {
        if let Some(next) = frame.callees.next() {
            let next = next.clone();
            match color.get(&next).copied().unwrap_or(0) {
                1 => {
                    // Back edge: `next` is already gray on the current path.
                    if let Some(pos) = path.iter().position(|x| x == &next) {
                        let mut cyc = path[pos..].to_vec();
                        cyc.push(next.clone());
                        return Some(cyc);
                    }
                    return Some(vec![next.clone(), next.clone()]);
                }
                0 => {
                    color.insert(next.clone(), 1);
                    path.push(next.clone());
                    match graph.get(&next) {
                        Some((_, cs)) => {
                            stack.push(Frame { callees: cs.iter() });
                        }
                        None => {
                            // Dead end (not an irq_safe callee): no cycle through it.
                            color.insert(next.clone(), 2);
                            path.pop();
                        }
                    }
                }
                _ => {}
            }
        } else {
            // Frame exhausted: mark black and backtrack.
            color.insert(path.pop().unwrap_or_default(), 2);
            stack.pop();
        }
    }
    None
}

/// Computes the exact worst-case stack byte bound for `target_fn` across the static call DAG
/// (`@max_stack_bytes("fn")`), rejecting direct or mutual recursion with `E0510`!
pub fn compute_max_stack_bytes(
    funcs: &[SirFunc],
    target_fn: &str,
    target_os: TargetOs,
    span: Span,
) -> Result<i64, Diagnostic> {
    let fn_map: HashMap<&str, &SirFunc> = funcs.iter().map(|f| (f.name.as_str(), f)).collect();
    if !fn_map.contains_key(target_fn) {
        return Err(Diagnostic::error(
            "E0510",
            format!("`@max_stack_bytes` references unknown function `{target_fn}`"),
            span,
            "function not declared before `@max_stack_bytes`",
        )
        .with_fix(format!(
            "declare `fn {target_fn}(...)` above `@max_stack_bytes(\"{target_fn}\")`"
        )));
    }

    fn dfs_stack<'a>(
        cur: &'a str,
        fn_map: &HashMap<&'a str, &'a SirFunc>,
        target_os: TargetOs,
        visiting: &mut Vec<&'a str>,
        memo: &mut HashMap<&'a str, i64>,
        span: Span,
    ) -> Result<i64, Diagnostic> {
        if let Some(pos) = visiting.iter().position(|x| *x == cur) {
            let mut cyc: Vec<&str> = visiting[pos..].to_vec();
            cyc.push(cur);
            return Err(Diagnostic::error(
                "E0510",
                format!(
                    "cannot prove bounded `@max_stack_bytes`: recursive call cycle `{}`",
                    cyc.join(" -> ")
                ),
                span,
                "unbounded stack due to recursion",
            )
            .with_why(
                "Static stack-depth certification requires a strictly acyclic call graph (DAG) so worst-case stack bytes are finite.",
            )
            .with_fix("refactor the recursive call cycle into an iterative loop"));
        }
        if let Some(&cached) = memo.get(cur) {
            return Ok(cached);
        }
        let Some(&f) = fn_map.get(cur) else {
            return Ok(16);
        };

        let plan = allocate_registers_and_frame(f, target_os);
        // Hardware ABI frame contribution:
        // `call` pushes 8B return address + `push rbp` (8B) + callee-saved GPRs (`8B * N`) + `frame_bytes`
        let saved_regs_bytes = (plan.used_callee_saved.len() as i64) * 8;
        let rbp_and_ret = if plan.shrink_wrapped_prologue {
            8 // leaf without rbp push: only 8B `call` return address
        } else {
            16 // 8B `call` return address + 8B `push rbp`
        };
        let own_bytes = rbp_and_ret + saved_regs_bytes + i64::from(plan.frame_bytes);

        let mut callees = Vec::new();
        collect_all_callees_stmts(&f.body, &f.name, &mut callees);

        visiting.push(cur);
        let mut max_callee = 0i64;
        for c in &callees {
            if let Some((&ck, _)) = fn_map.get_key_value(c.as_str()) {
                let cb = dfs_stack(ck, fn_map, target_os, visiting, memo, span)?;
                if cb > max_callee {
                    max_callee = cb;
                }
            }
        }
        visiting.pop();

        let total = own_bytes + max_callee;
        memo.insert(cur, total);
        Ok(total)
    }

    let mut visiting = Vec::new();
    let mut memo = HashMap::new();
    dfs_stack(target_fn, &fn_map, target_os, &mut visiting, &mut memo, span)
}
