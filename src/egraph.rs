use std::collections::{HashMap, HashSet};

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

/// Deterministic per-attempt limits, not a whole-function time or memory cap.
/// Production checks the input before insertion, and an exhausted saturation or
/// failed extraction leaves that attempted expression unchanged. Select arms
/// and call arguments are separate attempts and may already have been optimized.
/// `max_work` conservatively charges rule dispatch, not every operation in the
/// compiler. Direct callers of `add`, `insert_sir` or `rebuild` must bound their
/// own input before constructing the graph.
#[derive(Debug, Clone, Copy)]
pub struct EGraphLimits {
    pub max_nodes: usize,
    pub max_candidates: usize,
    pub max_work: usize,
    pub max_depth: usize,
    pub max_output_nodes: usize,
}

impl Default for EGraphLimits {
    fn default() -> Self {
        Self { max_nodes: 512, max_candidates: 8192, max_work: 32_000_000, max_depth: 128, max_output_nodes: 4096 }
    }
}

struct Pending {
    entries: Vec<(EClassId, ENode)>,
    limit: usize,
    exhausted: bool,
}
impl Pending {
    fn push(&mut self, entry: (EClassId, ENode)) {
        if self.entries.len() >= self.limit { self.exhausted = true; }
        else { self.entries.push(entry); }
    }
}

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
    exhausted: bool,
    /// Local slots whose declared type is `BitInt`. A read of one of these is
    /// not an `int`-typed value, so the identity `x & -1 -> x` must not erase
    /// the `AND -1` that `@int_cast(int, x)` emits as its normalization.
    bitint_slots: HashSet<usize>,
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
            exhausted: false,
            bitint_slots: HashSet::new(),
        }
    }

    /// An e-graph that knows which local slots hold `BitInt` values.
    pub fn with_bitint_slots(bitint_slots: HashSet<usize>) -> Self {
        let mut eg = Self::new();
        eg.bitint_slots = bitint_slots;
        eg
    }

    /// True if the e-class of `id` contains a read of a `BitInt` local.
    fn class_reads_bitint(&self, id: EClassId) -> bool {
        self.classes[self.find(id)]
            .nodes
            .iter()
            .any(|n| matches!(n, ENode::Var(s) if self.bitint_slots.contains(s)))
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
            let mut seen = HashSet::with_capacity(old.len());
            for n in &old {
                let cn = self.canonicalize(n);
                new_memo.insert(cn.clone(), cid);
                if seen.insert(cn.clone()) { dedup.push(cn); }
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
        self.saturate_with_limits(cpu, max_iters, EGraphLimits::default()).unwrap_or(0)
    }

    /// Returns None if the bounded speculative graph must not be extracted.
    pub fn saturate_with_limits(&mut self, cpu: &CpuFeatures, max_iters: usize, limits: EGraphLimits) -> Option<usize> {
        if self.exhausted { return None; }
        let result = self.saturate_bounded(cpu, max_iters, limits);
        if result.is_none() { self.exhausted = true; }
        result
    }

    fn saturate_bounded(&mut self, cpu: &CpuFeatures, max_iters: usize, limits: EGraphLimits) -> Option<usize> {
        if self.classes.len() > limits.max_nodes { return None; }
        let mut unions = 0usize;
        let mut candidates_left = limits.max_candidates;
        let mut work_left = limits.max_work;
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
            if dirty.is_empty() {
                break;
            }
            let node_count = self.classes.iter().map(|c| c.nodes.len()).sum::<usize>();
            // Some rules inspect pairs of nodes in operand classes. Charge a
            // conservative quadratic upper bound before each rule dispatch.
            let per_dispatch = node_count.saturating_mul(node_count).saturating_mul(2).saturating_add(1);
            let mut pending = Pending { entries: Vec::new(), limit: candidates_left, exhausted: false };

            for &cid in &dirty {
                if self.find(cid) != cid {
                    continue;
                }
                let snapshot = self.classes[cid].nodes.clone();
                for node in &snapshot {
                    work_left = work_left.checked_sub(per_dispatch)?;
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
                                    // R3: keep `AND -1` over a BitInt read (the int_cast
                                    // normalization); the identity is only valid for int.
                                    if cb == Some(-1) && !self.class_reads_bitint(ra) {
                                        self.copy_class_into(ra, cid, &mut pending);
                                    }
                                    if ca == Some(-1) && !self.class_reads_bitint(rb) {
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
                                    // R3: `x << 0` over a BitInt read is the 64-bit int_cast
                                    // normalization; it must survive (see BitAnd above).
                                    if cb == Some(0) && !self.class_reads_bitint(ra) {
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
                    if pending.exhausted { return None; }
                }
            }

            candidates_left = candidates_left.checked_sub(pending.entries.len())?;
            if pending.entries.is_empty() { break; }
            // Union and rebuild also perform bounded linear/quadratic scans.
            let maintenance = node_count.saturating_add(pending.entries.len()).saturating_pow(2);
            work_left = work_left.checked_sub(maintenance)?;
            let mut changed = false;
            let mut touched: Vec<EClassId> = Vec::with_capacity(pending.entries.len().saturating_mul(2));
            for (target_cid, new_node) in pending.entries {
                let canon = self.canonicalize(&new_node);
                if self.classes.len() >= limits.max_nodes && !self.memo.contains_key(&canon) { return None; }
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
            next_dirty.extend(touched.into_iter().map(|t| self.find(t)));
            next_dirty.sort_unstable();
            next_dirty.dedup();
            next_dirty.retain(|c| self.find(*c) == *c);
            // Reader tracking: a rule on class X reads the nodes of its operand
            // classes. When an operand class changes, every class X that
            // references it must be re-examined, otherwise downstream rules
            // (e.g. BMI1 synthesis reading a freshly-built `Lea`) are skipped
            // and saturation is incomplete. Add all readers of changed classes.
            let readers = self.readers_of(&next_dirty);
            next_dirty.extend(readers);
            next_dirty.sort_unstable();
            next_dirty.dedup();
            next_dirty.retain(|c| self.find(*c) == *c);
            if !changed {
                break;
            }
            dirty = next_dirty;
        }
        Some(unions)
    }

    fn const_node_pending(&self, v: i64) -> i64 {
        v
    }

    /// Return true without allocating a temporary operand vector per node.
    fn node_reads_any(n: &ENode, targets: &HashSet<EClassId>) -> bool {
        match n {
            ENode::Int(_) | ENode::FloatBits(_) | ENode::Bool(_) | ENode::Var(_) | ENode::Opaque(_) => false,
            ENode::Unary(_, a) | ENode::Blsr(a) | ENode::Blsi(a) | ENode::Popcnt(a) | ENode::Abs(a) => targets.contains(a),
            ENode::Bin(_, a, b) | ENode::FloatBin(_, a, b, _) | ENode::AndNot(a, b) | ENode::Min(a, b) | ENode::Max(a, b) => targets.contains(a) || targets.contains(b),
            ENode::Fma(a, b, c) => targets.contains(a) || targets.contains(b) || targets.contains(c),
            ENode::Lea { base, index, .. } => base.is_some_and(|a| targets.contains(&a)) || targets.contains(index),
        }
    }

    fn readers_of(&self, targets: &[EClassId]) -> Vec<EClassId> {
        let set: HashSet<EClassId> = targets.iter().copied().collect();
        let mut readers = Vec::new();
        for cid in 0..self.classes.len() {
            if self.find(cid) == cid && self.classes[cid].nodes.iter().any(|n| Self::node_reads_any(n, &set)) {
                readers.push(cid);
            }
        }
        readers
    }

    fn copy_class_into(&self, src: EClassId, dst: EClassId, pending: &mut Pending) {
        if src == dst {
            return;
        }
        if let Some(first) = self.classes[src].nodes.first() {
            pending.push((dst, first.clone()));
        }
    }

    /// Bottom-up DP extraction of the globally minimum-cost `SirExpr` from `root` under `cpu`!
    pub fn extract_best(&self, root: EClassId, cpu: &CpuFeatures) -> Option<SirExpr> {
        self.extract_best_with_limits(root, cpu, EGraphLimits::default())
    }

    pub fn extract_best_with_limits(&self, root: EClassId, cpu: &CpuFeatures, limits: EGraphLimits) -> Option<SirExpr> {
        let n_classes = self.classes.len();
        if self.exhausted || root >= n_classes || n_classes > limits.max_nodes { return None; }
        let work = self.classes.iter().map(|c| c.nodes.len()).sum::<usize>().saturating_mul(8);
        if work > limits.max_work { return None; }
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

        let mut active = vec![false; n_classes];
        let mut remaining = limits.max_output_nodes;
        self.materialize(self.find(root), &best_node, 0, &mut active, &mut remaining, limits.max_depth)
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

    fn materialize(&self, cid: EClassId, best: &[Option<ENode>], depth: usize, active: &mut [bool], remaining: &mut usize, max_depth: usize) -> Option<SirExpr> {
        if depth > max_depth || active.get(cid).copied()? || *remaining == 0 { return None; }
        *remaining -= 1;
        active[cid] = true;
        let node = best.get(cid)?.as_ref()?;
        let result = (|| Some(match node {
            ENode::Int(v) => SirExpr::Int(*v),
            ENode::FloatBits(b) => SirExpr::FloatBits(*b),
            ENode::Bool(b) => SirExpr::Bool(*b),
            ENode::Var(s) => SirExpr::Var(*s),
            ENode::Unary(op, a) => SirExpr::Unary {
                op: *op,
                expr: Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?),
            },
            ENode::Bin(op, a, b) => SirExpr::Binary {
                op: *op,
                lhs: Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?),
                rhs: Box::new(self.materialize(self.find(*b), best, depth + 1, active, remaining, max_depth)?),
                lhs_iv: Interval::full_i64(),
                rhs_iv: Interval::full_i64(),
            },
            ENode::FloatBin(op, a, b, fm) => SirExpr::FloatBin {
                op: *op,
                lhs: Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?),
                rhs: Box::new(self.materialize(self.find(*b), best, depth + 1, active, remaining, max_depth)?),
                fast_math: *fm,
            },
            ENode::Fma(a, b, c) => SirExpr::Fma {
                a: Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?),
                b: Box::new(self.materialize(self.find(*b), best, depth + 1, active, remaining, max_depth)?),
                c: Box::new(self.materialize(self.find(*c), best, depth + 1, active, remaining, max_depth)?),
            },
            ENode::AndNot(a, b) => SirExpr::AndNot(
                Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?),
                Box::new(self.materialize(self.find(*b), best, depth + 1, active, remaining, max_depth)?),
            ),
            ENode::Blsr(a) => {
                SirExpr::Blsr(Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?))
            }
            ENode::Blsi(a) => {
                SirExpr::Blsi(Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?))
            }
            ENode::Popcnt(a) => {
                SirExpr::Popcnt(Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?))
            }
            ENode::Abs(a) => {
                SirExpr::Abs(Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?))
            }
            ENode::Min(a, b) => SirExpr::Min(
                Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?),
                Box::new(self.materialize(self.find(*b), best, depth + 1, active, remaining, max_depth)?),
            ),
            ENode::Max(a, b) => SirExpr::Max(
                Box::new(self.materialize(self.find(*a), best, depth + 1, active, remaining, max_depth)?),
                Box::new(self.materialize(self.find(*b), best, depth + 1, active, remaining, max_depth)?),
            ),
            ENode::Lea {
                base,
                index,
                scale,
                disp,
            } => SirExpr::Lea {
                base: match base { Some(x) => Some(Box::new(self.materialize(self.find(*x), best, depth + 1, active, remaining, max_depth)?)), None => None },
                index: Box::new(self.materialize(self.find(*index), best, depth + 1, active, remaining, max_depth)?),
                scale: *scale,
                disp: *disp,
            },
            ENode::Opaque(oid) => {
                let opaque = self.opaques.get(*oid)?;
                let mut stack = vec![(opaque, depth)];
                let mut first = true;
                while let Some((expr, level)) = stack.pop() {
                    if level > max_depth { return None; }
                    // The opaque root was charged at entry to materialize.
                    if first { first = false; } else { *remaining = remaining.checked_sub(1)?; }
                    for child in crate::sir_verify::expr_children(expr) {
                        if stack.len() >= *remaining { return None; }
                        stack.push((child, level + 1));
                    }
                }
                opaque.clone()
            },
        }))();
        active[cid] = false;
        result
    }
}

