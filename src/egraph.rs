use std::collections::HashMap;

use crate::ast::{
    BinOp, Interval, SirCfgTerm, SirExpr, SirFunc, SirStmt, SuperoptReport, UnaryOp,
};
use crate::cpu::CpuFeatures;

/// Cranelift-inspired Equality Saturation E-Graph Mid-End (`src/egraph.rs`).
///
/// Eliminates the classic compiler phase-ordering problem by simultaneously representing
/// all algebraically equivalent forms (`a * 3 + 1`, `(a << 1) + a + 1`, `lea [a + a*2 + 1]`,
/// `~a & b` vs `andn(a, b)`, `x * y + z` vs `fma(x, y, z)`) inside equivalence classes (`EClass`)
/// and extracting the globally minimum-cost machine tree according to `CpuFeatures`!
pub type EClassId = usize;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ENode {
    Int(i64),
    FloatBits(u64),
    Bool(bool),
    Var(usize),
    Unary(UnaryOp, EClassId),
    Bin(BinOp, EClassId, EClassId),
    FloatBin(BinOp, EClassId, EClassId, bool),
    Fma(EClassId, EClassId, EClassId),
    AndNot(EClassId, EClassId),
    Blsr(EClassId),
    Blsi(EClassId),
    Popcnt(EClassId),
    Abs(EClassId),
    Min(EClassId, EClassId),
    Max(EClassId, EClassId),
    Lea {
        base: Option<EClassId>,
        index: EClassId,
        scale: u8,
        disp: i32,
    },
    Opaque(usize), // Non-pure or complex subexpression preserved losslessly by index
}

#[derive(Debug, Clone)]
struct EClass {
    nodes: Vec<ENode>,
}

pub struct EGraph {
    parents: Vec<EClassId>,
    classes: Vec<EClass>,
    memo: HashMap<ENode, EClassId>,
    opaques: Vec<SirExpr>,
}

impl Default for EGraph {
    fn default() -> Self {
        Self::new()
    }
}

impl EGraph {
    pub fn new() -> Self {
        Self {
            parents: Vec::new(),
            classes: Vec::new(),
            memo: HashMap::new(),
            opaques: Vec::new(),
        }
    }

    pub fn find(&self, mut id: EClassId) -> EClassId {
        while self.parents[id] != id {
            id = self.parents[id];
        }
        id
    }

    fn canonicalize(&self, node: &ENode) -> ENode {
        match node {
            ENode::Unary(op, c) => ENode::Unary(*op, self.find(*c)),
            ENode::Bin(op, a, b) => {
                let (mut ca, mut cb) = (self.find(*a), self.find(*b));
                if matches!(
                    op,
                    BinOp::Add | BinOp::Mul | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Eq | BinOp::Ne
                ) && ca > cb
                {
                    std::mem::swap(&mut ca, &mut cb);
                }
                ENode::Bin(*op, ca, cb)
            }
            ENode::FloatBin(op, a, b, fm) => {
                ENode::FloatBin(*op, self.find(*a), self.find(*b), *fm)
            }
            ENode::Fma(a, b, c) => ENode::Fma(self.find(*a), self.find(*b), self.find(*c)),
            ENode::AndNot(a, b) => ENode::AndNot(self.find(*a), self.find(*b)),
            ENode::Blsr(a) => ENode::Blsr(self.find(*a)),
            ENode::Blsi(a) => ENode::Blsi(self.find(*a)),
            ENode::Popcnt(a) => ENode::Popcnt(self.find(*a)),
            ENode::Abs(a) => ENode::Abs(self.find(*a)),
            ENode::Min(a, b) => {
                let (mut ca, mut cb) = (self.find(*a), self.find(*b));
                if ca > cb {
                    std::mem::swap(&mut ca, &mut cb);
                }
                ENode::Min(ca, cb)
            }
            ENode::Max(a, b) => {
                let (mut ca, mut cb) = (self.find(*a), self.find(*b));
                if ca > cb {
                    std::mem::swap(&mut ca, &mut cb);
                }
                ENode::Max(ca, cb)
            }
            ENode::Lea {
                base,
                index,
                scale,
                disp,
            } => ENode::Lea {
                base: base.map(|x| self.find(x)),
                index: self.find(*index),
                scale: *scale,
                disp: *disp,
            },
            leaf => leaf.clone(),
        }
    }

    pub fn add(&mut self, node: ENode) -> EClassId {
        let canon = self.canonicalize(&node);
        if let Some(&existing) = self.memo.get(&canon) {
            return self.find(existing);
        }
        let id = self.classes.len();
        self.parents.push(id);
        self.classes.push(EClass {
            nodes: vec![canon.clone()],
        });
        self.memo.insert(canon, id);
        id
    }

