use crate::span::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    pub lo: i128,
    pub hi: i128,
    pub non_zero: bool,
}

impl Interval {
    pub const MIN_I64: i128 = i64::MIN as i128;
    pub const MAX_I64: i128 = i64::MAX as i128;

    #[inline]
    pub const fn exact(v: i64) -> Self {
        Self {
            lo: v as i128,
            hi: v as i128,
            non_zero: v != 0,
        }
    }

    #[inline]
    pub const fn full_i64() -> Self {
        Self {
            lo: Self::MIN_I64,
            hi: Self::MAX_I64,
            non_zero: false,
        }
    }

    #[inline]
    pub const fn new(lo: i128, hi: i128) -> Self {
        Self::range(lo, hi)
    }

    #[inline]
    pub const fn range(lo: i128, hi: i128) -> Self {
        Self {
            lo,
            hi,
            non_zero: lo > 0 || hi < 0,
        }
    }

    #[inline]
    pub const fn with_non_zero(mut self, nz: bool) -> Self {
        self.non_zero = nz || self.lo > 0 || self.hi < 0;
        self
    }

    #[inline]
    pub const fn is_non_zero(&self) -> bool {
        self.non_zero || self.lo > 0 || self.hi < 0
    }

    #[inline]
    pub const fn as_const(&self) -> Option<i64> {
        if self.lo == self.hi && self.lo >= Self::MIN_I64 && self.lo <= Self::MAX_I64 {
            Some(self.lo as i64)
        } else {
            None
        }
    }

    #[inline]
    pub const fn provably_overflows_i64(&self) -> bool {
        self.lo > Self::MAX_I64 || self.hi < Self::MIN_I64
    }

    #[inline]
    pub fn clamp_i64(self) -> Self {
        if self.lo >= Self::MIN_I64 && self.hi <= Self::MAX_I64 {
            Self {
                lo: self.lo,
                hi: self.hi,
                non_zero: self.non_zero || self.lo > 0 || self.hi < 0,
            }
        } else {
            Self::full_i64()
        }
    }

    pub fn join(self, other: Self) -> Self {
        let lo = self.lo.min(other.lo);
        let hi = self.hi.max(other.hi);
        Self {
            lo,
            hi,
            non_zero: (self.is_non_zero() && other.is_non_zero()) || lo > 0 || hi < 0,
        }
    }

    pub fn add(self, rhs: Self) -> Self {
        let lo = self.lo.saturating_add(rhs.lo);
        let hi = self.hi.saturating_add(rhs.hi);
        Self::range(lo, hi)
    }

    pub fn sub(self, rhs: Self) -> Self {
        let lo = self.lo.saturating_sub(rhs.hi);
        let hi = self.hi.saturating_sub(rhs.lo);
        Self::range(lo, hi)
    }

    pub fn mul(self, rhs: Self) -> Self {
        let products = [
            self.lo.saturating_mul(rhs.lo),
            self.lo.saturating_mul(rhs.hi),
            self.hi.saturating_mul(rhs.lo),
            self.hi.saturating_mul(rhs.hi),
        ];
        let lo = *products.iter().min().unwrap();
        let hi = *products.iter().max().unwrap();
        let mut r = Self::range(lo, hi);
        if self.is_non_zero() && rhs.is_non_zero() && lo >= Self::MIN_I64 && hi <= Self::MAX_I64 {
            r.non_zero = true;
        }
        r
    }

    pub fn div(self, rhs: Self) -> Self {
        if rhs.lo > 0 || rhs.hi < 0 {
            let quotients = [
                self.lo / rhs.lo,
                self.lo / rhs.hi,
                self.hi / rhs.lo,
                self.hi / rhs.hi,
            ];
            let lo = *quotients.iter().min().unwrap();
            let hi = *quotients.iter().max().unwrap();
            Self::range(lo, hi)
        } else {
            let max_mag = self.lo.abs().max(self.hi.abs());
            Self::range(-max_mag, max_mag)
        }
    }

    pub fn rem(self, rhs: Self) -> Self {
        let max_div = rhs.lo.abs().max(rhs.hi.abs());
        if max_div <= 1 {
            return Self::exact(0);
        }
        let bound = max_div - 1;
        if self.lo >= 0 {
            Self::range(0, self.hi.min(bound))
        } else if self.hi <= 0 {
            Self::range(self.lo.max(-bound), 0)
        } else {
            Self::range(-bound, bound)
        }
    }