/// Runs E-graph equality saturation + machine-cost extraction across an entire `SirFunc`.
/// FMA contraction precondition (S12, admission-level re-derivation):
/// contracting a `Mul`/`Add` float pattern into a fused `Fma` changes
/// rounding (single rounding instead of two), so it is permitted only
/// when every `FloatBin` `Mul`/`Add` node in the pattern carries
/// `fast_math=true` — the source-permission annotation the contraction
/// consumes. The saturation rule already matches only `fast_math`
/// nodes; this checker re-derives the obligation from the expression
/// as data and never trusts the site's claim (the §F1 discipline).
/// Scope is the whole expression being replaced (conservative):
/// an unrelated non-`fast_math` float multiply elsewhere in the same
/// expression also denies — keeping the unfused form is the safe
/// direction, and per-node pattern scoping can refine it later.
pub fn fma_contraction_permitted(before: &SirExpr) -> bool {
    let mut stack = vec![before];
    while let Some(e) = stack.pop() {
        if let SirExpr::FloatBin { op, fast_math, .. } = e {
            if matches!(op, BinOp::Mul | BinOp::Add) && !*fast_math {
                return false;
            }
        }
        stack.extend(crate::sir_verify::expr_children(e));
    }
    true
}

fn contains_fma(e: &SirExpr) -> bool {
    let mut stack = vec![e];
    while let Some(x) = stack.pop() {
        if matches!(x, SirExpr::Fma { .. }) {
            return true;
        }
        stack.extend(crate::sir_verify::expr_children(x));
    }
    false
}

