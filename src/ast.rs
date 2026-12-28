use std::collections::HashSet;

use crate::input_budgets::{BudgetError, InvocationBudget};
use crate::span::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
        match (self.lo.checked_add(rhs.lo), self.hi.checked_add(rhs.hi)) {
            (Some(lo),Some(hi)) => Self::range(lo,hi),
            _ => Self::range(i128::MIN,i128::MAX),
        }
    }

    pub fn sub(self, rhs: Self) -> Self {
        match (self.lo.checked_sub(rhs.hi), self.hi.checked_sub(rhs.lo)) {
            (Some(lo),Some(hi)) => Self::range(lo,hi),
            _ => Self::range(i128::MIN,i128::MAX),
        }
    }

    pub fn mul(self, rhs: Self) -> Self {
        let products = [
            self.lo.checked_mul(rhs.lo),
            self.lo.checked_mul(rhs.hi),
            self.hi.checked_mul(rhs.lo),
            self.hi.checked_mul(rhs.hi),
        ];
        let [Some(a),Some(b),Some(c),Some(d)] = products else { return Self::range(i128::MIN,i128::MAX); };
        let products = [a,b,c,d];
        let lo = *products.iter().min().unwrap();
        let hi = *products.iter().max().unwrap();
        let mut r = Self::range(lo, hi);
        if self.is_non_zero() && rhs.is_non_zero() && lo >= Self::MIN_I64 && hi <= Self::MAX_I64 {
            r.non_zero = true;
        }
        r
    }

    /// No host panic and no truncated bound when the abstract domain exceeds i128.
    pub fn div(self, rhs: Self) -> Self {
        if rhs.lo > 0 || rhs.hi < 0 {
            let pairs = [(self.lo,rhs.lo),(self.lo,rhs.hi),(self.hi,rhs.lo),(self.hi,rhs.hi)];
            let mut lo = i128::MAX;
            let mut hi = i128::MIN;
            for (a,b) in pairs {
                let Some(q) = a.checked_div(b) else { return Self::range(i128::MIN,i128::MAX); };
                lo = lo.min(q); hi = hi.max(q);
            }
            Self::range(lo,hi)
        } else {
            let Some(a) = self.lo.checked_abs() else { return Self::range(i128::MIN,i128::MAX); };
            let Some(b) = self.hi.checked_abs() else { return Self::range(i128::MIN,i128::MAX); };
            let max_mag = a.max(b);
            Self::range(-max_mag,max_mag)
        }
    }

    pub fn rem(self, rhs: Self) -> Self {
        let Some(a) = rhs.lo.checked_abs() else { return Self::range(i128::MIN,i128::MAX); };
        let Some(b) = rhs.hi.checked_abs() else { return Self::range(i128::MIN,i128::MAX); };
        let max_div = a.max(b);
        if max_div <= 1 { return Self::exact(0); }
        let bound = max_div - 1;
        if self.lo >= 0 { Self::range(0,self.hi.min(bound)) }
        else if self.hi <= 0 { Self::range(self.lo.max(-bound),0) }
        else { Self::range(-bound,bound) }
    }

    pub fn bit_and(self, rhs: Self) -> Self {
        if let Some(mask) = rhs.as_const() {
            if mask >= 0 {
                let hi = if self.lo >= 0 {
                    self.hi.min(mask as i128)
                } else {
                    mask as i128
                };
                return Self::range(0, hi);
            }
        }
        if let Some(mask) = self.as_const() {
            if mask >= 0 {
                let hi = if rhs.lo >= 0 {
                    rhs.hi.min(mask as i128)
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

/// Phase-typed state of a linear `Future[T]` handle (Phase 3: cancellation).
///
/// The scheduler tracks the *runtime* task state (pending/ready/done/cancelled)
/// in its BSS task table. The type-level phase only distinguishes the linear
/// *handle* states, so that a cancelled future becomes a distinct terminal token
/// that can no longer be awaited/polled and may only be freed.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FuturePhase {
    /// Live future produced by an `async fn`: resolves eagerly, the future
    /// slot holds the resolved value, and `.await` is a plain load.
    Pending,
    /// Live future backed by the Phase-2/4 scheduler (`sched.spawn`,
    /// `io.io_future`, `io.irq_future`): the future slot holds a scheduler
    /// task handle, and `.await` resolves it via `__rt_sched_value`.
    Scheduled,
    /// Cancelled future (terminal token): produced by `sched.cancel`, may only
    /// be freed. Cannot be awaited, polled or valued.
    Cancelled,
}

impl FuturePhase {
    /// The initial phase assigned to a freshly spawned future.
    pub const fn initial() -> Self {
        Self::Pending
    }
}

/// Phase-typed state of a linear `Chan[T]` handle (Phase 3: channels).
///
/// An open channel can be sent to and received from; `chan_close` transitions
/// it to the closed phase, after which it can only be freed.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ChanPhase {
    /// Live channel: can be sent to / received from, or closed.
    Open,
    /// Closed channel (terminal token): produced by `chan_close`, may only
    /// be freed. Cannot be sent to or received from.
    Closed,
}

impl ChanPhase {
    /// The initial phase assigned to a freshly created channel.
    pub const fn initial() -> Self {
        Self::Open
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Type {
    Int(Interval), // Refined or full 64-bit integer
    /// Zig-style arbitrary-bitwidth integer (`i1..i64`, `u1..u64`, e.g. `i1`, `u8`, `u23`, `i32`)!
    BitInt {
        signed: bool,
        bits: u8,
    },
    Float(u32), // 64-bit IEEE-754 float with static error bound in ULPs (0 = strict IEEE-754)
    F32,        // 32-bit IEEE-754 float (`f32`, 4 bytes in arrays/slices!)
    I64x4,      // Explicit 256-bit 4-lane i64 SIMD vector (`[i64; 4]`)
    F64x4,      // Explicit 256-bit 4-lane f64 SIMD vector (`[f64; 4]`)
    Bool,
    Str,
    Void,
    OwnedBuf,                // Linear resource: must be freed exactly once, cannot be used after move
    MappedPages,              // Linear owner of an anonymous OS page mapping
    /// Reserved compiler-internal nominal owner; mandatory SIR validation
    /// rejects it until scoped sharing and lifecycle verification exist.
    ScopedFutexWord,
    /// Reserved worker-side scoped token; not an owning word or a source type.
    /// Verification rejects it until participant lifetime is proved.
    ScopedFutexParticipant,
    DmaBuf,                  // Phase-typed linear DMA buffer (`CpuOwned`: CPU may read/write or submit)
    DmaInFlight,             // Phase-typed linear DMA token (`DeviceOwned`: CPU access forbidden until `dma_complete`!)
    DeviceCap(String),       // Linear exclusive hardware MMIO peripheral capability (`claim_device`..`release_device`)
    IrqCap(String),          // Linear exclusive interrupt-controller capability (`irq_claim`..`irq_release`)
    /// Phase-typed linear channel (Phase 3): a rendezvous/message channel whose
    /// handle carries an `Open`/`Closed` phase. `chan_close` transitions
    /// `Open` -> `Closed`; a closed channel may only be freed.
    Chan(Box<Type>, ChanPhase),
    /// Linear async future: consumed exactly once by `await` (0% unsafe, no Pin).
    /// Phase-typed (Phase 3): the phase tracks the linear-handle state so a
    /// cancelled future is a distinct terminal token that can only be freed.
    Future(Box<Type>, FuturePhase),
    AbiWord { view:Box<Type>, lane:u8 }, // Internal typed (pointer,length) storage lane.
    Sret(String), // Internal nominal write-only aggregate output address. Not source syntax.
    Ref(Box<Type>), // Shared immutable scalar borrow; physical (ptr, 1).
    Array(Box<Type>, usize), // Fixed-size safe array [T; N]
    Slice {
        elem: Box<Type>,
        mutable: bool,
    }, // Zero-copy fat-pointer slice `&[T]` / `&mut [T]` (`(ptr, len)`, 16 bytes)
    Struct(String),          // Nominal struct type
    Enum(String),            // Nominal enum type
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

    /// Parses Zig-style arbitrary-bitwidth integer types (`i1..i64`, `u1..u64`) plus `f32`/`f64`/`usize`/`isize`.
    /// Returns `Err(raw_bits)` when an `i<N>`/`u<N>` token has `<N>` outside `1..=64`.
    pub fn parse_zig_width_type(name: &str) -> Result<Option<Self>, u32> {
        match name {
            "f32" => return Ok(Some(Type::F32)),
            "f64" => return Ok(Some(Type::Float(0))),
            "isize" => return Ok(Some(Type::int())),
            "usize" => {
                return Ok(Some(Type::BitInt {
                    signed: false,
                    bits: 64,
                }))
            }
            _ => {}
        }
        let bytes = name.as_bytes();
        if bytes.len() >= 2 && (bytes[0] == b'i' || bytes[0] == b'u') {
            let digits = &name[1..];
            if digits.bytes().all(|b| b.is_ascii_digit())
                && !(digits.len() > 1 && digits.starts_with('0'))
            {
                if let Ok(w) = digits.parse::<u32>() {
                    if (1..=64).contains(&w) {
                        return Ok(Some(Type::BitInt {
                            signed: bytes[0] == b'i',
                            bits: w as u8,
                        }));
                    }
                    return Err(w);
                }
            }
        }
        Ok(None)
    }

    pub fn is_int(&self) -> bool {
        matches!(self, Type::Int(_) | Type::BitInt { .. })
    }

    pub fn is_unsigned_int(&self) -> bool {
        matches!(self, Type::BitInt { signed: false, .. })
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Type::Float(_) | Type::F32)
    }

    pub fn is_fat_ptr(&self) -> bool {
        matches!(self, Type::Str | Type::Slice { .. } | Type::Ref(_))
    }

    pub fn is_simd(&self) -> bool {
        matches!(self, Type::I64x4 | Type::F64x4)
    }

    pub fn interval(&self) -> Interval {
        match self {
            Type::Int(iv) => *iv,
            Type::BitInt { signed: false, bits } => {
                if *bits >= 64 {
                    Interval::range(0, Interval::MAX_I64)
                } else {
                    Interval::range(0, (1i128 << *bits) - 1)
                }
            }
            Type::BitInt { signed: true, bits } => {
                if *bits >= 64 {
                    Interval::full_i64()
                } else {
                    let h = 1i128 << (*bits - 1);
                    Interval::range(-h, h - 1)
                }
            }
            Type::Bool => Interval::range(0, 1),
            _ => Interval::full_i64(),
        }
    }

    pub fn is_linear(&self) -> bool {
        matches!(
            self,
            Type::OwnedBuf | Type::MappedPages | Type::ScopedFutexWord | Type::ScopedFutexParticipant | Type::DmaBuf | Type::DmaInFlight | Type::DeviceCap(_) | Type::IrqCap(_) | Type::Chan(..) | Type::Future(..)
        )
    }

    /// Checked layout traversal used by the frontend.  The active struct-name
    /// set is a recursion stack (not a global visited set), so repeated lawful
    /// references to the same struct remain valid while true cycles are
    /// rejected.  Every recursive step consumes the invocation's shared node
    /// and nesting budgets.
    pub fn checked_byte_size(
        &self,
        structs: &[StructDef],
        budget: &InvocationBudget,
    ) -> Result<usize, BudgetError> {
        let mut active = HashSet::new();
        let result = self.byte_size_inner(structs, budget, &mut active).and_then(|size| {
            let size_u64 = u64::try_from(size)
                .map_err(|_| BudgetError::overflow("type byte size does not fit u64"))?;
            if size_u64 > budget.limits().allocation_bytes {
                return Err(BudgetError::new(
                    crate::input_budgets::BudgetErrorKind::AllocationBytes,
                    format!("type layout exceeds the {} byte allocation limit", budget.limits().allocation_bytes),
                ));
            }
            Ok(size)
        });
        if let Err(error) = &result {
            budget.record_failure(error.clone());
        }
        result
    }

    pub fn byte_size_with_budget(
        &self,
        structs: &[StructDef],
        budget: &InvocationBudget,
    ) -> Result<usize, BudgetError> {
        self.checked_byte_size(structs, budget)
    }

    fn byte_size_inner(
        &self,
        structs: &[StructDef],
        budget: &InvocationBudget,
        active: &mut HashSet<String>,
    ) -> Result<usize, BudgetError> {
        budget.charge_ast_node()?;
        let _nesting = budget.enter_nesting()?;
        match self {
            Type::BitInt { bits, .. } => Ok(match *bits {
                1..=8 => 1,
                9..=16 => 2,
                17..=32 => 4,
                _ => 8,
            }),
            Type::F32 => Ok(4),
            Type::Int(_)
            | Type::Float(_)
            | Type::Bool
            | Type::OwnedBuf
            | Type::MappedPages
            | Type::ScopedFutexWord
            | Type::ScopedFutexParticipant
            | Type::DmaBuf
            | Type::DmaInFlight
            | Type::DeviceCap(_)
            | Type::IrqCap(_)
            | Type::Chan(..)
            | Type::Enum(_) => Ok(8),
            Type::I64x4 | Type::F64x4 => Ok(32),
            Type::AbiWord {..}|Type::Sret(_) => Ok(8),
            Type::Str | Type::Slice { .. } | Type::Ref(_) => Ok(16),
            Type::Void => Ok(0),
            Type::Array(elem, len) => {
                // A zero-sized element still has a length-driven traversal and
                // clone/work cost.  Bound the count by the same invocation
                // allocation ceiling rather than allowing a zero byte product
                // to hide an enormous array.
                let element = elem.byte_size_inner(structs, budget, active)?;
                let size = element.checked_mul(*len).ok_or_else(|| {
                    BudgetError::overflow("array byte-size multiplication overflow")
                })?;
                let len_u64 = u64::try_from(*len)
                    .map_err(|_| BudgetError::overflow("array length does not fit u64"))?;
                if len_u64 > budget.limits().allocation_bytes {
                    return Err(BudgetError::new(
                        crate::input_budgets::BudgetErrorKind::AllocationBytes,
                        format!("array element count exceeds the {} byte allocation limit", budget.limits().allocation_bytes),
                    ));
                }
                Ok(size)
            }
            Type::Future(inner, _) => inner.byte_size_inner(structs, budget, active),
            Type::Struct(name) => {
                if active.contains(name) {
                    return Err(BudgetError::type_cycle(name));
                }
                // HashSet insertion clones the nominal name and may grow its
                // hash table.  Charge both before either allocation; checking
                // `contains` first keeps lawful repeated references cheap and
                // reserves true cycles for the ordinary cycle diagnostic.
                let needed = active.len().checked_add(1).ok_or_else(|| {
                    BudgetError::overflow("active struct layout set length overflow")
                })?;
                let grow = needed.saturating_sub(active.capacity());
                let slot_bytes = std::mem::size_of::<String>()
                    .checked_add(std::mem::size_of::<usize>())
                    .ok_or_else(|| BudgetError::overflow("layout set slot size overflow"))?;
                budget.charge_allocation(grow, slot_bytes)?;
                budget.charge_allocation_bytes(name.len())?;
                active.try_reserve(1).map_err(|_| {
                    BudgetError::allocation_failed("cannot reserve active struct layout set")
                })?;
                active.insert(name.clone());
                let result = (|| {
                    let Some(def) = structs.iter().find(|s| s.name == *name) else {
                        // Preserve the existing internal fallback for an
                        // unknown nominal name; source-level unknown names are
                        // rejected before layout is requested.
                        return Ok(8);
                    };
                    let mut total = 0usize;
                    for (_, field_ty) in &def.fields {
                        let field = field_ty.byte_size_inner(structs, budget, active)?;
                        total = total.checked_add(field).ok_or_else(|| {
                            BudgetError::overflow("struct byte-size addition overflow")
                        })?;
                    }
                    Ok(total)
                })();
                active.remove(name);
                result
            }
        }
    }

    pub fn checked_bit_size(
        &self,
        structs: &[StructDef],
        budget: &InvocationBudget,
    ) -> Result<usize, BudgetError> {
        let mut active = HashSet::new();
        let result = self.bit_size_inner(structs, budget, &mut active).and_then(|size| {
            let size_u64 = u64::try_from(size)
                .map_err(|_| BudgetError::overflow("type bit size does not fit u64"))?;
            // Compare in bytes without multiplying the injected limit by eight,
            // which could itself overflow for a caller-supplied limit.
            let whole_bytes = size_u64 / 8;
            let remainder = size_u64 % 8;
            if whole_bytes > budget.limits().allocation_bytes
                || (whole_bytes == budget.limits().allocation_bytes && remainder != 0)
            {
                return Err(BudgetError::new(
                    crate::input_budgets::BudgetErrorKind::AllocationBytes,
                    format!("type bit layout exceeds the {} byte allocation limit", budget.limits().allocation_bytes),
                ));
            }
            Ok(size)
        });
        if let Err(error) = &result {
            budget.record_failure(error.clone());
        }
        result
    }

    pub fn bit_size_with_budget(
        &self,
        structs: &[StructDef],
        budget: &InvocationBudget,
    ) -> Result<usize, BudgetError> {
        self.checked_bit_size(structs, budget)
    }

    fn bit_size_inner(
        &self,
        structs: &[StructDef],
        budget: &InvocationBudget,
        active: &mut HashSet<String>,
    ) -> Result<usize, BudgetError> {
        budget.charge_ast_node()?;
        let _nesting = budget.enter_nesting()?;
        match self {
            Type::BitInt { bits, .. } => Ok(*bits as usize),
            Type::Bool => Ok(1),
            Type::F32 => Ok(32),
            Type::Int(_)
            | Type::Float(_)
            | Type::OwnedBuf
            | Type::MappedPages
            | Type::ScopedFutexWord
            | Type::ScopedFutexParticipant
            | Type::DmaBuf
            | Type::DmaInFlight
            | Type::DeviceCap(_)
            | Type::IrqCap(_)
            | Type::Chan(..)
            | Type::Enum(_) => Ok(64),
            Type::I64x4 | Type::F64x4 => Ok(256),
            Type::AbiWord {..}|Type::Sret(_) => Ok(64),
            Type::Str | Type::Slice { .. } | Type::Ref(_) => Ok(128),
            Type::Void => Ok(0),
            Type::Array(elem, len) => {
                // Keep the physical-layout semantics of the original method:
                // array elements are rounded to whole bytes before multiplication.
                let element_bytes = elem.byte_size_inner(structs, budget, active)?;
                let size = element_bytes
                    .checked_mul(8)
                    .and_then(|bits| bits.checked_mul(*len))
                    .ok_or_else(|| BudgetError::overflow("array bit-size multiplication overflow"))?;
                let len_u64 = u64::try_from(*len)
                    .map_err(|_| BudgetError::overflow("array length does not fit u64"))?;
                if len_u64 > budget.limits().allocation_bytes {
                    return Err(BudgetError::new(
                        crate::input_budgets::BudgetErrorKind::AllocationBytes,
                        format!("array element count exceeds the {} byte allocation limit", budget.limits().allocation_bytes),
                    ));
                }
                Ok(size)
            }
            Type::Future(inner, _) => inner.bit_size_inner(structs, budget, active),
            Type::Struct(_) => self
                .byte_size_inner(structs, budget, active)
                .and_then(|bytes| {
                    bytes.checked_mul(8).ok_or_else(|| {
                        BudgetError::overflow("struct bit-size multiplication overflow")
                    })
                }),
        }
    }

    pub fn checked_qword_size(
        &self,
        structs: &[StructDef],
        budget: &InvocationBudget,
    ) -> Result<usize, BudgetError> {
        let result = self
            .checked_byte_size(structs, budget)
            .and_then(|bytes| {
                bytes
                    .checked_add(7)
                    .map(|bytes| bytes / 8)
                    .ok_or_else(|| BudgetError::overflow("qword-size rounding overflow"))
            });
        if let Err(error) = &result {
            budget.record_failure(error.clone());
        }
        result
    }

    pub fn qword_size_with_budget(
        &self,
        structs: &[StructDef],
        budget: &InvocationBudget,
    ) -> Result<usize, BudgetError> {
        self.checked_qword_size(structs, budget)
    }

    // Compatibility entry points for already validated internal SIR layouts.
    // New frontend code must use the checked methods above so failures become
    // E0905 diagnostics rather than a numeric fallback.
    pub fn bit_size(&self, structs: &[StructDef]) -> usize {
        self.checked_bit_size(structs, &InvocationBudget::new())
            .unwrap_or(usize::MAX)
    }

    pub fn byte_size(&self, structs: &[StructDef]) -> usize {
        self.checked_byte_size(structs, &InvocationBudget::new())
            .unwrap_or(usize::MAX)
    }

    pub fn qword_size(&self, structs: &[StructDef]) -> usize {
        self.checked_qword_size(structs, &InvocationBudget::new())
            .unwrap_or(usize::MAX)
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
            Type::BitInt { signed, bits } => {
                format!("{}{}", if *signed { 'i' } else { 'u' }, bits)
            }
            Type::Float(0) => "float".to_string(),
            Type::Float(ulp) => format!("float[<= {ulp} ulp]"),
            Type::F32 => "f32".to_string(),
            Type::I64x4 => "i64x4".to_string(),
            Type::F64x4 => "f64x4".to_string(),
            Type::Bool => "bool".to_string(),
            Type::Str => "str".to_string(),
            Type::Void => "void".to_string(),
            Type::OwnedBuf => "OwnedBuf".to_string(),
            Type::MappedPages => "MappedPages".to_string(),
            Type::ScopedFutexWord => "<internal scoped futex word>".to_string(),
            Type::ScopedFutexParticipant => "<internal scoped futex participant>".to_string(),
            Type::DmaBuf => "DmaBuf".to_string(),
            Type::DmaInFlight => "DmaInFlight".to_string(),
            Type::Chan(inner, ph) => format!("Chan[{}]/{}", inner.display(), match ph {
                ChanPhase::Open => "open",
                ChanPhase::Closed => "closed",
            }),
            Type::DeviceCap(name) => name.clone(),
            Type::IrqCap(name) => name.clone(),
            Type::Ref(inner) => format!("&{}",inner.display()),
            Type::Array(inner, n) => format!("[{}; {}]", inner.display(), n),
            Type::Slice { elem, mutable } => {
                if *mutable {
                    format!("&mut [{}]", elem.display())
                } else {
                    format!("&[{}]", elem.display())
                }
            }
            Type::AbiWord {view,lane}=>format!("abi<{},{}>",view.display(),lane),
            Type::Sret(name) => format!("out<{name}>"),
            Type::Future(inner, ph) => format!("Future[{}]/{}", inner.display(), match ph {
                FuturePhase::Pending => "pending",
                FuturePhase::Scheduled => "scheduled",
                FuturePhase::Cancelled => "cancelled",
            }),
            Type::Struct(name) => name.clone(),
            Type::Enum(name) => name.clone(),
        }
    }

    /// Checks structural compatibility (including `int` literal interoperability with `BitInt` & `&mut [T] -> &[T]`).
    pub fn same_base(&self, other: &Type) -> bool {
        match (self, other) {
            (Type::Int(_), Type::Int(_)) => true,
            (
                Type::BitInt {
                    signed: s1,
                    bits: b1,
                },
                Type::BitInt {
                    signed: s2,
                    bits: b2,
                },
            ) => s1 == s2 && b1 == b2,
            (Type::Int(_), Type::BitInt { .. }) | (Type::BitInt { .. }, Type::Int(_)) => true,
            (Type::Float(_), Type::Float(_))
            | (Type::F32, Type::F32)
            | (Type::Float(_), Type::F32)
            | (Type::F32, Type::Float(_)) => true,
            (Type::I64x4, Type::I64x4) => true,
            (Type::F64x4, Type::F64x4) => true,
            (Type::Bool, Type::Bool) => true,
            (Type::AbiWord {view:a,lane:i},Type::AbiWord {view:b,lane:j})=>i==j&&a.same_base(b),
            (Type::Sret(a),Type::Sret(b)) => a==b,
            (Type::Str, Type::Str) => true,
            (Type::Void, Type::Void) => true,
            (Type::OwnedBuf, Type::OwnedBuf) => true,
            (Type::MappedPages, Type::MappedPages) => true,
            (Type::ScopedFutexWord, Type::ScopedFutexWord) => true,
            (Type::ScopedFutexParticipant, Type::ScopedFutexParticipant) => true,
            (Type::DmaBuf, Type::DmaBuf) => true,
            (Type::DmaInFlight, Type::DmaInFlight) => true,
            (Type::Chan(a, pa), Type::Chan(b, pb)) => *pa == *pb && a.same_base(b),
            (Type::DeviceCap(a), Type::DeviceCap(b)) => a == b,
            (Type::IrqCap(a), Type::IrqCap(b)) => a == b,
            (Type::Future(a, pa), Type::Future(b, pb)) => *pa == *pb && a.same_base(b),
            (Type::Ref(a), Type::Ref(b)) => a.same_base(b),
            (Type::Array(a, na), Type::Array(b, nb)) => na == nb && a.same_base(b),
            (
                Type::Slice {
                    elem: a,
                    mutable: ma,
                },
                Type::Slice {
                    elem: b,
                    mutable: mb,
                },
            ) => (*ma == *mb || !*ma || !*mb) && a.same_base(b),
            (Type::Struct(a), Type::Struct(b)) => a == b,
            (Type::Enum(a), Type::Enum(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<(String, Type)>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EnumDef {
    pub name: String,
    pub variants: Vec<(String, i64)>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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
    /// Number of bytes owned by a value and its descendants, including the
    /// inline `ComptimeVal` slots and heap-backed strings/vectors.  The
    /// traversal is iterative and pre-charges each child before growing the
    /// worklist, so a hostile value cannot cause an unbounded stack or worklist.
    pub fn checked_allocation_size(
        &self,
        budget: &InvocationBudget,
    ) -> Result<usize, BudgetError> {
        let result = (|| {
            budget.ensure_ok()?;
            if budget.limits().nesting_depth == 0 {
                return Err(BudgetError::new(
                    crate::input_budgets::BudgetErrorKind::NestingDepth,
                    "comptime value nesting exceeds the 0 limit",
                ));
            }
            // Do not allocate the worklist before the invocation has accepted
            // the traversal.  The worklist is temporary storage, so its slots
            // are charged separately from the eventual cloned value graph.
            budget.charge_ast_node()?;
            let worklist_slot_bytes = std::mem::size_of::<(&ComptimeVal, usize)>();
            budget.charge_allocation(1, worklist_slot_bytes)?;
            let mut pending = Vec::new();
            pending.try_reserve_exact(1).map_err(|_| {
                BudgetError::allocation_failed("cannot reserve comptime value worklist")
            })?;
            // Depth one is the root, matching parser/type nesting guards.
            pending.push((self, 1usize));
            let mut total = 0usize;
            while let Some((value, depth)) = pending.pop() {
                if depth > budget.limits().nesting_depth {
                    return Err(BudgetError::new(
                        crate::input_budgets::BudgetErrorKind::NestingDepth,
                        format!("comptime value nesting exceeds the {} limit", budget.limits().nesting_depth),
                    ));
                }
                total = total.checked_add(std::mem::size_of::<ComptimeVal>()).ok_or_else(|| {
                    BudgetError::overflow("comptime value byte-size addition overflow")
                })?;
                match value {
                    ComptimeVal::Str(text) => {
                        total = total.checked_add(text.len()).ok_or_else(|| {
                            BudgetError::overflow("comptime string byte-size addition overflow")
                        })?;
                    }
                    ComptimeVal::Array(items) => {
                        if items.is_empty() {
                            continue;
                        }
                        let next = depth.checked_add(1).ok_or_else(|| {
                            BudgetError::overflow("comptime value depth overflow")
                        })?;
                        if next > budget.limits().nesting_depth {
                            return Err(BudgetError::new(
                                crate::input_budgets::BudgetErrorKind::NestingDepth,
                                format!("comptime value nesting exceeds the {} limit", budget.limits().nesting_depth),
                            ));
                        }
                        budget.charge_ast_nodes(items.len())?;
                        budget.charge_allocation(items.len(), worklist_slot_bytes)?;
                        pending.try_reserve_exact(items.len()).map_err(|_| {
                            BudgetError::allocation_failed("cannot reserve comptime value worklist")
                        })?;
                        for item in items {
                            pending.push((item, next));
                        }
                    }
                    ComptimeVal::Struct(name, fields) => {
                        total = total.checked_add(name.len()).ok_or_else(|| {
                            BudgetError::overflow("comptime struct name byte-size overflow")
                        })?;
                        if fields.is_empty() {
                            continue;
                        }
                        let next = depth.checked_add(1).ok_or_else(|| {
                            BudgetError::overflow("comptime value depth overflow")
                        })?;
                        if next > budget.limits().nesting_depth {
                            return Err(BudgetError::new(
                                crate::input_budgets::BudgetErrorKind::NestingDepth,
                                format!("comptime value nesting exceeds the {} limit", budget.limits().nesting_depth),
                            ));
                        }
                        // Charge the field traversal before reading any field
                        // names.  A hostile slice must not get a free pre-pass
                        // merely because its values have not been cloned yet.
                        budget.charge_ast_nodes(fields.len())?;
                        budget.charge_allocation(fields.len(), worklist_slot_bytes)?;
                        // Each field tuple also owns an inline String slot.
                        // The child traversal has already counted its
                        // ComptimeVal slot, so add only the remaining tuple
                        // bytes before reading or cloning any field names.
                        let extra_field_slot_bytes = std::mem::size_of::<(String, ComptimeVal)>()
                            .checked_sub(std::mem::size_of::<ComptimeVal>())
                            .ok_or_else(|| {
                                BudgetError::overflow("comptime field slot layout overflow")
                            })?;
                        let extra_field_bytes = fields.len().checked_mul(extra_field_slot_bytes)
                            .ok_or_else(|| {
                                BudgetError::overflow("comptime field slot byte-size overflow")
                            })?;
                        total = total.checked_add(extra_field_bytes).ok_or_else(|| {
                            BudgetError::overflow("comptime field slot byte-size addition overflow")
                        })?;
                        let mut field_name_bytes = 0usize;
                        for (field_name, _) in fields {
                            field_name_bytes = field_name_bytes.checked_add(field_name.len()).ok_or_else(|| {
                                BudgetError::overflow("comptime field-name byte-size overflow")
                            })?;
                        }
                        total = total.checked_add(field_name_bytes).ok_or_else(|| {
                            BudgetError::overflow("comptime field-name byte-size overflow")
                        })?;
                        pending.try_reserve_exact(fields.len()).map_err(|_| {
                            BudgetError::allocation_failed("cannot reserve comptime struct worklist")
                        })?;
                        for (_, item) in fields {
                            pending.push((item, next));
                        }
                    }
                    ComptimeVal::Int(_)
                    | ComptimeVal::FloatBits(_)
                    | ComptimeVal::Bool(_)
                    | ComptimeVal::Void => {}
                }
            }
            Ok(total)
        })();
        if let Err(error) = &result {
            budget.record_failure(error.clone());
        }
        result
    }

    fn clone_string_owned(text: &str) -> Result<String, BudgetError> {
        let mut cloned = String::new();
        cloned.try_reserve_exact(text.len()).map_err(|_| {
            BudgetError::allocation_failed("cannot clone comptime string")
        })?;
        cloned.push_str(text);
        Ok(cloned)
    }

    /// Clone an already measured graph without charging it again.  Every
    /// allocation still uses `try_reserve_exact`; the aggregate charge was
    /// performed by `clone_with_budget` or `repeat_with_budget` beforehand.
    fn clone_owned(&self) -> Result<Self, BudgetError> {
        Ok(match self {
            Self::Int(value) => Self::Int(*value),
            Self::FloatBits(value) => Self::FloatBits(*value),
            Self::Bool(value) => Self::Bool(*value),
            Self::Str(text) => Self::Str(Self::clone_string_owned(text)?),
            Self::Array(items) => {
                let mut cloned = Vec::new();
                cloned.try_reserve_exact(items.len()).map_err(|_| {
                    BudgetError::allocation_failed("cannot clone comptime array")
                })?;
                for item in items {
                    cloned.push(item.clone_owned()?);
                }
                Self::Array(cloned)
            }
            Self::Struct(name, fields) => {
                let name = Self::clone_string_owned(name)?;
                let mut cloned = Vec::new();
                cloned.try_reserve_exact(fields.len()).map_err(|_| {
                    BudgetError::allocation_failed("cannot clone comptime struct")
                })?;
                for (field_name, value) in fields {
                    let field_name = Self::clone_string_owned(field_name)?;
                    cloned.push((field_name, value.clone_owned()?));
                }
                Self::Struct(name, cloned)
            }
            Self::Void => Self::Void,
        })
    }

    /// Clone a complete owned value only after its graph has been measured and
    /// charged.  The measurement and clone use the caller's invocation budget;
    /// no nested value or clone receives a fresh allowance.
    pub fn clone_with_budget(
        &self,
        budget: &InvocationBudget,
    ) -> Result<Self, BudgetError> {
        let size = self.checked_allocation_size(budget)?;
        budget.charge_allocation_bytes(size)?;
        budget.ensure_ok()?;
        self.clone_owned().map_err(|error| {
            budget.record_failure(error.clone());
            error
        })
    }

    /// Materialize `[self; len]` with checked element/byte accounting before
    /// reserving the vector or cloning any element.  The aggregate charge also
    /// covers zero-sized values: every element still has a vector slot and
    /// clone/drop work.
    pub fn repeat_with_budget(
        &self,
        budget: &InvocationBudget,
        len: usize,
    ) -> Result<Self, BudgetError> {
        let value_size = self.checked_allocation_size(budget)?;
        budget.charge_allocation(len, value_size)?;
        budget.ensure_ok()?;
        let mut values = Vec::new();
        values.try_reserve_exact(len).map_err(|_| {
            let error = BudgetError::allocation_failed(
                "cannot reserve repeated comptime array",
            );
            budget.record_failure(error.clone());
            error
        })?;
        // Do not use resize(len, self.clone()): that creates an additional
        // clone before resize and makes the pre-charge miss one whole value.
        for _ in 0..len {
            let value = self.clone_owned().map_err(|error| {
                budget.record_failure(error.clone());
                error
            })?;
            values.push(value);
        }
        Ok(Self::Array(values))
    }

    /// Derive a value's type only after charging the complete owned graph.
    /// The iterative worklists and resulting `Type` boxes are charged as they
    /// grow as well; delegating to the legacy infallible traversal would leave
    /// a second, unbounded allocation path.
    pub fn to_type_with_budget(
        &self,
        budget: &InvocationBudget,
    ) -> Result<Type, BudgetError> {
        let size = self.checked_allocation_size(budget)?;
        budget.charge_allocation_bytes(size)?;
        budget.ensure_ok()?;
        self.to_type_impl(Some(budget))
    }

    /// Compatibility entry point for already validated values.  Compiler
    /// paths with invocation budgets must use `to_type_with_budget`.
    pub fn to_type(&self) -> Type {
        self.to_type_impl(None)
            .expect("infallible compatibility type derivation failed")
    }

    fn reserve_type_vec<T>(
        values: &mut Vec<T>,
        additional: usize,
        budget: Option<&InvocationBudget>,
    ) -> Result<(), BudgetError> {
        if additional == 0 {
            return Ok(());
        }
        let result: Result<(), BudgetError> = (|| {
            let needed = values.len().checked_add(additional).ok_or_else(|| {
                BudgetError::overflow("type derivation vector length overflow")
            })?;
            let grow = needed.saturating_sub(values.capacity());
            if grow == 0 {
                return Ok(());
            }
            if let Some(budget) = budget {
                budget.charge_allocation(grow, std::mem::size_of::<T>())?;
                values.try_reserve_exact(additional).map_err(|_| {
                    BudgetError::allocation_failed("cannot reserve comptime type worklist")
                })?;
            } else {
                values.reserve(additional);
            }
            Ok(())
        })();
        if let (Some(budget), Err(error)) = (budget, &result) {
            budget.record_failure(error.clone());
        }
        result
    }

    fn charge_type_box(
        budget: Option<&InvocationBudget>,
    ) -> Result<(), BudgetError> {
        if let Some(budget) = budget {
            budget.charge_allocation(1, std::mem::size_of::<Type>())?;
        }
        Ok(())
    }

    fn to_type_impl(
        &self,
        budget: Option<&InvocationBudget>,
    ) -> Result<Type, BudgetError> {
        // Use an explicit postorder worklist rather than recursive calls.  A
        // compile-time value can be deeply nested even after its allocation
        // preflight; deriving its type must not reintroduce call-stack growth.
        enum Frame<'a> {
            Visit(&'a ComptimeVal),
            FinishArray(&'a [ComptimeVal]),
        }

        let mut frames = Vec::new();
        Self::reserve_type_vec(&mut frames, 1, budget)?;
        frames.push(Frame::Visit(self));
        let mut values = Vec::new();
        while let Some(frame) = frames.pop() {
            match frame {
                Frame::Visit(value) => match value {
                    ComptimeVal::Int(v) => {
                        Self::reserve_type_vec(&mut values, 1, budget)?;
                        values.push(Type::Int(Interval::exact(*v)));
                    }
                    ComptimeVal::FloatBits(_) => {
                        Self::reserve_type_vec(&mut values, 1, budget)?;
                        values.push(Type::Float(0));
                    }
                    ComptimeVal::Bool(_) => {
                        Self::reserve_type_vec(&mut values, 1, budget)?;
                        values.push(Type::Bool);
                    }
                    ComptimeVal::Str(_) => {
                        Self::reserve_type_vec(&mut values, 1, budget)?;
                        values.push(Type::Str);
                    }
                    ComptimeVal::Void => {
                        Self::reserve_type_vec(&mut values, 1, budget)?;
                        values.push(Type::Void);
                    }
                    ComptimeVal::Struct(name, _) => {
                        if let Some(budget) = budget {
                            budget.charge_allocation_bytes(name.len())?;
                        }
                        Self::reserve_type_vec(&mut values, 1, budget)?;
                        values.push(Type::Struct(name.clone()));
                    }
                    ComptimeVal::Array(items) => {
                        if let Some(first) = items.first() {
                            Self::reserve_type_vec(&mut frames, 2, budget)?;
                            frames.push(Frame::FinishArray(items));
                            frames.push(Frame::Visit(first));
                        } else {
                            Self::charge_type_box(budget)?;
                            Self::reserve_type_vec(&mut values, 1, budget)?;
                            values.push(Type::Array(Box::new(Type::int()), 0));
                        }
                    }
                },
                Frame::FinishArray(items) => {
                    let inner = values.pop().ok_or_else(|| {
                        BudgetError::allocation_failed("array type frame has no element type")
                    })?;
                    // Generalize element type if array of ints has varied values
                    let generalized = if matches!(&inner, Type::Int(_)) {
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
                    Self::charge_type_box(budget)?;
                    Self::reserve_type_vec(&mut values, 1, budget)?;
                    values.push(Type::Array(Box::new(generalized), items.len()));
                }
            }
        }
        values.pop().ok_or_else(|| {
            BudgetError::allocation_failed("comptime value type traversal produced no result")
        })
    }

}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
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
    /// Exact single-rounding `dst[i] = fma(src_a[i], src_b[i], dst[i])`.
    /// Must not be lowered to a separately rounded multiply and add.
    FmaF64,
    /// Multi-accumulator dot product (`i64`)
    DotI64,
    /// Multi-accumulator dot product (`f64`)
    DotF64,
    /// Dynamic-length `0..n` SIMD `dst[i] = src_a[i] + src_b[i]` (`i64`)
    DynAddI64 { len_slot: usize },
    /// Dynamic-length `0..n` SIMD `dst[i] = src_a[i] + src_b[i]` (`f64`)
    DynAddF64 { len_slot: usize },
    /// Scalar-broadcast affine SIMD `dst[i] = src_a[i] * mul_k + add_b` (`i64`)
    ScaleBiasI64 {
        mul_k: i64,
        add_b: i64,
        dyn_len_slot: Option<usize>,
    },
    /// Two-rounding affine SIMD `dst[i] = (src_a[i] * mul) + add` (`f64`).
    /// Vector chunks and scalar tails must both keep separate rounding.
    ScaleBiasF64 {
        mul_bits: u64,
        add_bits: u64,
        dyn_len_slot: Option<usize>,
    },
}

impl VecLoopKind {
    pub fn dyn_len_slot(&self) -> Option<usize> {
        match self {
            VecLoopKind::DynAddI64 { len_slot } | VecLoopKind::DynAddF64 { len_slot } => {
                Some(*len_slot)
            }
            VecLoopKind::ScaleBiasI64 { dyn_len_slot, .. }
            | VecLoopKind::ScaleBiasF64 { dyn_len_slot, .. } => *dyn_len_slot,
            _ => None,
        }
    }

    pub fn remap_slot<F: Fn(&usize) -> usize>(&self, f: F) -> Self {
        match *self {
            VecLoopKind::DynAddI64 { len_slot } => VecLoopKind::DynAddI64 {
                len_slot: f(&len_slot),
            },
            VecLoopKind::DynAddF64 { len_slot } => VecLoopKind::DynAddF64 {
                len_slot: f(&len_slot),
            },
            VecLoopKind::ScaleBiasI64 {
                mul_k,
                add_b,
                dyn_len_slot,
            } => VecLoopKind::ScaleBiasI64 {
                mul_k,
                add_b,
                dyn_len_slot: dyn_len_slot.map(|s| f(&s)),
            },
            VecLoopKind::ScaleBiasF64 {
                mul_bits,
                add_bits,
                dyn_len_slot,
            } => VecLoopKind::ScaleBiasF64 {
                mul_bits,
                add_bits,
                dyn_len_slot: dyn_len_slot.map(|s| f(&s)),
            },
            other => other,
        }
    }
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
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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
    /// Exact single-rounding fused `a * b + c` (`vfmadd213sd` / `fmadd`).
    /// A backend without exact hardware/software FMA must reject this node.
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
    /// `.await` on a linear future: consumes the future in place and yields the
    /// resolved value T. The future slot is moved out (linearly consumed) — the
    /// compiler proves it is not used again after the await.
    Await {
        future_slot: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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
        /// `true` for `par_for` (deterministic parallel loop over an
        /// index-partitioned range). The body is pure and has no shared
        /// mutable state, so workers run their chunks independently and
        /// join via the wait4 barrier. `false` for an ordinary serial `for`.
        is_parallel: bool,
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
    /// Zero-dispatch native basic-block state machine produced by Polyvariant Futamura Projection:
    /// transitions compile directly to machine `jmp rel32` / `jcc rel32` + fallthrough (0 `pc`, 0 `switch`!)
    CfgGraph {
        entry: usize,
        blocks: Vec<SirCfgBlock>,
    },
    Return(Option<SirExpr>),
    Break,
    Continue,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SirCfgBlock {
    pub id: usize,
    pub stmts: Vec<SirStmt>,
    pub term: SirCfgTerm,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SirCfgTerm {
    Jump(usize),
    Branch {
        cond: SirExpr,
        then_bb: usize,
        else_bb: usize,
    },
    Return(Option<SirExpr>),
    ExitCfg,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LocalSlot {
    pub name: String,
    pub ty: Type,
    pub qword_count: usize, // Number of 8-byte stack slots occupied
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SirFunc {
    pub name: String,
    pub params: Vec<(String, Type, usize)>, // (name, type, local_slot_idx)
    pub ret_ty: Type,
    pub is_pure: bool,
    /// `async fn`: body may contain `await`. The declared return type is the
    /// *value* type T; the generated function actually returns `Future[T]`.
    /// Phase-1 futures are linear stack values (no heap, no Pin).
    pub is_async: bool,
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
    pub egraph_skipped_by_locality: usize,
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
    // P7 witness-gate accounting (integration slice): admitting policy
    // plus per-deny-class counters. Under Legacy/Experimental the
    // rejected_* counters record checker denies that were overridden
    // (rewrite applied anyway); under Certified they count rewrites
    // that were NOT applied. Capsule counters are aggregate.
    pub p7_policy: crate::trust::Policy,
    pub p7_admitted: usize,
    pub p7_rejected_unknown_rule: usize,
    pub p7_rejected_pattern_mismatch: usize,
    pub p7_rejected_operand_type: usize,
    pub p7_rejected_dropped_effect: usize,
    pub p7_rejected_dropped_trap: usize,
    pub p7_capsule_admitted: usize,
    pub p7_capsule_rejected: usize,
    pub incremental_cache_hits: usize,
    // v0.7.0 Complete Futamura Projection Engine (1st + 2nd + 3rd Projections + Direct LIR CFG):
    pub futamura_1st_specializations: usize,
    pub futamura_2nd_compilers: usize,
    pub futamura_3rd_cogens: usize,
    pub futamura_direct_cfg_states: usize,
    pub sroa_scalarized_arrays: usize,
    // Density superoptimization (canonical-form search for loop-free sequences):
    pub density_superoptimized_blocks: usize,
    pub density_instructions_saved: u64,
    // C4 closed-form identity gate (design §C4, S14 — additive
    // field): collapses refused at every policy because the exact
    // identity/range obligation was not discharged.
    pub closed_form_collapses_denied: usize,
    // Phase-5 across-await superoptimizer:
    pub await_folds: usize,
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
    BareMetalX86_64,
}

impl TargetOs {
    pub fn os_name(&self) -> &'static str {
        match self {
            TargetOs::LinuxX86_64 | TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64 => "linux",
            TargetOs::WindowsX86_64 => "windows",
            TargetOs::BareMetalX86_64 => "baremetal",
        }
    }

    pub fn arch_name(&self) -> &'static str {
        match self {
            TargetOs::LinuxX86_64 | TargetOs::WindowsX86_64 | TargetOs::BareMetalX86_64 => "x86_64",
            TargetOs::LinuxAarch64 => "aarch64",
            TargetOs::LinuxRiscv64 => "riscv64",
        }
    }
}