    pub fn bit_and(self, rhs: Self) -> Self {
        if let Some(mask) = rhs.as_const() {
            if mask >= 0 {
                let hi = if self.lo >= 0 {
                    (self.hi as i64).min(mask) as i128
                } else {
                    mask as i128
                };
                return Self::range(0, hi);
            }
        }
        if let Some(mask) = self.as_const() {
            if mask >= 0 {
                let hi = if rhs.lo >= 0 {
                    (rhs.hi as i64).min(mask) as i128
                } else {
                    mask as i128
                };
                return Self::range(0, hi);
            }
        }
        if self.lo >= 0 && rhs.lo >= 0 {
            Self::range(0, self.hi.min(rhs.hi))
        } else {
            Self::full_i64()
        }
    }

    pub fn display(&self) -> String {
        if self.lo == self.hi {
            format!("[{}]", self.lo)
        } else if self.non_zero && self.lo <= 0 && self.hi >= 0 {
            format!("[{}..{}, != 0]", self.lo, self.hi)
        } else {
            format!("[{}..{}]", self.lo, self.hi)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Int(Interval), // Refined or full 64-bit integer
    Float(u32),    // 64-bit IEEE-754 float with static error bound in ULPs (0 = strict IEEE-754)
    I64x4,         // Explicit 256-bit 4-lane i64 SIMD vector (`[i64; 4]`)
    F64x4,         // Explicit 256-bit 4-lane f64 SIMD vector (`[f64; 4]`)
    Bool,
    Str,
    Void,
    OwnedBuf,                     // Linear resource: must be freed exactly once, cannot be used after move
    Array(Box<Type>, usize),      // Fixed-size safe array [T; N]
    Struct(String),               // Nominal struct type
    Enum(String),                 // Nominal enum type
}

impl Type {
    #[inline]
    pub const fn int() -> Self {
        Type::Int(Interval::full_i64())
    }

    #[inline]
    pub const fn float() -> Self {
        Type::Float(0)
    }

    #[inline]
    pub const fn refined_int(iv: Interval) -> Self {
        Type::Int(iv)
    }

    pub fn is_int(&self) -> bool {
        matches!(self, Type::Int(_))
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Type::Float(_))
    }

    pub fn is_simd(&self) -> bool {
        matches!(self, Type::I64x4 | Type::F64x4)
    }

    pub fn interval(&self) -> Interval {
        match self {
            Type::Int(iv) => *iv,
            Type::Bool => Interval::range(0, 1),
            _ => Interval::full_i64(),
        }
    }

    pub fn is_linear(&self) -> bool {
        matches!(self, Type::OwnedBuf)
    }

    pub fn byte_size(&self, structs: &[StructDef]) -> usize {
        match self {
            Type::Int(_) | Type::Float(_) | Type::Bool | Type::OwnedBuf | Type::Enum(_) => 8,
            Type::I64x4 | Type::F64x4 => 32,
            Type::Str => 16, // (ptr, len) fat slice
            Type::Void => 0,
            Type::Array(elem, len) => elem.byte_size(structs) * len,
            Type::Struct(name) => structs
                .iter()
                .find(|s| s.name == *name)
                .map(|s| s.fields.iter().map(|(_, t)| t.byte_size(structs)).sum())
                .unwrap_or(8),
        }
    }

    pub fn qword_size(&self, structs: &[StructDef]) -> usize {
        (self.byte_size(structs) + 7) / 8
    }

    pub fn display(&self) -> String {
        match self {
            Type::Int(iv) => {
                if iv.lo == Interval::MIN_I64 && iv.hi == Interval::MAX_I64 && !iv.non_zero {
                    "int".to_string()
                } else {
                    format!("int[{}..{}]", iv.lo, iv.hi)
                }
            }
            Type::Float(0) => "float".to_string(),
            Type::Float(ulp) => format!("float[<= {ulp} ulp]"),
            Type::I64x4 => "i64x4".to_string(),
            Type::F64x4 => "f64x4".to_string(),
            Type::Bool => "bool".to_string(),
            Type::Str => "str".to_string(),
            Type::Void => "void".to_string(),
            Type::OwnedBuf => "OwnedBuf".to_string(),
            Type::Array(inner, n) => format!("[{}; {}]", inner.display(), n),
            Type::Struct(name) => name.clone(),
            Type::Enum(name) => name.clone(),
        }
    }

    /// Checks structural compatibility (ignoring refinement narrowing, which is checked with diagnostics).
    pub fn same_base(&self, other: &Type) -> bool {
        match (self, other) {
            (Type::Int(_), Type::Int(_)) => true,
            (Type::Float(_), Type::Float(_)) => true,
            (Type::I64x4, Type::I64x4) => true,
            (Type::F64x4, Type::F64x4) => true,
            (Type::Bool, Type::Bool) => true,
            (Type::Str, Type::Str) => true,
            (Type::Void, Type::Void) => true,
            (Type::OwnedBuf, Type::OwnedBuf) => true,
            (Type::Array(a, na), Type::Array(b, nb)) => na == nb && a.same_base(b),
            (Type::Struct(a), Type::Struct(b)) => a == b,
            (Type::Enum(a), Type::Enum(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<(String, Type)>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDef {
    pub name: String,
    pub variants: Vec<(String, i64)>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComptimeVal {
    Int(i64),
    FloatBits(u64),
    Bool(bool),
    Str(String),
    Array(Vec<ComptimeVal>),
    Struct(String, Vec<(String, ComptimeVal)>),
    Void,
}

impl ComptimeVal {
    pub fn to_type(&self) -> Type {
        match self {
            ComptimeVal::Int(v) => Type::Int(Interval::exact(*v)),
            ComptimeVal::FloatBits(_) => Type::Float(0),
            ComptimeVal::Bool(_) => Type::Bool,
            ComptimeVal::Str(_) => Type::Str,
            ComptimeVal::Array(items) => {
                let inner = items.first().map(|x| x.to_type()).unwrap_or_else(Type::int);
                // Generalize element type if array of ints has varied values
                let generalized = if matches!(inner, Type::Int(_)) {
                    let mut lo = i128::MAX;
                    let mut hi = i128::MIN;
                    for it in items {
                        if let ComptimeVal::Int(v) = it {
                            lo = lo.min(*v as i128);
                            hi = hi.max(*v as i128);
                        }
                    }
                    if lo <= hi {
                        Type::Int(Interval::range(lo, hi))
                    } else {
                        Type::int()
                    }
                } else {
                    inner
                };
                Type::Array(Box::new(generalized), items.len())
            }
            ComptimeVal::Struct(name, _) => Type::Struct(name.clone()),
            ComptimeVal::Void => Type::Void,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    SafeDiv,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReduceOp {
    Add,
    Mul,
    BitXor,
    BitAnd,
    BitOr,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VecLoopKind {
    /// `dst[i] = src_a[i] + src_b[i]` (`i64`)
    AddI64,
    /// `dst[i] = src_a[i] - src_b[i]` (`i64`)
    SubI64,
    /// `dst[i] = src_a[i] ^ src_b[i]` (`i64`)
    XorI64,
    /// `dst[i] = src_a[i]` or streaming fill (uses non-temporal `vmovntdq` + `sfence` when >= 256 KiB!)
    CopyFillI64,
    /// `dst[i] = src_a[i] + src_b[i]` (`float` / `f64`)
    AddF64,
    /// `dst[i] = fma(src_a[i], src_b[i], dst[i])` (`vfmadd213pd` / `fmla`)
    FmaF64,
    /// Multi-accumulator dot product (`i64`)
    DotI64,
    /// Multi-accumulator dot product (`f64`)
    DotF64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OptTier {
    /// Instant single-pass direct emit (zero mid-end passes)
    O0,
    /// SSA-lite + GVN + LICM + DCE + Linear-Scan Regalloc
    O1,
    /// Default: Turchin Supercompiler + Equality-Saturation E-Graphs + SCEV + MemorySSA + SROA + Vectorizer
    O2,
    /// Aggressive Whole-Program: Call-Graph/ICF/Devirt + Tail Calls + Modulo Scheduling + STOKE + PGO + Alive2 Validation
    O3,
}

impl Default for OptTier {
    fn default() -> Self {
        OptTier::O2
    }
}

impl OptTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            OptTier::O0 => "-O0",
            OptTier::O1 => "-O1",
            OptTier::O2 => "-O2",
            OptTier::O3 => "-O3",
        }
    }
}

/// Superoptimizable Intermediate Representation (SIR) expression node.
/// Compact, value-oriented, carries static interval proofs into the superoptimizer & x86_64 backend!
#[derive(Debug, Clone)]
pub enum SirExpr {
    Int(i64),
    FloatBits(u64), // IEEE-754 f64 bit pattern (bit-exact Eq/Hash)
    Bool(bool),
    StrId(usize), // Index into Program rodata string pool
    Var(usize),   // Local slot index
    Binary {
        op: BinOp,
        lhs: Box<SirExpr>,
        rhs: Box<SirExpr>,
        lhs_iv: Interval,
        rhs_iv: Interval,
    },
    FloatBin {
        op: BinOp,
        lhs: Box<SirExpr>,
        rhs: Box<SirExpr>,
        fast_math: bool,
    },
    /// Hardware Fused Multiply-Add `a * b + c` (`vfmadd213sd` / `fmadd`)
    Fma {
        a: Box<SirExpr>,
        b: Box<SirExpr>,
        c: Box<SirExpr>,
    },
    /// Loop-hoisted runtime Granlund-Montgomery unsigned/positive divider (`mulhi_u64(x, mul) >> sh`)
    RuntimeDivMagic {
        dividend: Box<SirExpr>,
        divisor: Box<SirExpr>,
        mul_slot: usize,
        shift_slot: usize,
    },
    Unary {
        op: UnaryOp,
        expr: Box<SirExpr>,
    },
    /// Synthesized hardware / superoptimized idioms!
    Popcnt(Box<SirExpr>),
    Tzcnt(Box<SirExpr>),
    Lzcnt(Box<SirExpr>),
    Bswap(Box<SirExpr>),
    Rotl(Box<SirExpr>, Box<SirExpr>),
    Rotr(Box<SirExpr>, Box<SirExpr>),
    Abs(Box<SirExpr>),
    Min(Box<SirExpr>, Box<SirExpr>),
    Max(Box<SirExpr>, Box<SirExpr>),
    Clamp(Box<SirExpr>, Box<SirExpr>, Box<SirExpr>),
    /// BMI1 idioms (`~a & b` -> `andn`, `x & (x - 1)` -> `blsr`, `x & -x` -> `blsi`)
    AndNot(Box<SirExpr>, Box<SirExpr>),
    Blsr(Box<SirExpr>),
    Blsi(Box<SirExpr>),
    Select {
        cond: Box<SirExpr>,
        then_val: Box<SirExpr>,
        else_val: Box<SirExpr>,
    },
    /// Closed-form O(1) arithmetic series: sum_{i = start}^{end - 1} (a * i + b)
    ClosedFormLinearSum {
        start: Box<SirExpr>,
        end: Box<SirExpr>,
        coeff_a: i64,
        coeff_b: i64,
    },
    /// Closed-form O(1) sum of squares: sum_{i = 0}^{end - 1} i^2
    ClosedFormSquareSum {
        end: Box<SirExpr>,
    },
    /// Closed-form O(1) range XOR: xor_{i = 0}^{end - 1} i
    ClosedFormXorZeroToN {
        end: Box<SirExpr>,
    },
    /// 3-operand x86_64 LEA: base + index * scale + disp (scale in {1, 2, 4, 8})
    Lea {
        base: Option<Box<SirExpr>>,
        index: Box<SirExpr>,
        scale: u8,
        disp: i32,
    },
    ArrayLit {
        slot: usize,
        elems: Vec<SirExpr>,
    },
    ArrayRepeat {
        slot: usize,
        val: Box<SirExpr>,
        len: usize,
    },
    /// Proven bounds-check-free array element load!
    Index {
        base_slot: usize,
        idx: Box<SirExpr>,
        elem_size: usize,
    },
    /// Safe total array load with fallback when index is out of [0..len)
    SafeGetOr {
        base_slot: usize,
        len: usize,
        idx: Box<SirExpr>,
        fallback: Box<SirExpr>,
    },
    StructLit {
        slot: usize,
        fields: Vec<SirExpr>,
    },
    FieldLoad {
        base_slot: usize,
        offset_slots: usize,
    },
    Call {
        func_name: String,
        args: Vec<SirExpr>,
    },
    StdCall {
        func: crate::stdlib::StdFn,
        args: Vec<SirExpr>,
    },
    ParReduce {
        iter_slot: usize,
        start: Box<SirExpr>,
        end: Box<SirExpr>,
        init: Box<SirExpr>,
        op: ReduceOp,
        body_expr: Box<SirExpr>,
    },
}

#[derive(Debug, Clone)]
pub enum SirStmt {
    Let {
        slot: usize,
        init: SirExpr,
    },
    Assign {
        slot: usize,
        val: SirExpr,
    },
    IndexAssign {
        base_slot: usize,
        idx: SirExpr,
        val: SirExpr,
    },
    FieldAssign {
        base_slot: usize,
        offset_slots: usize,
        val: SirExpr,
    },
    Expr(SirExpr),
    If {
        cond: SirExpr,
        then_body: Vec<SirStmt>,
        else_body: Vec<SirStmt>,
    },
    While {
        cond: SirExpr,
        body: Vec<SirStmt>,
    },
    ForRange {
        iter_slot: usize,
        start: SirExpr,
        end: SirExpr,
        body: Vec<SirStmt>,
    },
    /// Multi-way switch lowered to Jump Table, 64-bit Bitmask (`bt`), Binary Tree, or Linear Chain!
    Switch {
        scrut: SirExpr,
        cases: Vec<(Vec<i64>, Vec<SirStmt>)>,
        default_body: Vec<SirStmt>,
    },
    /// General auto-vectorized + modulo-scheduled SIMD loop (`ymm`/`zmm`/`NEON`/`RVV`)
    SimdVecLoop {
        kind: VecLoopKind,
        dst_slot: usize,
        src_a: usize,
        src_b: Option<usize>,
        len: usize,
        non_temporal: bool,
    },
    /// Hardware software-pipelined cache prefetch (`prefetcht0 [base + idx*8]`)
    Prefetch {
        base_slot: usize,
        idx: SirExpr,
    },
    /// Zero-stack O(1) self-tail-call jump (`TailCallSelf`)
    TailCallSelf {
        args: Vec<SirExpr>,
    },
    Return(Option<SirExpr>),
    Break,
    Continue,
}

#[derive(Debug, Clone)]
pub struct LocalSlot {
    pub name: String,
    pub ty: Type,
    pub qword_count: usize, // Number of 8-byte stack slots occupied
}

#[derive(Debug, Clone)]
pub struct SirFunc {
    pub name: String,
    pub params: Vec<(String, Type, usize)>, // (name, type, local_slot_idx)
    pub ret_ty: Type,
    pub is_pure: bool,
    pub locals: Vec<LocalSlot>,
    pub body: Vec<SirStmt>,
    pub span: Span,
}

#[derive(Debug, Clone, Default)]
pub struct SuperoptReport {
    pub loops_collapsed_o1: usize,
    pub hardware_idioms_synthesized: usize,
    pub magic_divisions_synthesized: usize,
    pub lea_fusions: usize,
    pub branchless_selects: usize,
    pub algebraic_rewrites: usize,
    pub bounds_checks_eliminated_by_proof: usize,
    pub comptime_folds: usize,
    // Turchin Supercompilation metrics:
    pub supercomp_driving_steps: usize,
    pub supercomp_branches_pruned: usize,
    pub supercomp_deforestations: usize,
    pub supercomp_futamura_projections: usize,
    pub supercomp_kmp_automata: usize,
    pub supercomp_whistle_generalizations: usize,
    // Advanced Next-Gen Compiler Pipeline metrics (Items #1–#28):
    pub egraph_saturations: usize,
    pub ssa_gvn_eliminations: usize,
    pub licm_hoists: usize,
    pub dce_eliminations: usize,
    pub memory_ssa_forwards: usize,
    pub dse_eliminations: usize,
    pub sroa_scalarized_aggregates: usize,
    pub escape_stack_promotions: usize,
    pub scev_bounds_proven: usize,
    pub scev_trip_counts: usize,
    pub loop_nests_transformed: usize,
    pub modulo_scheduled_loops: usize,
    pub loops_auto_vectorized: usize,
    pub runtime_invariants_hoisted: usize,
    pub tail_calls_optimized: usize,
    pub whole_prog_inlined: usize,
    pub icf_merged_funcs: usize,
    pub dead_funcs_pruned: usize,
    pub switches_optimized: usize,
    pub regalloc_coalesced_moves: usize,
    pub regalloc_colored_slots: usize,
    pub shrink_wrapped_funcs: usize,
    pub fma_contractions: usize,
    pub multiversioned_funcs: usize,
    pub stoke_synthesized_blocks: usize,
    pub alive2_validated_rewrites: usize,
    pub incremental_cache_hits: usize,
    pub estimated_cycles_saved: u64,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct CompiledProgram {
    pub funcs: Vec<SirFunc>,
    pub strings: Vec<String>,
    pub structs: Vec<StructDef>,
    pub enums: Vec<EnumDef>,
    pub report: SuperoptReport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetOs {
    LinuxX86_64,
    WindowsX86_64,
    LinuxAarch64,
    LinuxRiscv64,
}

impl TargetOs {
    pub fn os_name(&self) -> &'static str {
        match self {
            TargetOs::LinuxX86_64 | TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64 => "linux",
            TargetOs::WindowsX86_64 => "windows",
        }
    }

    pub fn arch_name(&self) -> &'static str {
        match self {
            TargetOs::LinuxX86_64 | TargetOs::WindowsX86_64 => "x86_64",
            TargetOs::LinuxAarch64 => "aarch64",
            TargetOs::LinuxRiscv64 => "riscv64",
        }
    }
}