/// Admission gate for one egraph extraction (S12 stage-1 = exit
/// gating by sampled equivalence, design §C6). Order:
///   1. Identity (`expr_eq`): extraction reproduced the input —
///      pass through with no capsule work and no counter movement.
///   2. FMA precondition: if the candidate contains any `Fma` node,
///      `fma_contraction_permitted(before)` must hold — the trigger
///      is candidate-side, regardless of whether the input already
///      carries an `Fma` somewhere (a second contraction on a
///      non-`fast_math` pattern next to a licensed `Fma` must still
///      deny). Violation is a HARD deny under every policy — a
///      silent ULP change is not an admit-with-record, and no
///      capsule counter moves (the unfused form simply stays).
///   3. F3 expression capsule under the caller's policy
///      (`report.p7_policy` at the site): `admit_expr_capsule`
///      algebra — sampled mismatch/inconclusive refuses under
///      `Certified`, applies with record otherwise.
pub fn admit_egraph_extraction(
    before: &SirExpr,
    candidate: &SirExpr,
    frame: &crate::trust::ExprCapsuleFrame,
    policy: crate::trust::Policy,
    report: &mut SuperoptReport,
) -> bool {
    if crate::trust::expr_eq(before, candidate) {
        return true;
    }
    if contains_fma(candidate) && !fma_contraction_permitted(before) {
        return false;
    }
    let verdict = crate::trust::check_expr_capsule(before, candidate, frame);
    crate::trust::admit_expr_capsule(&verdict, policy, report)
}