    pub fn union(&mut self, a: EClassId, b: EClassId) -> bool {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            return false;
        }
        self.parents[rb] = ra;
        let b_nodes = std::mem::take(&mut self.classes[rb].nodes);
        for n in b_nodes {
            if !self.classes[ra].nodes.contains(&n) {
                self.classes[ra].nodes.push(n);
            }
        }
        true
    }

    pub fn rebuild(&mut self) -> Vec<EClassId> {
        let mut new_memo = HashMap::with_capacity(self.memo.len());
        // Classes whose canonical node set changed during this rebuild — the
        // recycling engine feeds these back as the next iteration's work set.
        let mut dirty: Vec<EClassId> = Vec::new();
        for cid in 0..self.classes.len() {
            if self.find(cid) != cid {
                continue;
            }
            let old = std::mem::take(&mut self.classes[cid].nodes);
            let mut dedup = Vec::with_capacity(old.len());
            for n in &old {
                let cn = self.canonicalize(n);
                new_memo.insert(cn.clone(), cid);
                if !dedup.contains(&cn) {
                    dedup.push(cn);
                }
            }
            if old != dedup {
                dirty.push(cid);
            }
            self.classes[cid].nodes = dedup;
        }
        self.memo = new_memo;
        dirty
    }

    pub fn insert_sir(&mut self, expr: &SirExpr) -> EClassId {
        match expr {
            SirExpr::Int(v) => self.add(ENode::Int(*v)),
            SirExpr::FloatBits(b) => self.add(ENode::FloatBits(*b)),
            SirExpr::Bool(b) => self.add(ENode::Bool(*b)),
            SirExpr::Var(s) => self.add(ENode::Var(*s)),
            SirExpr::Unary { op, expr: inner } => {
                let c = self.insert_sir(inner);
                self.add(ENode::Unary(*op, c))
            }
            SirExpr::Binary { op, lhs, rhs, .. }
                if !matches!(op, BinOp::And | BinOp::Or | BinOp::Div | BinOp::Rem | BinOp::SafeDiv) =>
            {
                let l = self.insert_sir(lhs);
                let r = self.insert_sir(rhs);
                self.add(ENode::Bin(*op, l, r))
            }
            SirExpr::FloatBin {
                op,
                lhs,
                rhs,
                fast_math,
            } => {
                let l = self.insert_sir(lhs);
                let r = self.insert_sir(rhs);
                self.add(ENode::FloatBin(*op, l, r, *fast_math))
            }
            SirExpr::Fma { a, b, c } => {
                let ea = self.insert_sir(a);
                let eb = self.insert_sir(b);
                let ec = self.insert_sir(c);
                self.add(ENode::Fma(ea, eb, ec))
            }
            SirExpr::AndNot(a, b) => {
                let ea = self.insert_sir(a);
                let eb = self.insert_sir(b);
                self.add(ENode::AndNot(ea, eb))
            }
            SirExpr::Blsr(a) => {
                let ea = self.insert_sir(a);
                self.add(ENode::Blsr(ea))
            }
            SirExpr::Blsi(a) => {
                let ea = self.insert_sir(a);
                self.add(ENode::Blsi(ea))
            }
            SirExpr::Popcnt(a) => {
                let ea = self.insert_sir(a);
                self.add(ENode::Popcnt(ea))
            }
            SirExpr::Abs(a) => {
                let ea = self.insert_sir(a);
                self.add(ENode::Abs(ea))
            }
            SirExpr::Min(a, b) => {
                let ea = self.insert_sir(a);
                let eb = self.insert_sir(b);
                self.add(ENode::Min(ea, eb))
            }
            SirExpr::Max(a, b) => {
                let ea = self.insert_sir(a);
                let eb = self.insert_sir(b);
                self.add(ENode::Max(ea, eb))
            }
            SirExpr::Lea {
                base,
                index,
                scale,
                disp,
            } => {
                let eb = base.as_ref().map(|x| self.insert_sir(x));
                let ei = self.insert_sir(index);
                self.add(ENode::Lea {
                    base: eb,
                    index: ei,
                    scale: *scale,
                    disp: *disp,
                })
            }
            other => {
                let oid = self.opaques.len();
                self.opaques.push(other.clone());
                self.add(ENode::Opaque(oid))
            }
        }
    }

    fn const_int_in_class(&self, id: EClassId) -> Option<i64> {
        let cid = self.find(id);
        for n in &self.classes[cid].nodes {
            if let ENode::Int(v) = n {
                return Some(*v);
            }
        }
        None
    }

    /// Runs bounded Equality Saturation (`max_iters` rounds) populating all equivalent
    /// algebraic, BMI1/BMI2, 3-operand LEA, and FMA representations simultaneously!
    pub fn saturate(&mut self, cpu: &CpuFeatures, max_iters: usize) -> usize {
        let mut unions = 0usize;
        // Recycling (egg-style incremental saturation): each iteration re-applies
        // rewrite rules only to classes whose node set changed since the last
        // rebuild, instead of re-scanning the entire e-graph. Cost becomes
        // proportional to actual merges/canonicalization changes, so a large
        // rule library stays cheap. The first iteration processes every root
        // class; later iterations process only the recycled dirty set.
        let mut dirty: Vec<EClassId> = (0..self.classes.len())
            .filter(|c| self.find(*c) == *c)
            .collect();
        for _ in 0..max_iters {
            if self.classes.len() > 512 {
                break;
            }
            if dirty.is_empty() {
                break;
            }
            let mut pending: Vec<(EClassId, ENode)> = Vec::new();

            for &cid in &dirty {
                if self.find(cid) != cid {
                    continue;
                }
                let snapshot = self.classes[cid].nodes.clone();
                for node in &snapshot {
                    match *node {
                        // Constant folding + algebraic identities
                        ENode::Bin(op, a, b) => {
                            let ca = self.const_int_in_class(a);
                            let cb = self.const_int_in_class(b);
                            if let (Some(va), Some(vb)) = (ca, cb) {
                                let folded = match op {
                                    BinOp::Add => Some(ENode::Int(va.wrapping_add(vb))),
                                    BinOp::Sub => Some(ENode::Int(va.wrapping_sub(vb))),
                                    BinOp::Mul => Some(ENode::Int(va.wrapping_mul(vb))),
                                    BinOp::BitAnd => Some(ENode::Int(va & vb)),
                                    BinOp::BitOr => Some(ENode::Int(va | vb)),
                                    BinOp::BitXor => Some(ENode::Int(va ^ vb)),
                                    BinOp::Shl if (0..64).contains(&vb) => {
                                        Some(ENode::Int(va.wrapping_shl(vb as u32)))
                                    }
                                    BinOp::Shr if (0..64).contains(&vb) => {
                                        Some(ENode::Int(va.wrapping_shr(vb as u32)))
                                    }
                                    _ => None,
                                };
                                if let Some(fnod) = folded {
                                    pending.push((cid, fnod));
                                    continue;
                                }
                            }

                            let ra = self.find(a);
                            let rb = self.find(b);

                            match op {
                                BinOp::Add => {
                                    if cb == Some(0) {
                                        self. copy_class_into(ra, cid, &mut pending);
                                    }
                                    if ca == Some(0) {
                                        self.copy_class_into(rb, cid, &mut pending);
                                    }
                                    // Sign normalization: merge `x + (-y)` with `x - y`,
                                    // and `(-x) + y` with `y - x` (lets Sub rules fire).
                                    for an in &self.classes[ra].nodes {
                                        if let ENode::Unary(UnaryOp::Neg, z) = *an {
                                            pending.push((
                                                cid,
                                                ENode::Bin(BinOp::Sub, rb, self.find(z)),
                                            ));
                                        }
                                    }
                                    for bn in &self.classes[rb].nodes {
                                        if let ENode::Unary(UnaryOp::Neg, z) = *bn {
                                            pending.push((
                                                cid,
                                                ENode::Bin(BinOp::Sub, ra, self.find(z)),
                                            ));
                                        }
                                    }
                                    if ra == rb {
                                        // x + x == x << 1 == lea [x*2]
                                        let one = self.const_node_pending(1);
                                        let _ = one;
                                        pending.push((
                                            cid,
                                            ENode::Lea {
                                                base: None,
                                                index: ra,
                                                scale: 2,
                                                disp: 0,
                                            },
                                        ));
                                    }
                                    // `base + (idx * scale)` or `base + disp32` -> 3-operand LEA!
                                    if let Some(d) = cb.and_then(|v| i32::try_from(v).ok()) {
                                        for an in &self.classes[ra].nodes {
                                            if let ENode::Lea {
                                                base,
                                                index,
                                                scale,
                                                disp,
                                            } = *an
                                            {
                                                if let Some(nd) = disp.checked_add(d) {
                                                    pending.push((
                                                        cid,
                                                        ENode::Lea {
                                                            base,
                                                            index,
                                                            scale,
                                                            disp: nd,
                                                        },
                                                    ));
                                                }
                                            }
                                        }
                                        pending.push((
                                            cid,
                                            ENode::Lea {
                                                base: None,
                                                index: ra,
                                                scale: 1,
                                                disp: d,
                                            },
                                        ));
                                    }
                                    // `x + (y * {2,4,8})` -> `lea [x + y*scale]`
                                    for bn in &self.classes[rb].nodes {
                                        if let ENode::Lea {
                                            base: None,
                                            index,
                                            scale,
                                            disp,
                                        } = *bn
                                        {
                                            pending.push((
                                                cid,
                                                ENode::Lea {
                                                    base: Some(ra),
                                                    index,
                                                    scale,
                                                    disp,
                                                },
                                            ));
                                        }
                                    }
                                    for an in &self.classes[ra].nodes {
                                        if let ENode::Lea {
                                            base: None,
                                            index,
                                            scale,
                                            disp,
                                        } = *an
                                        {
                                            pending.push((
                                                cid,
                                                ENode::Lea {
                                                    base: Some(rb),
                                                    index,
                                                    scale,
                                                    disp,
                                                },
                                            ));
                                        }
                                    }
                                }
                                BinOp::Sub => {
                                    if cb == Some(0) {
                                        self.copy_class_into(ra, cid, &mut pending);
                                    }
                                    // `0 - x -> -x` (sign normalization)
                                    if ca == Some(0) {
                                        pending.push((cid, ENode::Unary(UnaryOp::Neg, rb)));
                                    }
                                    if ra == rb {
                                        pending.push((cid, ENode::Int(0)));
                                    }
                                    if let Some(d) = cb.and_then(|v| v.checked_neg()).and_then(|v| i32::try_from(v).ok()) {
                                        pending.push((
                                            cid,
                                            ENode::Lea {
                                                base: None,
                                                index: ra,
                                                scale: 1,
                                                disp: d,
                                            },
                                        ));
                                    }
                                }
                                BinOp::Mul => {
                                    if cb == Some(0) || ca == Some(0) {
                                        pending.push((cid, ENode::Int(0)));
                                    }
                                    if cb == Some(1) {
                                        self.copy_class_into(ra, cid, &mut pending);
                                    }
                                    if ca == Some(1) {
                                        self.copy_class_into(rb, cid, &mut pending);
                                    }
                                    // Strength reduction into LEA `{2, 3, 4, 5, 8, 9}`!
                                    for (var_c, k_opt) in [(ra, cb), (rb, ca)] {
                                        if let Some(k) = k_opt {
                                            match k {
                                                2 | 4 | 8 => pending.push((
                                                    cid,
                                                    ENode::Lea {
                                                        base: None,
                                                        index: var_c,
                                                        scale: k as u8,
                                                        disp: 0,
                                                    },
                                                )),
                                                3 | 5 | 9 => pending.push((
                                                    cid,
                                                    ENode::Lea {
                                                        base: Some(var_c),
                                                        index: var_c,
                                                        scale: (k - 1) as u8,
                                                        disp: 0,
                                                    },
                                                )),
                                                _ => {}
                                            }
                                        }
                                    }
                                }
                                BinOp::BitXor => {
                                    if ra == rb {
                                        pending.push((cid, ENode::Int(0)));
                                    }
                                    if cb == Some(0) {
                                        self.copy_class_into(ra, cid, &mut pending);
                                    }
                                    // `(x ^ y) ^ y -> x`. BitXor is commutative and its
                                    // operands are canonicalized (swapped by id), so the
                                    // inner `(x ^ y)` may sit on either side of the
                                    // outer node. Check both operand classes for the
                                    // inner pattern and match against the other operand.
                                    for (side, other) in [(ra, rb), (rb, ra)] {
                                        for an in &self.classes[side].nodes {
                                            if let ENode::Bin(BinOp::BitXor, x, y) = *an {
                                                if self.find(y) == other {
                                                    self.copy_class_into(
                                                        self.find(x),
                                                        cid,
                                                        &mut pending,
                                                    );
                                                } else if self.find(x) == other {
                                                    self.copy_class_into(
                                                        self.find(y),
                                                        cid,
                                                        &mut pending,
                                                    );
                                                }
                                            }
                                        }
                                    }
                                }
                                BinOp::BitAnd => {
                                    if ra == rb {
                                        self.copy_class_into(ra, cid, &mut pending);
                                    }
                                    // Identity / all-ones: `x & 0 -> 0`, `x & -1 -> x`
                                    if cb == Some(0) || ca == Some(0) {
                                        pending.push((cid, ENode::Int(0)));
                                    }
                                    if cb == Some(-1) {
                                        self.copy_class_into(ra, cid, &mut pending);
                                    }
                                    if ca == Some(-1) {
                                        self.copy_class_into(rb, cid, &mut pending);
                                    }
                                    // BMI1 Synthesis inside the E-graph!
                                    // `~x & y -> AndNot(x, y)`
                                    for an in &self.classes[ra].nodes {
                                        if let ENode::Unary(UnaryOp::BitNot, x) = *an {
                                            pending.push((cid, ENode::AndNot(self.find(x), rb)));
                                        }
                                        if let ENode::Unary(UnaryOp::Neg, x) = *an {
                                            if self.find(x) == rb {
                                                pending.push((cid, ENode::Blsi(rb)));
                                            }
                                        }
                                        if let ENode::Lea {
                                            base: None,
                                            index,
                                            scale: 1,
                                            disp: -1,
                                        } = *an
                                        {
                                            if self.find(index) == rb {
                                                pending.push((cid, ENode::Blsr(rb)));
                                            }
                                        }
                                    }
                                    for bn in &self.classes[rb].nodes {
                                        if let ENode::Unary(UnaryOp::BitNot, x) = *bn {
                                            pending.push((cid, ENode::AndNot(self.find(x), ra)));
                                        }
                                        if let ENode::Unary(UnaryOp::Neg, x) = *bn {
                                            if self.find(x) == ra {
                                                pending.push((cid, ENode::Blsi(ra)));
                                            }
                                        }
                                        if let ENode::Lea {
                                            base: None,
                                            index,
                                            scale: 1,
                                            disp: -1,
                                        } = *bn
                                        {
                                            if self.find(index) == ra {
                                                pending.push((cid, ENode::Blsr(ra)));
                                            }
                                        }
                                    }
                                }
                                BinOp::BitOr => {
                                    if ra == rb {
                                        self.copy_class_into(ra, cid, &mut pending);
                                    }
                                    // Identity / all-ones: `x | 0 -> x`, `x | -1 -> -1`
                                    if cb == Some(0) {
                                        self.copy_class_into(ra, cid, &mut pending);
                                    }
                                    if ca == Some(0) {
                                        self.copy_class_into(rb, cid, &mut pending);
                                    }
                                    if cb == Some(-1) || ca == Some(-1) {
                                        pending.push((cid, ENode::Int(-1)));
                                    }
                                    // Absorption `(x & y) | AndNot(y, x) -> x`
                                    for an in &self.classes[ra].nodes {
                                        if let ENode::Bin(BinOp::BitAnd, x, y) = *an {
                                            for bn in &self.classes[rb].nodes {
                                                if let ENode::AndNot(ny, nx) = *bn {
                                                    if self.find(nx) == self.find(x)
                                                        && self.find(ny) == self.find(y)
                                                    {
                                                        self.copy_class_into(
                                                            self.find(x),
                                                            cid,
                                                            &mut pending,
                                                        );
                                                    } else if self.find(nx) == self.find(y)
                                                        && self.find(ny) == self.find(x)
                                                    {
                                                        self.copy_class_into(
                                                            self.find(y),
                                                            cid,
                                                            &mut pending,
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                BinOp::Shl => {
                                    if cb == Some(0) {
                                        self.copy_class_into(ra, cid, &mut pending);
                                    }
                                    // Strength reduction: x << {1,2,3} -> LEA [x * {2,4,8}]
                                    // (single-instruction addressing; chains into base+idx LEA synthesis).
                                    if let Some(k) = cb {
                                        if (1..=3).contains(&k) {
                                            pending.push((
                                                cid,
                                                ENode::Lea {
                                                    base: None,
                                                    index: ra,
                                                    scale: (1u64 << k) as u8,
                                                    disp: 0,
                                                },
                                            ));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        // Contraction requires source permission AND an exact hardware lowering.
                        // Merely enabling an ISA extension must not change strict FP rounding.
                        ENode::FloatBin(BinOp::Add, lhs, rhs, true) if cpu.fma => {
                            let rl = self.find(lhs);
                            let rr = self.find(rhs);
                            for ln in &self.classes[rl].nodes {
                                if let ENode::FloatBin(BinOp::Mul, a, b, true) = *ln {
                                    pending.push((cid, ENode::Fma(self.find(a), self.find(b), rr)));
                                }
                            }
                            for rn in &self.classes[rr].nodes {
                                if let ENode::FloatBin(BinOp::Mul, a, b, true) = *rn {
                                    pending.push((cid, ENode::Fma(self.find(a), self.find(b), rl)));
                                }
                            }
                        }
                        ENode::Unary(UnaryOp::Neg, c) => {
                            let rc = self.find(c);
                            for cn in &self.classes[rc].nodes {
                                if let ENode::Unary(UnaryOp::Neg, inner) = *cn {
                                    self.copy_class_into(self.find(inner), cid, &mut pending);
                                }
                            }
                        }
                        ENode::Unary(UnaryOp::BitNot, c) => {
                            let rc = self.find(c);
                            for cn in &self.classes[rc].nodes {
                                if let ENode::Unary(UnaryOp::BitNot, inner) = *cn {
                                    self.copy_class_into(self.find(inner), cid, &mut pending);
                                }
                            }
                        }
                        ENode::Min(a, b) | ENode::Max(a, b) => {
                            if self.find(a) == self.find(b) {
                                self.copy_class_into(self.find(a), cid, &mut pending);
                            }
                        }
                        _ => {}
                    }
                }
            }

            if pending.is_empty() {
                break;
            }
            let mut changed = false;
            // Classes that received a new node or were merged this round.
            let mut touched: Vec<EClassId> = Vec::with_capacity(pending.len() * 2);
            for (target_cid, new_node) in pending {
                let nid = self.add(new_node);
                touched.push(target_cid);
                touched.push(nid);
                if self.union(target_cid, nid) {
                    unions += 1;
                    changed = true;
                }
            }
            // Rebuild (congruence closure). The returned set covers classes whose
            // canonical node set changed; union in the classes that were touched
            // directly so their rules are re-examined. Keep only root classes.
            let mut next_dirty = self.rebuild();
            for t in touched {
                let rt = self.find(t);
                if !next_dirty.contains(&rt) {
                    next_dirty.push(rt);
                }
            }
            next_dirty.sort_unstable();
            next_dirty.dedup();
            next_dirty.retain(|c| self.find(*c) == *c);
            // Reader tracking: a rule on class X reads the nodes of its operand
            // classes. When an operand class changes, every class X that
            // references it must be re-examined, otherwise downstream rules
            // (e.g. BMI1 synthesis reading a freshly-built `Lea`) are skipped
            // and saturation is incomplete. Add all readers of changed classes.
            let readers = self.readers_of(&next_dirty);
            for r in readers {
                if !next_dirty.contains(&r) {
                    next_dirty.push(r);
                }
            }
            next_dirty.sort_unstable();
            next_dirty.dedup();
            next_dirty.retain(|c| self.find(*c) == *c);
            if !changed {
                break;
            }
            dirty = next_dirty;
        }
        unions
    }

    fn const_node_pending(&self, v: i64) -> i64 {
        v
    }

    /// Operand class ids referenced by a node (for reader tracking).
    fn node_operands(n: &ENode) -> Vec<EClassId> {
        match n {
            ENode::Int(_)
            | ENode::FloatBits(_)
            | ENode::Bool(_)
            | ENode::Var(_)
            | ENode::Opaque(_) => Vec::new(),
            ENode::Unary(_, c) => vec![*c],
            ENode::Bin(_, a, b) | ENode::FloatBin(_, a, b, _) => vec![*a, *b],
            ENode::Fma(a, b, c) => vec![*a, *b, *c],
            ENode::AndNot(a, b) | ENode::Min(a, b) | ENode::Max(a, b) => vec![*a, *b],
            ENode::Blsr(a) | ENode::Blsi(a) | ENode::Popcnt(a) | ENode::Abs(a) => vec![*a],
            ENode::Lea { base, index, .. } => {
                base.into_iter().copied().chain(std::iter::once(*index)).collect()
            }
        }
    }

    /// Classes (roots) that reference any of `targets` as an operand. A rule
    /// on class X reads the nodes of its operand classes, so when an operand
    /// class changes, every reader X must be re-examined — otherwise
    /// downstream rules (e.g. BMI1 synthesis reading a freshly-built `Lea`)
    /// are skipped and saturation is incomplete.
    fn readers_of(&self, targets: &[EClassId]) -> Vec<EClassId> {
        let set: std::collections::HashSet<EClassId> = targets.iter().copied().collect();
        let mut readers = Vec::new();
        for cid in 0..self.classes.len() {
            if self.find(cid) != cid {
                continue;
            }
            for n in &self.classes[cid].nodes {
                if Self::node_operands(n).iter().any(|c| set.contains(c)) {
                    readers.push(cid);
                    break;
                }
            }
        }
        readers
    }

    fn copy_class_into(&self, src: EClassId, dst: EClassId, pending: &mut Vec<(EClassId, ENode)>) {
        if src == dst {
            return;
        }
        if let Some(first) = self.classes[src].nodes.first() {
            pending.push((dst, first.clone()));
        }
    }

    /// Bottom-up DP extraction of the globally minimum-cost `SirExpr` from `root` under `cpu`!
    pub fn extract_best(&self, root: EClassId, cpu: &CpuFeatures) -> SirExpr {
        let n_classes = self.classes.len();
        let mut best_cost: Vec<u64> = vec![u64::MAX / 4; n_classes];
        let mut best_node: Vec<Option<ENode>> = vec![None; n_classes];

        for _ in 0..8 {
            let mut changed = false;
            for cid in 0..n_classes {
                if self.find(cid) != cid {
                    continue;
                }
                for node in &self.classes[cid].nodes {
                    let c = self.node_cost(node, &best_cost, cpu);
                    if c < best_cost[cid] {
                        best_cost[cid] = c;
                        best_node[cid] = Some(node.clone());
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }

        self.materialize(self.find(root), &best_node, 0)
    }

    fn node_cost(&self, node: &ENode, costs: &[u64], cpu: &CpuFeatures) -> u64 {
        let get = |id: EClassId| costs[self.find(id)];
        // Calibrated scalar cost aligned with `crate::cost_model::profile_sir_expr`
        // (uops.info-calibrated): `code_bytes * 10 + latency`. Instruction count
        // dominates; latency only breaks ties (and reflects genuinely slow ops
        // like division). This makes extraction pick the genuinely cheaper form
        // and, being accurate, reduces the saturation depth needed to find it.
        let cost = |code_bytes: u32, latency: u32| code_bytes as u64 * 10 + latency as u64;
        match *node {
            ENode::Int(_) | ENode::Bool(_) | ENode::FloatBits(_) => cost(5, 0),
            ENode::Var(_) => cost(3, 1),
            ENode::Lea { base, index, .. } => {
                cost(4, 1) + base.map_or(0, get).saturating_add(get(index))
            }
            ENode::AndNot(a, b) => {
                let (cb, cl) = if cpu.bmi1 { (5, 1) } else { (6, 2) };
                cost(cb, cl) + get(a).saturating_add(get(b))
            }
            ENode::Blsr(a) | ENode::Blsi(a) => {
                let (cb, cl) = if cpu.bmi1 { (5, 1) } else { (6, 2) };
                cost(cb, cl) + get(a)
            }
            ENode::Fma(a, b, c) => {
                cost(5, 4)
                    + get(a)
                    .saturating_add(get(b))
                    .saturating_add(get(c))
            }
            ENode::Popcnt(a) => {
                let (cb, cl) = if cpu.popcnt { (5, 3) } else { (48, 12) };
                cost(cb, cl) + get(a)
            }
            ENode::Abs(a) => cost(7, 2) + get(a),
            ENode::Min(a, b) | ENode::Max(a, b) => {
                cost(7, 2) + get(a).saturating_add(get(b))
            }
            ENode::Unary(_, a) => cost(3, 1) + get(a),
            ENode::Bin(op, a, b) => {
                let (cb, cl) = match op {
                    BinOp::Add | BinOp::Sub | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => {
                        (3, 1)
                    }
                    BinOp::Shl | BinOp::Shr => {
                        if cpu.bmi2 {
                            (5, 1)
                        } else {
                            (3, 1)
                        }
                    }
                    BinOp::Mul => (4, 3),
                    BinOp::Div | BinOp::Rem | BinOp::SafeDiv => (12, 35),
                    _ => (6, 1),
                };
                cost(cb, cl) + get(a).saturating_add(get(b))
            }
            ENode::FloatBin(op, a, b, _) => {
                let (cb, cl) = match op {
                    BinOp::Add | BinOp::Sub | BinOp::Mul => (4, 4),
                    BinOp::Div => (4, 14),
                    _ => (5, 3),
                };
                cost(cb, cl) + get(a).saturating_add(get(b))
            }
            ENode::Opaque(_) => cost(25, 4),
        }
    }

    fn materialize(&self, cid: EClassId, best: &[Option<ENode>], depth: usize) -> SirExpr {
        if depth > 24 {
            return SirExpr::Int(0);
        }
        let node = best[cid]
            .as_ref()
            .or_else(|| self.classes[cid].nodes.first())
            .expect("non-empty eclass");
        match node {
            ENode::Int(v) => SirExpr::Int(*v),
            ENode::FloatBits(b) => SirExpr::FloatBits(*b),
            ENode::Bool(b) => SirExpr::Bool(*b),
            ENode::Var(s) => SirExpr::Var(*s),
            ENode::Unary(op, a) => SirExpr::Unary {
                op: *op,
                expr: Box::new(self.materialize(self.find(*a), best, depth + 1)),
            },
            ENode::Bin(op, a, b) => SirExpr::Binary {
                op: *op,
                lhs: Box::new(self.materialize(self.find(*a), best, depth + 1)),
                rhs: Box::new(self.materialize(self.find(*b), best, depth + 1)),
                lhs_iv: Interval::full_i64(),
                rhs_iv: Interval::full_i64(),
            },
            ENode::FloatBin(op, a, b, fm) => SirExpr::FloatBin {
                op: *op,
                lhs: Box::new(self.materialize(self.find(*a), best, depth + 1)),
                rhs: Box::new(self.materialize(self.find(*b), best, depth + 1)),
                fast_math: *fm,
            },
            ENode::Fma(a, b, c) => SirExpr::Fma {
                a: Box::new(self.materialize(self.find(*a), best, depth + 1)),
                b: Box::new(self.materialize(self.find(*b), best, depth + 1)),
                c: Box::new(self.materialize(self.find(*c), best, depth + 1)),
            },
            ENode::AndNot(a, b) => SirExpr::AndNot(
                Box::new(self.materialize(self.find(*a), best, depth + 1)),
                Box::new(self.materialize(self.find(*b), best, depth + 1)),
            ),
            ENode::Blsr(a) => {
                SirExpr::Blsr(Box::new(self.materialize(self.find(*a), best, depth + 1)))
            }
            ENode::Blsi(a) => {
                SirExpr::Blsi(Box::new(self.materialize(self.find(*a), best, depth + 1)))
            }
            ENode::Popcnt(a) => {
                SirExpr::Popcnt(Box::new(self.materialize(self.find(*a), best, depth + 1)))
            }
            ENode::Abs(a) => {
                SirExpr::Abs(Box::new(self.materialize(self.find(*a), best, depth + 1)))
            }
            ENode::Min(a, b) => SirExpr::Min(
                Box::new(self.materialize(self.find(*a), best, depth + 1)),
                Box::new(self.materialize(self.find(*b), best, depth + 1)),
            ),
            ENode::Max(a, b) => SirExpr::Max(
                Box::new(self.materialize(self.find(*a), best, depth + 1)),
                Box::new(self.materialize(self.find(*b), best, depth + 1)),
            ),
            ENode::Lea {
                base,
                index,
                scale,
                disp,
            } => SirExpr::Lea {
                base: base.map(|x| Box::new(self.materialize(self.find(x), best, depth + 1))),
                index: Box::new(self.materialize(self.find(*index), best, depth + 1)),
                scale: *scale,
                disp: *disp,
            },
            ENode::Opaque(oid) => self.opaques[*oid].clone(),
        }
    }
}

/// Runs E-graph equality saturation + machine-cost extraction across an entire `SirFunc`.
pub fn saturate_function_egraph(
    func: &mut SirFunc,
    cpu: &CpuFeatures,
    report: &mut SuperoptReport,
) {
    /// Locality gate: returns true if the expression contains at least one
    /// node the E-graph rule library can actually rewrite (a node that
    /// `insert_sir` maps to a real `ENode`, not `Opaque`). Leaves, pure
    /// loads, and opaque constructs (`And`/`Or`/`Div`/`Rem`/`SafeDiv`
    /// binaries, `Index`, `FieldLoad`, `Call` bodies handled elsewhere)
    /// have no rewriteable operations — saturating them is pure overhead,
    /// so they are skipped. This keeps compile time proportional to the
    /// merges that actually happen rather than the total expression count.
    fn has_rewriteable_op(e: &SirExpr) -> bool {
        use SirExpr::*;
        match e {
            Int(_) | FloatBits(_) | Bool(_) | StrId(_) | Var(_) | FieldLoad { .. } | Await { .. } => {
                false
            }
            Unary { .. }
            | Popcnt(_)
            | Tzcnt(_)
            | Lzcnt(_)
            | Bswap(_)
            | Abs(_)
            | Blsr(_)
            | Blsi(_)
            | AndNot(..)
            | Min(_, _)
            | Max(_, _)
            | Fma { .. }
            | FloatBin { .. }
            | Lea { .. } => true,
            // Opaque binary ops that `insert_sir` maps to `Opaque`: the
            // node itself is not rewriteable, but its operands are. Must
            // come before the generic `Binary { .. } => true` arm.
            Binary { op, lhs, rhs, .. }
                if matches!(
                    op,
                    BinOp::And | BinOp::Or | BinOp::Div | BinOp::Rem | BinOp::SafeDiv
                ) =>
            {
                has_rewriteable_op(lhs) || has_rewriteable_op(rhs)
            }
            // Any non-opaque Binary (`insert_sir` maps these to real
            // `ENode::Bin`), so the node itself is rewriteable.
            | Binary { .. } => true,
            Rotl(..)
            | Rotr(..)
            | RuntimeDivMagic { .. }
            | Clamp(..)
            | Select { .. }
            | Index { .. }
            | SafeGetOr { .. }
            | ArrayRepeat { .. }
            | ClosedFormSquareSum { .. }
            | ClosedFormXorZeroToN { .. }
            | ClosedFormLinearSum { .. }
            | ParReduce { .. }
            | ArrayLit { .. }
            | StructLit { .. }
            | Call { .. }
            | StdCall { .. } => {
                crate::sir_verify::expr_children(e).any(has_rewriteable_op)
            }
        }
    }

    fn opt_expr(e: &mut SirExpr, cpu: &CpuFeatures, report: &mut SuperoptReport) {
        // Optimize nested expressions inside opaque constructs first
        match e {
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                opt_expr(cond, cpu, report);
                opt_expr(then_val, cpu, report);
                opt_expr(else_val, cpu, report);
                return;
            }
            SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
                for a in args {
                    opt_expr(a, cpu, report);
                }
                return;
            }
            _ => {}
        }
        // Locality gate: skip expressions with no rewriteable operations.
        if !has_rewriteable_op(e) {
            report.egraph_skipped_by_locality += 1;
            return;
        }
        let mut eg = EGraph::new();
        let root = eg.insert_sir(e);
        let u = eg.saturate(cpu, 4);
        if u > 0 {
            let candidate = eg.extract_best(root, cpu);
            if matches!(candidate, SirExpr::Fma { .. }) && !matches!(e, SirExpr::Fma { .. }) {
                report.fma_contractions += 1;
            }
            report.egraph_saturations += u;
            *e = candidate;
        }
    }

    fn opt_stmts(stmts: &mut [SirStmt], cpu: &CpuFeatures, report: &mut SuperoptReport) {
        for s in stmts {
            match s {
                SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => {
                    opt_expr(init, cpu, report);
                }
                SirStmt::IndexAssign { idx, val, .. } => {
                    opt_expr(idx, cpu, report);
                    opt_expr(val, cpu, report);
                }
                SirStmt::FieldAssign { val, .. } | SirStmt::Expr(val) => {
                    opt_expr(val, cpu, report);
                }
                SirStmt::Return(Some(v)) => opt_expr(v, cpu, report),
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    opt_expr(cond, cpu, report);
                    opt_stmts(then_body, cpu, report);
                    opt_stmts(else_body, cpu, report);
                }
                SirStmt::While { cond, body } => {
                    opt_expr(cond, cpu, report);
                    opt_stmts(body, cpu, report);
                }
                SirStmt::ForRange {
                    start, end, body, ..
                } => {
                    opt_expr(start, cpu, report);
                    opt_expr(end, cpu, report);
                    opt_stmts(body, cpu, report);
                }
                SirStmt::Switch {
                    scrut,
                    cases,
                    default_body,
                } => {
                    opt_expr(scrut, cpu, report);
                    for (_, cb) in cases {
                        opt_stmts(cb, cpu, report);
                    }
                    opt_stmts(default_body, cpu, report);
                }
                SirStmt::CfgGraph { blocks, .. } => {
                    for b in blocks {
                        opt_stmts(&mut b.stmts, cpu, report);
                        match &mut b.term {
                            SirCfgTerm::Branch { cond, .. } => opt_expr(cond, cpu, report),
                            SirCfgTerm::Return(Some(v)) => opt_expr(v, cpu, report),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    opt_stmts(&mut func.body, cpu, report);
}