pub fn saturate_function_egraph(
    func: &mut SirFunc,
    cpu: &CpuFeatures,
    report: &mut SuperoptReport,
) {
    saturate_function_egraph_with_limits(func, cpu, report, EGraphLimits::default());
}

/// Apply deterministic limits independently to each expression.
pub fn saturate_function_egraph_with_limits(
    func: &mut SirFunc,
    cpu: &CpuFeatures,
    report: &mut SuperoptReport,
    limits: EGraphLimits,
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

    // Bound traversal before entering even the opaque-expression recursion.
    fn within_input_limits(root: &SirExpr, limits: EGraphLimits) -> bool {
        let mut stack = vec![(root, 0usize)];
        let mut count = 0usize;
        while let Some((e, depth)) = stack.pop() {
            count += 1;
            if count > limits.max_nodes || depth > limits.max_depth { return false; }
            for child in crate::sir_verify::expr_children(e) {
                if count.saturating_add(stack.len()) >= limits.max_nodes { return false; }
                stack.push((child, depth + 1));
            }
        }
        true
    }

    // Do not let algebraic rules erase, duplicate, or reorder opaque effects,
    // trapping operations, memory reads, or short-circuit expressions. This
    // also bounds recursive insertion before it allocates the graph.
    fn safe_bounded_input(root: &SirExpr, limits: EGraphLimits) -> bool {
        let mut stack = vec![(root, 0usize)];
        let mut count = 0usize;
        while let Some((e, depth)) = stack.pop() {
            count += 1;
            if count > limits.max_nodes || depth > limits.max_depth { return false; }
            match e {
                SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_) | SirExpr::Var(_)
                | SirExpr::Unary { .. } | SirExpr::Fma { .. } | SirExpr::AndNot(..)
                | SirExpr::Blsr(_) | SirExpr::Blsi(_) | SirExpr::Popcnt(_) | SirExpr::Abs(_)
                | SirExpr::Min(..) | SirExpr::Max(..) | SirExpr::Lea { .. } => {},
                SirExpr::Binary { op, .. } if !matches!(op, BinOp::And | BinOp::Or | BinOp::Div | BinOp::Rem | BinOp::SafeDiv) => {},
                SirExpr::FloatBin { op, .. } if !matches!(op, BinOp::Div | BinOp::Rem | BinOp::SafeDiv) => {},
                _ => return false,
            }
            for child in crate::sir_verify::expr_children(e) {
                if count.saturating_add(stack.len()) >= limits.max_nodes { return false; }
                stack.push((child, depth + 1));
            }
        }
        true
    }

    fn opt_expr(e: &mut SirExpr, cpu: &CpuFeatures, report: &mut SuperoptReport, limits: EGraphLimits, bitint: &HashSet<usize>) {
        if !within_input_limits(e, limits) { return; }
        // Optimize nested expressions inside opaque constructs first
        match e {
            SirExpr::Select {
                cond,
                then_val,
                else_val,
            } => {
                opt_expr(cond, cpu, report, limits, bitint);
                opt_expr(then_val, cpu, report, limits, bitint);
                opt_expr(else_val, cpu, report, limits, bitint);
                return;
            }
            SirExpr::Call { args, .. } | SirExpr::StdCall { args, .. } => {
                for a in args {
                    opt_expr(a, cpu, report, limits, bitint);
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
        if !safe_bounded_input(e, limits) { return; }
        let mut eg = EGraph::with_bitint_slots(bitint.clone());
        let root = eg.insert_sir(e);
        let Some(u) = eg.saturate_with_limits(cpu, 4, limits) else { return; };
        if u > 0 {
            let Some(candidate) = eg.extract_best_with_limits(root, cpu, limits) else { return; };
            report.egraph_saturations += u;
            // S12 admission gate (stage-1 exit gating): FMA
            // precondition hard-deny + F3 expr capsule under the
            // report policy; identity extractions pass through
            // inside the gate with no capsule work. Saturation
            // accounting above is unchanged on the deny path.
            // No program reaches this pass (tiers hands us
            // &mut SirFunc), so the frame carries no callees:
            // Call-bearing candidates verdict UnsupportedForm —
            // deny under Certified, admit-with-record otherwise.
            let frame = crate::trust::ExprCapsuleFrame { func_map: HashMap::new(), strings: &[] };
            if !admit_egraph_extraction(e, &candidate, &frame, report.p7_policy, report) {
                return;
            }
            if matches!(candidate, SirExpr::Fma { .. }) && !matches!(e, SirExpr::Fma { .. }) {
                report.fma_contractions += 1;
            }
            *e = candidate;
        }
    }

    fn opt_stmts(stmts: &mut [SirStmt], cpu: &CpuFeatures, report: &mut SuperoptReport, limits: EGraphLimits, bitint: &HashSet<usize>) {
        for s in stmts {
            match s {
                SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } => {
                    opt_expr(init, cpu, report, limits, bitint);
                }
                SirStmt::IndexAssign { idx, val, .. } => {
                    opt_expr(idx, cpu, report, limits, bitint);
                    opt_expr(val, cpu, report, limits, bitint);
                }
                SirStmt::FieldAssign { val, .. } | SirStmt::Expr(val) => {
                    opt_expr(val, cpu, report, limits, bitint);
                }
                SirStmt::Return(Some(v)) => opt_expr(v, cpu, report, limits, bitint),
                SirStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    opt_expr(cond, cpu, report, limits, bitint);
                    opt_stmts(then_body, cpu, report, limits, bitint);
                    opt_stmts(else_body, cpu, report, limits, bitint);
                }
                SirStmt::While { cond, body } => {
                    opt_expr(cond, cpu, report, limits, bitint);
                    opt_stmts(body, cpu, report, limits, bitint);
                }
                SirStmt::ForRange {
                    start, end, body, ..
                } => {
                    opt_expr(start, cpu, report, limits, bitint);
                    opt_expr(end, cpu, report, limits, bitint);
                    opt_stmts(body, cpu, report, limits, bitint);
                }
                SirStmt::Switch {
                    scrut,
                    cases,
                    default_body,
                } => {
                    opt_expr(scrut, cpu, report, limits, bitint);
                    for (_, cb) in cases {
                        opt_stmts(cb, cpu, report, limits, bitint);
                    }
                    opt_stmts(default_body, cpu, report, limits, bitint);
                }
                SirStmt::CfgGraph { blocks, .. } => {
                    for b in blocks {
                        opt_stmts(&mut b.stmts, cpu, report, limits, bitint);
                        match &mut b.term {
                            SirCfgTerm::Branch { cond, .. } => opt_expr(cond, cpu, report, limits, bitint),
                            SirCfgTerm::Return(Some(v)) => opt_expr(v, cpu, report, limits, bitint),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let bitint: HashSet<usize> = func
        .locals
        .iter()
        .enumerate()
        .filter(|(_, l)| matches!(l.ty, crate::ast::Type::BitInt { .. }))
        .map(|(i, _)| i)
        .collect();
    opt_stmts(&mut func.body, cpu, report, limits, &bitint);
}

#[cfg(test)]
mod bounded_extraction_tests {
    use super::*;

    #[test]
    fn cyclic_selected_node_is_rejected() {
        let mut g = EGraph::new();
        let root = g.add(ENode::Var(0));
        let best = vec![Some(ENode::Unary(UnaryOp::Neg, root))];
        let mut active = vec![false];
        let mut remaining = 100;
        assert_eq!(g.materialize(root, &best, 0, &mut active, &mut remaining, 32), None);
    }
}
