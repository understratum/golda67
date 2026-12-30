use std::collections::{HashMap, VecDeque};
use std::mem::size_of;
use std::sync::Mutex;

use crate::ast::{CompiledProgram, OptTier, SirFunc, StructDef, SuperoptReport};
use crate::cpu::CpuFeatures;
use crate::input_budgets::InvocationBudget;
use crate::trust::Policy;

/// Compilation Budget Tiers (`-O0`..`-O3`) + Incremental Function-Hash Cache +
/// Deterministic Scoped-Thread Parallel Optimizer (`src/tiers.rs`, Item #28).
///
/// Optimization policy (latency is measured, not guaranteed):
/// - `-O0`: No mid-end passes; diagnostic codegen with mandatory validation.
/// - `-O1`: Fast local superoptimization + SSA/GVN/DCE + Linear-Scan RegAlloc.
/// - `-O2` (Default): Turchin Supercompiler + Whole-Program Inlining/TCO/ICF + SROA/Escape +
///   SCEV + Loop-Nest + Equality Saturation E-Graphs + Auto-Vectorizer + PGO/Switch.
/// - `-O3`: Full 28-pillar pipeline adding STOKE Bitvector Synthesis, Multi-Versioning, and bounded scalar differential validation.

// Hashes select buckets only. Exact inputs remain authoritative, including
// layouts and every CPU field. This cache contains candidates, not proof receipts.
// Bump policy: the cache lives only in process memory and is never written to
// disk, so a bump is not needed today. It IS required for any change to the key's
// field set or to pass semantics, and becomes critical once a persistent cache exists.
const CACHE_SCHEMA: u32 = 2;
const FUNCTION_CACHE_ENTRY_CAP: usize = 2048;
const FUNCTION_CACHE_BYTE_CAP: usize = 64 * 1024 * 1024;

#[derive(Debug)]
struct CacheEntry {
    input: SirFunc,
    structs: Vec<StructDef>,
    tier: OptTier,
    cpu: CpuFeatures,
    policy: Policy,
    output: SirFunc,
    report: SuperoptReport,
}

// The slot metadata is inline cache bookkeeping, not part of the exact key.
struct CacheSlot {
    id: u64,
    bytes: usize,
    entry: CacheEntry,
}

// Logical retained size is exactly
//   size_of::<CacheSlot>() + heap(input) + heap(structs) + heap(cpu)
//   + heap(output) + heap(report).
// heap(String) is its capacity; heap(Vec<T>) is capacity * size_of::<T>()
// plus the heap sizes of its elements; heap(Box<T>) is size_of::<T>() plus
// heap(T); heap(Option<T>) is heap(T); tuples and structs sum their
// heap-bearing fields. Thus inline metadata, every nested SIR/type, struct
// metadata, CPU/profile strings, report notes, and payload Vec capacities are
// included once. Cache HashMap/bucket-Vec allocations and allocator padding
// are excluded; all size arithmetic is checked and overflow rejects insertion.
struct RetainedSize(Option<usize>);
impl RetainedSize {
    fn new(bytes: usize) -> Self { Self(Some(bytes)) }
    fn add(&mut self, bytes: usize) {
        self.0 = self.0.and_then(|total| total.checked_add(bytes));
    }
    fn add_capacity<T>(&mut self, capacity: usize) {
        match capacity.checked_mul(size_of::<T>()) {
            Some(bytes) => self.add(bytes),
            None => self.0 = None,
        }
    }
    fn finish(self) -> Option<usize> { self.0 }
}

trait RetainedHeapSize {
    fn retained_heap_size(&self, size: &mut RetainedSize);
}
impl RetainedHeapSize for String {
    fn retained_heap_size(&self, size: &mut RetainedSize) { size.add(self.capacity()); }
}
impl<T: RetainedHeapSize> RetainedHeapSize for Vec<T> {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        size.add_capacity::<T>(self.capacity());
        for item in self { item.retained_heap_size(size); }
    }
}
impl<T: RetainedHeapSize> RetainedHeapSize for Box<T> {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        size.add(size_of::<T>());
        (**self).retained_heap_size(size);
    }
}
impl<T: RetainedHeapSize> RetainedHeapSize for Option<T> {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        if let Some(value) = self { value.retained_heap_size(size); }
    }
}
impl<A: RetainedHeapSize, B: RetainedHeapSize> RetainedHeapSize for (A, B) {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        self.0.retained_heap_size(size);
        self.1.retained_heap_size(size);
    }
}
impl<A: RetainedHeapSize, B: RetainedHeapSize, C: RetainedHeapSize> RetainedHeapSize for (A, B, C) {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        self.0.retained_heap_size(size);
        self.1.retained_heap_size(size);
        self.2.retained_heap_size(size);
    }
}
macro_rules! no_heap_size {
    ($($ty:ty),+ $(,)?) => {$(
        impl RetainedHeapSize for $ty {
            fn retained_heap_size(&self, _size: &mut RetainedSize) {}
        }
    )+};
}
no_heap_size!(bool, u8, u16, u32, u64, u128, i8, i16, i32, i64, i128, usize);

impl RetainedHeapSize for crate::ast::Type {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        use crate::ast::Type;
        match self {
            Type::DeviceCap(name) | Type::IrqCap(name) | Type::Sret(name)
            | Type::Struct(name) | Type::Enum(name) => name.retained_heap_size(size),
            Type::Chan(inner, _) | Type::Future(inner, _) | Type::Ref(inner)
            | Type::Array(inner, _) => inner.retained_heap_size(size),
            Type::AbiWord { view, .. } => view.retained_heap_size(size),
            Type::Slice { elem, .. } => elem.retained_heap_size(size),
            Type::Int(_) | Type::BitInt { .. } | Type::Float(_) | Type::F32
            | Type::I64x4 | Type::F64x4 | Type::Bool | Type::Str | Type::Void
            | Type::OwnedBuf | Type::MappedPages | Type::ScopedFutexWord
            | Type::ScopedFutexParticipant | Type::DmaBuf | Type::DmaInFlight => {}
        }
    }
}

impl RetainedHeapSize for crate::ast::SirExpr {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        use crate::ast::SirExpr;
        match self {
            SirExpr::Binary { lhs, rhs, .. } | SirExpr::FloatBin { lhs, rhs, .. } => {
                lhs.retained_heap_size(size); rhs.retained_heap_size(size);
            }
            SirExpr::Rotl(a, b) | SirExpr::Rotr(a, b) | SirExpr::Min(a, b)
            | SirExpr::Max(a, b) | SirExpr::AndNot(a, b) => {
                a.retained_heap_size(size); b.retained_heap_size(size);
            }
            SirExpr::Fma { a, b, c } => {
                a.retained_heap_size(size); b.retained_heap_size(size); c.retained_heap_size(size);
            }
            SirExpr::RuntimeDivMagic { dividend, divisor, .. } => {
                dividend.retained_heap_size(size); divisor.retained_heap_size(size);
            }
            SirExpr::Unary { expr, .. } => expr.retained_heap_size(size),
            SirExpr::Popcnt(expr) | SirExpr::Tzcnt(expr) | SirExpr::Lzcnt(expr)
            | SirExpr::Bswap(expr) | SirExpr::Abs(expr) | SirExpr::Blsr(expr)
            | SirExpr::Blsi(expr) => expr.retained_heap_size(size),
            SirExpr::Clamp(a, b, c) => {
                a.retained_heap_size(size); b.retained_heap_size(size); c.retained_heap_size(size);
            }
            SirExpr::Select { cond, then_val, else_val } => {
                cond.retained_heap_size(size); then_val.retained_heap_size(size);
                else_val.retained_heap_size(size);
            }
            SirExpr::ClosedFormLinearSum { start, end, .. } => {
                start.retained_heap_size(size); end.retained_heap_size(size);
            }
            SirExpr::ClosedFormSquareSum { end } | SirExpr::ClosedFormXorZeroToN { end } => {
                end.retained_heap_size(size);
            }
            SirExpr::Lea { base, index, .. } => {
                base.retained_heap_size(size); index.retained_heap_size(size);
            }
            SirExpr::ArrayLit { elems, .. } => elems.retained_heap_size(size),
            SirExpr::ArrayRepeat { val, .. } => val.retained_heap_size(size),
            SirExpr::Index { idx, .. } => idx.retained_heap_size(size),
            SirExpr::SafeGetOr { idx, fallback, .. } => {
                idx.retained_heap_size(size); fallback.retained_heap_size(size);
            }
            SirExpr::StructLit { fields, .. } => fields.retained_heap_size(size),
            SirExpr::Call { func_name, args } => {
                func_name.retained_heap_size(size); args.retained_heap_size(size);
            }
            SirExpr::StdCall { args, .. } => args.retained_heap_size(size),
            SirExpr::ParReduce { start, end, init, body_expr, .. } => {
                start.retained_heap_size(size); end.retained_heap_size(size);
                init.retained_heap_size(size); body_expr.retained_heap_size(size);
            }
            SirExpr::Int(_) | SirExpr::FloatBits(_) | SirExpr::Bool(_)
            | SirExpr::StrId(_) | SirExpr::Var(_) | SirExpr::FieldLoad { .. }
            | SirExpr::Await { .. } => {}
        }
    }
}

impl RetainedHeapSize for crate::ast::SirStmt {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        use crate::ast::SirStmt;
        match self {
            SirStmt::Let { init: expr, .. } | SirStmt::Assign { val: expr, .. }
            | SirStmt::FieldAssign { val: expr, .. } | SirStmt::Expr(expr) => {
                expr.retained_heap_size(size);
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                idx.retained_heap_size(size); val.retained_heap_size(size);
            }
            SirStmt::If { cond, then_body, else_body } => {
                cond.retained_heap_size(size); then_body.retained_heap_size(size);
                else_body.retained_heap_size(size);
            }
            SirStmt::While { cond, body } => {
                cond.retained_heap_size(size); body.retained_heap_size(size);
            }
            SirStmt::ForRange { start, end, body, .. } => {
                start.retained_heap_size(size); end.retained_heap_size(size);
                body.retained_heap_size(size);
            }
            SirStmt::Switch { scrut, cases, default_body } => {
                scrut.retained_heap_size(size); cases.retained_heap_size(size);
                default_body.retained_heap_size(size);
            }
            SirStmt::Prefetch { idx, .. } => idx.retained_heap_size(size),
            SirStmt::TailCallSelf { args } => args.retained_heap_size(size),
            SirStmt::CfgGraph { blocks, .. } => blocks.retained_heap_size(size),
            SirStmt::Return(expr) => expr.retained_heap_size(size),
            SirStmt::SimdVecLoop { .. } | SirStmt::Break | SirStmt::Continue => {}
        }
    }
}

impl RetainedHeapSize for crate::ast::SirCfgBlock {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        self.stmts.retained_heap_size(size);
        self.term.retained_heap_size(size);
    }
}
impl RetainedHeapSize for crate::ast::SirCfgTerm {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        match self {
            Self::Branch { cond, .. } => cond.retained_heap_size(size),
            Self::Return(expr) => expr.retained_heap_size(size),
            Self::Jump(_) | Self::ExitCfg => {}
        }
    }
}
impl RetainedHeapSize for crate::ast::LocalSlot {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        self.name.retained_heap_size(size);
        self.ty.retained_heap_size(size);
    }
}
impl RetainedHeapSize for SirFunc {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        self.name.retained_heap_size(size);
        self.params.retained_heap_size(size);
        self.ret_ty.retained_heap_size(size);
        self.locals.retained_heap_size(size);
        self.body.retained_heap_size(size);
    }
}
impl RetainedHeapSize for StructDef {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        self.name.retained_heap_size(size);
        self.fields.retained_heap_size(size);
    }
}
impl RetainedHeapSize for CpuFeatures {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        self.profile_name.retained_heap_size(size);
        self.model_name.retained_heap_size(size);
        self.vendor.retained_heap_size(size);
    }
}
impl RetainedHeapSize for SuperoptReport {
    fn retained_heap_size(&self, size: &mut RetainedSize) { self.notes.retained_heap_size(size); }
}
impl RetainedHeapSize for CacheEntry {
    fn retained_heap_size(&self, size: &mut RetainedSize) {
        self.input.retained_heap_size(size);
        self.structs.retained_heap_size(size);
        self.cpu.retained_heap_size(size);
        self.output.retained_heap_size(size);
        self.report.retained_heap_size(size);
    }
}

fn retained_entry_size(entry: &CacheEntry) -> Option<usize> {
    let mut size = RetainedSize::new(size_of::<CacheSlot>());
    entry.retained_heap_size(&mut size);
    size.finish()
}

struct FunctionCache {
    buckets: HashMap<u64, Vec<CacheSlot>>,
    entries: usize,
    retained_bytes: usize,
    oldest: VecDeque<(u64, u64)>,
    next_id: u64,
    entry_cap: usize,
    byte_cap: usize,
}
impl Default for FunctionCache {
    fn default() -> Self {
        Self {
            buckets: HashMap::new(),
            entries: 0,
            retained_bytes: 0,
            oldest: VecDeque::new(),
            next_id: 0,
            entry_cap: FUNCTION_CACHE_ENTRY_CAP,
            byte_cap: FUNCTION_CACHE_BYTE_CAP,
        }
    }
}
impl FunctionCache {
    #[cfg(test)]
    fn with_limits(entry_cap: usize, byte_cap: usize) -> Self {
        Self { entry_cap, byte_cap, ..Self::default() }
    }
    /// Test-only shorthand for the Legacy policy; production uses `lookup_with_policy`.
    #[cfg(test)]
    fn lookup(&self, hash:u64, input:&SirFunc, structs:&[StructDef], tier:OptTier, cpu:&CpuFeatures)
        -> Option<(SirFunc,SuperoptReport)> {
        self.lookup_with_policy(hash,input,structs,tier,cpu,Policy::Legacy)
    }
    fn lookup_with_policy(&self, hash:u64, input:&SirFunc, structs:&[StructDef], tier:OptTier, cpu:&CpuFeatures, policy:Policy)
        -> Option<(SirFunc,SuperoptReport)> {
        self.buckets.get(&hash)?.iter().find(|slot|
            slot.entry.tier==tier && slot.entry.cpu==*cpu && slot.entry.policy==policy
            && slot.entry.structs==structs && slot.entry.input==*input)
            .map(|slot|(slot.entry.output.clone(),slot.entry.report.clone()))
    }
    fn evict_oldest(&mut self) -> Option<()> {
        let (hash, id) = *self.oldest.front()?;
        let (index, bytes) = {
            let bucket = self.buckets.get(&hash)?;
            let index = bucket.iter().position(|slot| slot.id == id)?;
            (index, bucket[index].bytes)
        };
        let retained_bytes = self.retained_bytes.checked_sub(bytes)?;
        let entries = self.entries.checked_sub(1)?;
        self.oldest.pop_front();
        let empty = {
            let bucket = self.buckets.get_mut(&hash).expect("oldest cache bucket disappeared");
            bucket.remove(index);
            bucket.is_empty()
        };
        self.retained_bytes = retained_bytes;
        self.entries = entries;
        if empty { self.buckets.remove(&hash); }
        Some(())
    }
    /// Insert in FIFO order, evicting oldest slots until both caps fit. An
    /// individually oversized entry is refused before mutation; the caller
    /// always returns the freshly computed function, so refusal is only a miss.
    fn insert(&mut self, hash:u64, entry:CacheEntry) {
        let Some(bytes) = retained_entry_size(&entry) else { return; };
        if self.entry_cap == 0 || bytes > self.byte_cap { return; }
        // Reject arithmetic overflow before evicting anything; never wrap.
        if self.retained_bytes.checked_add(bytes).is_none() { return; }
        let id = self.next_id;
        let Some(next_id) = id.checked_add(1) else { return; };
        let retained_bytes = loop {
            let Some(total) = self.retained_bytes.checked_add(bytes) else { return; };
            if self.entries < self.entry_cap && total <= self.byte_cap { break total; }
            if self.evict_oldest().is_none() { return; }
        };
        let Some(entries) = self.entries.checked_add(1) else { return; };
        self.buckets.entry(hash).or_default().push(CacheSlot { id, bytes, entry });
        self.oldest.push_back((hash, id));
        self.entries = entries;
        self.retained_bytes = retained_bytes;
        self.next_id = next_id;
    }
    /// Budgeted counterpart of `insert`.  The existing retained-entry measure
    /// is charged only when the entry will actually be retained.  The dry-run
    /// below mirrors the legacy eviction loop without mutating the cache, so a
    /// budget failure cannot evict an old entry or publish a partial insertion.
    fn insert_with_budget(
        &mut self,
        hash: u64,
        entry: CacheEntry,
        budget: &InvocationBudget,
    ) -> Result<(), (crate::input_budgets::BudgetError, CacheEntry)> {
        let Some(bytes) = retained_entry_size(&entry) else { return Ok(()); };
        if self.entry_cap == 0 || bytes > self.byte_cap { return Ok(()); }
        if self.retained_bytes.checked_add(bytes).is_none() { return Ok(()); }
        let id = self.next_id;
        let Some(next_id) = id.checked_add(1) else { return Ok(()); };
        if self.entries.checked_add(1).is_none() { return Ok(()); }

        // Determine the exact number of legacy FIFO evictions before charging
        // or mutating.  This is control-flow planning, not a new size formula.
        let (evictions, final_retained_bytes) = {
            let mut entries = self.entries;
            let mut retained_bytes = self.retained_bytes;
            let mut oldest = self.oldest.iter();
            let mut count = 0usize;
            loop {
                let Some(total) = retained_bytes.checked_add(bytes) else { return Ok(()); };
                if entries < self.entry_cap && total <= self.byte_cap { break (count, total); }
                let Some((hash, id)) = oldest.next() else { return Ok(()); };
                let Some(slot_bytes) = self.buckets.get(hash).and_then(|bucket| {
                    bucket.iter().find(|slot| slot.id == *id).map(|slot| slot.bytes)
                }) else { return Ok(()); };
                let Some(next_retained) = retained_bytes.checked_sub(slot_bytes) else { return Ok(()); };
                let Some(next_entries) = entries.checked_sub(1) else { return Ok(()); };
                retained_bytes = next_retained;
                entries = next_entries;
                count += 1;
            }
        };

        // Charge before the first eviction or HashMap/Vec allocation.  The
        // logical unit is exactly the existing retained_entry_size bound;
        // HashMap bucket storage and allocator padding remain outside it.
        if let Err(error) = budget.charge_allocation_bytes(bytes) {
            return Err((error, entry));
        }
        for _ in 0..evictions {
            if self.evict_oldest().is_none() {
                // The dry-run and mutation use the same &mut self state.  Keep
                // this defensive check fail-closed if that invariant breaks.
                let error = crate::input_budgets::BudgetError::allocation_failed(
                    "function cache eviction plan changed during insertion",
                );
                budget.record_failure(error.clone());
                return Err((error, entry));
            }
        }
        let entries = self.entries.checked_add(1).expect("entry count was checked before charging");
        self.buckets.entry(hash).or_default().push(CacheSlot { id, bytes, entry });
        self.oldest.push_back((hash, id));
        self.entries = entries;
        self.retained_bytes = final_retained_bytes;
        self.next_id = next_id;
        Ok(())
    }
}
static INCREMENTAL_FUNC_CACHE: Mutex<Option<FunctionCache>> = Mutex::new(None);

fn fnv1a_hash_func(func:&SirFunc, structs:&[StructDef], tier:OptTier, cpu:&CpuFeatures)->u64 {
    use std::hash::{Hash,Hasher};
    struct Fnv(u64);
    impl Hasher for Fnv {
        fn finish(&self)->u64 { self.0 }
        fn write(&mut self,bytes:&[u8]) {
            for b in bytes { self.0^=u64::from(*b); self.0=self.0.wrapping_mul(0x0100_0000_01b3); }
        }
    }
    let mut h=Fnv(0xcbf2_9ce4_8422_2325);
    CACHE_SCHEMA.hash(&mut h);
    func.hash(&mut h);
    structs.hash(&mut h);
    tier.hash(&mut h);
    cpu.hash(&mut h);
    h.finish()
}

// This is a second, independently bounded operation scan after mandatory SIR
// verification. It rejects nested reserved metadata and forged calls even
// without direct nominal metadata; it does not authorize any candidate or
// prove optimizer preservation.
fn reject_scoped_optimization(prog:&CompiledProgram)->Result<(),crate::diag::Diagnostic> {
    crate::sir_scope_confinement::reject_optimizer_operations(prog,
        crate::sir_verify::VerificationLimits::default().max_nodes)
}

/// Check an invocation budget without charging it. The legacy tier path passes
/// `None` and therefore retains its original behavior, including no budget
/// boundary checks. Budgeted callers share the caller's invocation budget.
fn ensure_tier_budget(
    budget: Option<&InvocationBudget>,
    prog: &CompiledProgram,
) -> Result<(), crate::diag::Diagnostic> {
    if let Some(budget) = budget {
        let span = prog
            .funcs
            .first()
            .map(|function| function.span)
            .unwrap_or_else(|| crate::span::Span::new(0, 0));
        budget
            .ensure_ok()
            .map_err(|error| budget.resource_diagnostic(span, &error))?;
    }
    Ok(())
}

pub fn optimize_program_with_tier(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
) -> Result<SuperoptReport, crate::diag::Diagnostic> {
    optimize_program_with_tier_policy(prog, tier, cpu, pgo_weights, crate::trust::Policy::Legacy)
}

/// Budgeted counterpart of [`optimize_program_with_tier`]. The supplied budget
/// is shared with the frontend and is never replaced by a fresh allowance.
pub fn optimize_program_with_tier_with_budget(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
    budget: &InvocationBudget,
) -> Result<SuperoptReport, crate::diag::Diagnostic> {
    optimize_program_with_tier_policy_with_budget(
        prog,
        tier,
        cpu,
        pgo_weights,
        crate::trust::Policy::Legacy,
        budget,
    )
}

pub fn optimize_program_with_tier_policy(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
    policy: crate::trust::Policy,
) -> Result<SuperoptReport, crate::diag::Diagnostic> {
    optimize_program_with_tier_policy_inner(prog, tier, cpu, pgo_weights, policy, None).map(|(report,_)|report)
}

/// Crate-internal (P2 S3): the legacy policy path, also returning the structural
/// facts of the optimizer's final verification of `prog`. Used by the budget-free
/// compile handoff; the public signatures above are unchanged.
pub(crate) fn optimize_program_with_tier_policy_facts(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
    policy: crate::trust::Policy,
) -> Result<(SuperoptReport, crate::verified::StructuralFacts), crate::diag::Diagnostic> {
    optimize_program_with_tier_policy_inner(prog, tier, cpu, pgo_weights, policy, None)
}

/// Budgeted counterpart of [`optimize_program_with_tier_policy`]. The caller's
/// invocation budget is shared by Phase B, structural verification, Phase C
/// workers/cache insertion, and the O3 translation capsule. Legacy entry points
/// pass `None` and retain their original unbudgeted behavior.
pub fn optimize_program_with_tier_policy_with_budget(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
    policy: crate::trust::Policy,
    budget: &InvocationBudget,
) -> Result<SuperoptReport, crate::diag::Diagnostic> {
    optimize_program_with_tier_policy_inner(prog, tier, cpu, pgo_weights, policy, Some(budget)).map(|(report,_)|report)
}

fn optimize_program_with_tier_policy_inner(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
    policy: crate::trust::Policy,
    budget: Option<&InvocationBudget>,
) -> Result<(SuperoptReport, crate::verified::StructuralFacts), crate::diag::Diagnostic> {
    ensure_tier_budget(budget, prog)?;
    // The legacy verifier entry points intentionally do not install a guard.
    // Install one only for the budgeted tiers invocation so every existing
    // structural verification pass observes the caller's shared counters.
    let _guard = budget.map(|budget| crate::verifier_budget::Guard::new(budget));
    // Mandatory entry pass. Its facts are the result unless a later pass changes
    // the program; the O0 and scoped early returns change nothing after it.
    // This is the same single structural pass as verify_program, with call edges.
    let mut facts = crate::verified::verify_structural_facts(prog)?;
    let mut total_report = std::mem::take(&mut prog.report);
    total_report.p7_policy = policy;
    // A program that passes mandatory verification but still trips the
    // independent scoped fence contains reserved metadata or operations.
    // Preserve it by identity at every tier: no transformation, cache
    // insert, inlining or string/symbol rewrite may touch the snapshot, so
    // worker binding and effect ordering survive by construction. Forged
    // SIR never reaches this branch — verification already rejected it.
    let scoped_result = reject_scoped_optimization(prog);
    ensure_tier_budget(budget, prog)?;
    if scoped_result.is_err() {
        prog.report = total_report.clone();
        ensure_tier_budget(budget, prog)?;
        return Ok((total_report, facts));
    }
    if tier == OptTier::O0 {
        prog.report = total_report.clone();
        ensure_tier_budget(budget, prog)?;
        return Ok((total_report, facts));
    }

    // Snapshot unoptimized SIR at `-O3` for Alive2-style Translation Validation!
    // This is a distinct allocation from the revision candidate and the Phase-B
    // transaction snapshot.  The budgeted path charges it independently; the
    // legacy `None` path retains the original derived clone.
    let pre_opt_snapshot = if tier == OptTier::O3 {
        match budget {
            Some(budget) => Some(prog.clone_with_budget(budget).map_err(|error| {
                let span = prog.funcs.first().map(|f| f.span)
                    .unwrap_or_else(|| crate::span::Span::new(0, 0));
                budget.resource_diagnostic(span, &error)
            })?),
            None => Some(prog.clone()),
        }
    } else {
        None
    };

    // Phase A.-1 (`O2`/`O3`): Zero-Annotation Automatic Futamura Projection for internal-const
    // `while`-loop VMs/DFAs (`fn exec_vm(a, b)` referencing `CONST_PROG` with zero annotations!).
    let mut futamura_changed = false;
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        let strings_before = prog.strings.clone();
        let external_writes:Vec<_>=prog.funcs.iter().map(|f|crate::host_runtime_x86::may_read_memory(&f.body,&prog.funcs)).collect();
        for (f,external_write) in prog.funcs.iter_mut().zip(external_writes) {
            if external_write {continue;}
            futamura_changed |= crate::futamura::try_auto_specialize_internal_const_vm(
                f,
                &mut prog.strings,
                &mut total_report,
            );
        }
        futamura_changed |= prog.strings != strings_before;
    }

    // This pass reports whether it replaced a function body; string-pool
    // changes are checked independently because a declined projection may
    // still have populated constants before returning.
    if futamura_changed {
        crate::sir_verify::verify_program(prog)?;
    }
    ensure_tier_budget(budget, prog)?;

    // Phase A.0 (`O2`/`O3`): Pre-Supercompile Straight-Line Array-SROA + Scalar Collapse.
    // Collapses loop-free Futamura-specialized stack/register VMs (`regs[0..K]`, `stack[0..K]`)
    // into pure 1-statement `Return(expr)` bodies BEFORE `supercompile` and `whole_prog` inline
    // them into outer loops — enabling `vectorizer` to emit 256-bit `AVX2` SIMD!
    let mut pre_supercompile_changed = false;
    if matches!(tier, OptTier::O2 | OptTier::O3) && prog.funcs.len() >= 2 {
        let structs_snap = prog.structs.clone();
        for f in &mut prog.funcs {
            if f.name != "main" && is_loop_free_straightline(&f.body) {
                let before = f.clone();
                crate::sroa_escape::run_escape_and_sroa(f, &structs_snap, &mut total_report);
                crate::ssa_opt::run_ssa_mem_licm_dce(f, &mut total_report);
                pre_supercompile_changed |= *f != before;
            }
        }
    }

    if pre_supercompile_changed {
        crate::sir_verify::verify_program(prog)?;
    }
    ensure_tier_budget(budget, prog)?;

    // Phase A (`O2`/`O3`): Turchin Supercompilation (Driving, Futamura, Deforestation, KMP, Homeomorphic Whistle)
    let mut supercompile_changed = false;
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        let mut completed: Vec<SirFunc> = Vec::with_capacity(prog.funcs.len());
        for mut f in std::mem::take(&mut prog.funcs) {
            let before = f.clone();
            crate::supercompile::supercompile_function(
                &mut f,
                &completed,
                &prog.strings,
                &mut total_report,
            );
            supercompile_changed |= f != before;
            completed.push(f);
        }
        prog.funcs = completed;
    }

    if supercompile_changed {
        crate::sir_verify::verify_program(prog)?;
    }
    ensure_tier_budget(budget, prog)?;

    // Phase B (`O2`/`O3`): Whole-Program Call-Graph TCO + ICF + Cost-Guided Inlining + Dead Function Pruning
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        if let Some(budget) = budget {
            crate::whole_prog::run_whole_program_opt_with_budget(
                prog,
                &mut total_report,
                budget,
            )?;
        } else {
            crate::whole_prog::run_whole_program_opt(prog, &mut total_report);
        }
    }
    ensure_tier_budget(budget, prog)?;

    crate::sir_verify::verify_program(prog)?;

    // Phase C: bounded workers, deterministic reassembly. Never reserve one
    // 16 MiB thread stack for every input function. Spawn failure falls back to
    // the caller draining the same queue, without losing any work.
    let structs = prog.structs.clone();
    let funcs_snapshot = std::mem::take(&mut prog.funcs);
    let workers=if funcs_snapshot.len()>=4 {
        std::thread::available_parallelism().map_or(1,|n|n.get()).min(4)
    } else { 1 };
    let results: Vec<(usize, Result<(SirFunc, SuperoptReport, bool), (crate::diag::Diagnostic, SirFunc)>)> = if workers>=2 && funcs_snapshot.len()>=4 {
        let queue=Mutex::new(funcs_snapshot.into_iter().enumerate());
        let run=|| {
            let mut results=Vec::new();
            loop {
                let next=queue.lock().unwrap_or_else(|e|e.into_inner()).next();
                let Some((index,f))=next else { break; };
                // Drain every input slot even after a sticky budget failure.
                // Each error carries its input so reassembly can restore it.
                let result=optimize_single_function_cached(f,&structs,tier,cpu,policy,budget);
                results.push((index,result));
            }
            results
        };
        std::thread::scope(|scope| {
            let mut handles=Vec::new();
            for _ in 1..workers {
                if let Ok(handle)=std::thread::Builder::new().stack_size(16*1024*1024).spawn_scoped(scope,&run) {
                    handles.push(handle);
                }
            }
            let mut results=run();
            for handle in handles { results.extend(handle.join().expect("optimizer worker panicked")); }
            results.sort_unstable_by_key(|(index,_)|*index);
            results
        })
    } else {
        funcs_snapshot.into_iter().enumerate().map(|(index,f)| {
            (index,optimize_single_function_cached(f,&structs,tier,cpu,policy,budget))
        }).collect()
    };

    let mut new_funcs = Vec::with_capacity(results.len());
    let mut first_error = None;
    for (_, result) in results {
        match result {
            Ok((opt_f, f_rep, cache_hit)) => {
                new_funcs.push(opt_f);
                merge_report(&mut total_report, f_rep);
                if cache_hit {
                    total_report.incremental_cache_hits += 1;
                }
            }
            Err((error, original)) => {
                // A worker may fail after earlier siblings succeeded.  Keep
                // every input position: successful siblings retain their
                // results, while failed and not-yet-processed functions are
                // restored from the ownership carried by the error.
                new_funcs.push(original);
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
    }
    prog.funcs = new_funcs;
    if let Some(error) = first_error {
        return Err(error);
    }
    ensure_tier_budget(budget, prog)?;

    crate::sir_verify::verify_program(prog)?;

    // Phase D (`O2`/`O3`): PGO / Ball–Larus Branch Layout, Switch Lowering & Pettis–Hansen `.text` Ordering
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::pgo_branch::run_pgo_layout_and_switch_opt(prog, pgo_weights, &mut total_report);
    }
    ensure_tier_budget(budget, prog)?;

    crate::sir_verify::verify_program(prog)?;

    // Phase E (`O3`): Multi-versioning analysis + Alive2-Style Translation Validation
    if tier == OptTier::O3 {
        let mv = crate::multiversion::find_multiversion_candidates(&prog.funcs, cpu);
        total_report.multiversioned_funcs += mv.len();
        ensure_tier_budget(budget, prog)?;
        if let Some(ref pre) = pre_opt_snapshot {
            if let Some(budget) = budget {
                match crate::trust::validate_translation_capsule_with_policy_with_budget(
                    pre, prog, policy, &mut total_report, budget,
                ) {
                    Ok(validated) => total_report.alive2_validated_rewrites += validated,
                    Err(error) => return Err(error),
                }
            } else {
                // Keep the legacy entry point and its E0904 mapping unchanged.
                match crate::trust::validate_translation_capsule_with_policy(pre, prog, policy, &mut total_report) {
                    Ok(validated) => total_report.alive2_validated_rewrites += validated,
                    Err(message) => return Err(crate::diag::Diagnostic::error(
                        "E0904",message,crate::span::Span::new(0,0),"optimizer changed the scalar reference result")
                        .with_fix("report the source and compile with -O0 until the optimizer bug is fixed")),
                }
            }
        }
    }
    ensure_tier_budget(budget, prog)?;

    // Final pass: the last change to `prog` precedes it, so its facts describe
    // the published program. This is the handoff source (P2 S3).
    facts = crate::verified::verify_structural_facts(prog)?;
    prog.report = total_report.clone();
    ensure_tier_budget(budget, prog)?;
    Ok((total_report, facts))
}

fn optimize_single_function_cached(
    mut func: SirFunc,
    structs: &[StructDef],
    tier: OptTier,
    cpu: &CpuFeatures,
    policy: crate::trust::Policy,
    budget: Option<&InvocationBudget>,
) -> Result<(SirFunc, SuperoptReport, bool), (crate::diag::Diagnostic, SirFunc)> {
    let _guard = budget.map(|budget| crate::verifier_budget::Guard::new(budget));
    if let Some(budget) = budget {
        if let Err(error) = budget.ensure_ok() {
            let diagnostic = budget.resource_diagnostic(func.span, &error);
            return Err((diagnostic, func));
        }
    }
    // Neither cache identity nor the function passes model a symbolic scoped
    // worker binding and its program-wide lifetime. Preserve a direct owner or
    // participant function without looking it up, transforming it, or
    // caching it. This is defense in depth, not an enabling verifier; earlier
    // and later program-wide phases remain outside this guard.
    if crate::sir_scope_confinement::has_direct_capability(&func) {
        return Ok((func,SuperoptReport::default(),false));
    }
    let key = fnv1a_hash_func(&func, structs, tier, cpu);
    // P7 admission policy changes which rewrites may be applied (see
    // superopt Mul-zero gate): a cached Legacy optimization must never
    // be served to a Certified build. Split the cache space by
    // certified-ness (lookup still compares the function itself).
    let key = if policy.is_certified() { key ^ 0x9E37_79B9_7F4A_7C15 } else { key };
    if let Ok(guard) = INCREMENTAL_FUNC_CACHE.lock() {
        if let Some(map) = guard.as_ref() {
            if let Some((cached_f,cached_rep)) = map.lookup_with_policy(key,&func,structs,tier,cpu,policy) {
                return Ok((cached_f,cached_rep,true));
            }
        }
    }

    // Preserve the actual pre-transform input, never the optimized output as key.
    let original=func.clone();
    let mut rep = SuperoptReport::default();
    rep.p7_policy = policy;

    // 1. Escape Analysis + SROA + Small `OwnedBuf` Stack Promotion (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::sroa_escape::run_escape_and_sroa(&mut func, structs, &mut rep);
    }

    // 2. Scalar Evolution (`SCEV`) over Refinement Lattice -> Trip counts + 2D Bounds Check Elimination (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::scev::run_scev_bounds_and_trip_pass(&mut func, &mut rep);
    }

    // 3. Loop-Nest Unswitching, Interchange & Software Prefetching (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::loop_nest::run_loop_nest_and_prefetch(&mut func, cpu, &mut rep);
    }

    // 4. SSA-Lite + MemorySSA Store-to-Load Forwarding + DSE + GVN + LICM + Runtime Magic Div Hoist (`O1`..`O3`)
    crate::ssa_opt::run_ssa_mem_licm_dce(&mut func, &mut rep);

    // 5. Algebraic / Closed-Form / Granlund–Montgomery Constant Superoptimizer (`O1`..`O3`)
    crate::superopt::superoptimize_function(&mut func, &[], &mut rep);

    // 5b. Phase-5 across-await superoptimizer: folds `.await` / `poll` / `value`
    //     on scheduler futures whose resolved value is statically known and
    //     provably ready, eliminating the `__rt_sched_value` round-trip.
    crate::across_await::run_across_await(&mut func, &mut rep);

    // 6. Cranelift-Style Equality Saturation E-Graph + Machine-Cost DP Extraction (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::egraph::saturate_function_egraph(&mut func, cpu, &mut rep);
    }

    // 7. STOKE-Inspired Bounded Machine Superoptimizer + 64-Bit Bitvector Equivalence Checker (`O3`)
    if tier == OptTier::O3 {
        crate::stoke::run_stoke_pass(&mut func, cpu, policy, &mut rep);
    }

    // 8. Post-Superopt / Post-EGraph SSA Copy-Propagation, LICM & Dead-Store Cleanup (`O2`/`O3`):
    //    eliminates dead stores (e.g. `x = 0` after Kernighan `popcnt` collapse) and forwards copies!
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::ssa_opt::run_ssa_mem_licm_dce(&mut func, &mut rep);
    }

    // 9. General Auto-Vectorizer + Non-Temporal Streaming Stores (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::vectorizer::run_auto_vectorizer(&mut func, cpu, &mut rep);
    }

    // 10. Post-EGraph Scalar Codegen Prep: stamp proven non-negative loop induction intervals
    //    (surviving E-Graph/STOKE extraction) + reassociate `(acc + a) + b -> acc + (a + b)`!
    crate::ssa_opt::finalize_scalar_codegen_prep(&mut func, &mut rep);

    // 11. Post-Mid-End Direct CFG Promotion (`O2`/`O3`): lowers `while + switch(pc)` state machines
    //    into zero-`pc`, zero-`switch` `SirStmt::CfgGraph` basic blocks right before `regalloc`!
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::futamura::promote_switch_loops_to_direct_cfg(&mut func, &mut rep);
    }

    if let Ok(mut guard) = INCREMENTAL_FUNC_CACHE.lock() {
        let map = guard.get_or_insert_with(FunctionCache::default);
        let entry=CacheEntry { input:original,structs:structs.to_vec(),tier,
            cpu:cpu.clone(),policy,output:func.clone(),report:rep.clone() };
        if let Some(budget) = budget {
            if let Err((error, entry)) = map.insert_with_budget(key,entry,budget) {
                let diagnostic = budget.resource_diagnostic(func.span,&error);
                return Err((diagnostic, entry.input));
            }
        } else {
            map.insert(key,entry);
        }
    }

    Ok((func, rep, false))
}

pub fn merge_report(dst: &mut SuperoptReport, src: SuperoptReport) {
    dst.p7_admitted += src.p7_admitted;
    dst.p7_rejected_unknown_rule += src.p7_rejected_unknown_rule;
    dst.p7_rejected_pattern_mismatch += src.p7_rejected_pattern_mismatch;
    dst.p7_rejected_operand_type += src.p7_rejected_operand_type;
    dst.p7_rejected_dropped_effect += src.p7_rejected_dropped_effect;
    dst.p7_rejected_dropped_trap += src.p7_rejected_dropped_trap;
    dst.p7_capsule_admitted += src.p7_capsule_admitted;
    dst.p7_capsule_rejected += src.p7_capsule_rejected;
    dst.loops_collapsed_o1 += src.loops_collapsed_o1;
    dst.hardware_idioms_synthesized += src.hardware_idioms_synthesized;
    dst.magic_divisions_synthesized += src.magic_divisions_synthesized;
    dst.lea_fusions += src.lea_fusions;
    dst.branchless_selects += src.branchless_selects;
    dst.algebraic_rewrites += src.algebraic_rewrites;
    dst.bounds_checks_eliminated_by_proof += src.bounds_checks_eliminated_by_proof;
    dst.comptime_folds += src.comptime_folds;
    dst.supercomp_driving_steps += src.supercomp_driving_steps;
    dst.supercomp_branches_pruned += src.supercomp_branches_pruned;
    dst.supercomp_deforestations += src.supercomp_deforestations;
    dst.supercomp_futamura_projections += src.supercomp_futamura_projections;
    dst.supercomp_kmp_automata += src.supercomp_kmp_automata;
    dst.supercomp_whistle_generalizations += src.supercomp_whistle_generalizations;
    dst.egraph_saturations += src.egraph_saturations;
    dst.ssa_gvn_eliminations += src.ssa_gvn_eliminations;
    dst.licm_hoists += src.licm_hoists;
    dst.dce_eliminations += src.dce_eliminations;
    dst.memory_ssa_forwards += src.memory_ssa_forwards;
    dst.dse_eliminations += src.dse_eliminations;
    dst.sroa_scalarized_aggregates += src.sroa_scalarized_aggregates;
    dst.escape_stack_promotions += src.escape_stack_promotions;
    dst.scev_bounds_proven += src.scev_bounds_proven;
    dst.scev_trip_counts += src.scev_trip_counts;
    dst.loop_nests_transformed += src.loop_nests_transformed;
    dst.modulo_scheduled_loops += src.modulo_scheduled_loops;
    dst.loops_auto_vectorized += src.loops_auto_vectorized;
    dst.runtime_invariants_hoisted += src.runtime_invariants_hoisted;
    dst.tail_calls_optimized += src.tail_calls_optimized;
    dst.whole_prog_inlined += src.whole_prog_inlined;
    dst.icf_merged_funcs += src.icf_merged_funcs;
    dst.dead_funcs_pruned += src.dead_funcs_pruned;
    dst.switches_optimized += src.switches_optimized;
    dst.regalloc_coalesced_moves += src.regalloc_coalesced_moves;
    dst.regalloc_colored_slots += src.regalloc_colored_slots;
    dst.shrink_wrapped_funcs += src.shrink_wrapped_funcs;
    dst.fma_contractions += src.fma_contractions;
    dst.multiversioned_funcs += src.multiversioned_funcs;
    dst.stoke_synthesized_blocks += src.stoke_synthesized_blocks;
    dst.alive2_validated_rewrites += src.alive2_validated_rewrites;
    dst.incremental_cache_hits += src.incremental_cache_hits;
    dst.futamura_1st_specializations += src.futamura_1st_specializations;
    dst.futamura_2nd_compilers += src.futamura_2nd_compilers;
    dst.futamura_3rd_cogens += src.futamura_3rd_cogens;
    dst.futamura_direct_cfg_states += src.futamura_direct_cfg_states;
    dst.sroa_scalarized_arrays += src.sroa_scalarized_arrays;
    dst.density_superoptimized_blocks += src.density_superoptimized_blocks;
    dst.density_instructions_saved += src.density_instructions_saved;
    dst.closed_form_collapses_denied += src.closed_form_collapses_denied;
    dst.await_folds += src.await_folds;
    dst.estimated_cycles_saved += src.estimated_cycles_saved;
    for n in src.notes {
        if !dst.notes.contains(&n) {
            dst.notes.push(n);
        }
    }
}

fn is_loop_free_straightline(stmts: &[crate::ast::SirStmt]) -> bool {
    stmts.iter().all(|st| match st {
        crate::ast::SirStmt::Let { .. }
        | crate::ast::SirStmt::Assign { .. }
        | crate::ast::SirStmt::IndexAssign { .. }
        | crate::ast::SirStmt::FieldAssign { .. }
        | crate::ast::SirStmt::Return(_) => true,
        crate::ast::SirStmt::If {
            then_body,
            else_body,
            ..
        } => is_loop_free_straightline(then_body) && is_loop_free_straightline(else_body),
        _ => false,
    })
}

#[cfg(test)]
mod cache_regressions {
    use super::*;
    fn input()->SirFunc {
        crate::compile_to_sir_with_tier("fn main() -> int { return 7 }",OptTier::O0).unwrap().funcs.remove(0)
    }
    fn entry(f:&SirFunc, structs:&[StructDef], cpu:&CpuFeatures)->CacheEntry {
        CacheEntry { input:f.clone(),structs:structs.to_vec(),tier:OptTier::O2,
            cpu:cpu.clone(),policy:Policy::Legacy,output:f.clone(),report:SuperoptReport::default() }
    }
    #[test]
    fn separate_scoped_optimizer_fence_rejects_before_any_mutation() {
        let mut p=crate::compile_to_sir_with_tier("fn main()->int{return 7}",OptTier::O0).unwrap();
        p.funcs[0].locals.push(crate::ast::LocalSlot {name:"owner".into(),
            ty:crate::ast::Type::ScopedFutexWord,qword_count:1});
        let before=p.funcs.clone();
        // The independent optimizer fence still rejects the reserved type;
        // mandatory verification now admits the inert owner local (bounded
        // owner form), so optimization succeeds only as the identity
        // preservation path — never by mutating the snapshot.
        assert_eq!(reject_scoped_optimization(&p).unwrap_err().code,"E0901");
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let mut candidate=p.clone();
            optimize_program_with_tier(&mut candidate,tier,&CpuFeatures::baseline(),None)
                .unwrap_or_else(|e|panic!("{tier:?}: reserved metadata must take the identity path: {e:?}"));
            assert_eq!(candidate.funcs,before);
        }
        p.funcs[0].locals.pop();
        assert!(reject_scoped_optimization(&p).is_ok());
        // Even forged nested metadata with no direct capability is stopped by
        // the separate fence, independently of mandatory layout rejection.
        p.funcs[0].locals.push(crate::ast::LocalSlot {name:"nested".into(),
            ty:crate::ast::Type::Array(Box::new(crate::ast::Type::ScopedFutexParticipant),1),qword_count:1});
        assert_eq!(reject_scoped_optimization(&p).unwrap_err().code,"E0901");
        let before=p.funcs.clone();
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let mut candidate=p.clone();
            assert_eq!(optimize_program_with_tier(&mut candidate,tier,&CpuFeatures::baseline(),None).unwrap_err().code,"E0901");
            assert_eq!(candidate.funcs,before);
        }
        p.funcs[0].locals.pop();
        // The independent fence also catches malformed operation-only SIR,
        // rather than relying on a worker or owner type to be present.
        p.funcs[0].body=vec![crate::ast::SirStmt::Return(Some(crate::ast::SirExpr::StdCall {
            func:crate::stdlib::StdFn::ScopedExecute {worker:0},args:vec![]}))];
        let before=p.funcs.clone();
        assert_eq!(reject_scoped_optimization(&p).unwrap_err().code,"E0901");
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let mut candidate=p.clone();
            assert_eq!(optimize_program_with_tier(&mut candidate,tier,&CpuFeatures::baseline(),None).unwrap_err().code,"E0901");
            assert_eq!(candidate.funcs,before);
        }
    }
    #[test]
    fn scoped_functions_bypass_cache_and_function_optimization_at_every_tier() {
        use crate::ast::{LocalSlot,SirExpr,SirStmt,Type};
        let cpu=CpuFeatures::baseline();
        for (case,ty) in [(0,Type::ScopedFutexWord),(1,Type::ScopedFutexParticipant),(2,Type::ScopedFutexParticipant)] {
            let mut f=input();f.name=format!("scoped_cache_guard_{case}");
            match case {
                0=>f.locals.push(LocalSlot {name:"owner".into(),ty,qword_count:1}),
                1=>f.params.push(("participant".into(),ty,0)),
                _=>f.ret_ty=ty,
            }
            for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
                // Even a pre-existing cache entry with an incorrect output may
                // not be consulted for a scoped function.
                let mut stale=entry(&f,&[],&cpu);stale.tier=tier;
                stale.output.body=vec![SirStmt::Return(Some(SirExpr::Int(19)))];
                let key=fnv1a_hash_func(&f,&[],tier,&cpu);
                {
                    let mut guard=INCREMENTAL_FUNC_CACHE.lock().unwrap();
                    guard.get_or_insert_with(FunctionCache::default).insert(key,stale);
                }
                for _ in 0..2 {
                    let (out,_,hit)=optimize_single_function_cached(f.clone(),&[],tier,&cpu,crate::trust::Policy::Legacy,None).unwrap();
                    assert!(!hit,"case={case} tier={tier:?}");
                    assert_eq!(out,f,"case={case} tier={tier:?}");
                }
            }
        }
    }
    #[test]
    fn collisions_never_substitute_another_input() {
        let a=input(); let mut b=a.clone();
        b.body=vec![crate::ast::SirStmt::Return(Some(crate::ast::SirExpr::Int(19)))];
        let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        // Force equal bucket hashes, independently of the production hasher.
        cache.insert(7,entry(&a,&[],&cpu)); cache.insert(7,entry(&b,&[],&cpu));
        assert_eq!(cache.lookup(7,&a,&[],OptTier::O2,&cpu).unwrap().0,a);
        assert_eq!(cache.lookup(7,&b,&[],OptTier::O2,&cpu).unwrap().0,b);
        b.name="other".into();
        assert!(cache.lookup(7,&b,&[],OptTier::O2,&cpu).is_none());
        assert!(cache.lookup(7,&a,&[],OptTier::O3,&cpu).is_none());
    }
    #[test]
    fn forced_collision_across_policies_never_substitutes() {
        let a=input(); let mut b=a.clone();
        b.body=vec![crate::ast::SirStmt::Return(Some(crate::ast::SirExpr::Int(19)))];
        let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        // Same input and same forced bucket hash; only the admission policy differs.
        cache.insert(7,entry(&a,&[],&cpu));
        assert!(cache.lookup_with_policy(7,&a,&[],OptTier::O2,&cpu,Policy::Certified).is_none());
        assert!(cache.lookup_with_policy(7,&a,&[],OptTier::O2,&cpu,Policy::Experimental).is_none());
        assert!(cache.lookup_with_policy(7,&a,&[],OptTier::O2,&cpu,Policy::Legacy).is_some());
        let mut certified=entry(&a,&[],&cpu); certified.policy=Policy::Certified; certified.output=b.clone();
        cache.insert(7,certified);
        assert_eq!(cache.lookup_with_policy(7,&a,&[],OptTier::O2,&cpu,Policy::Legacy).unwrap().0,a);
        assert_eq!(cache.lookup_with_policy(7,&a,&[],OptTier::O2,&cpu,Policy::Certified).unwrap().0,b);
    }
    #[test]
    fn layouts_and_cpu_bits_are_exact_dependencies() {
        let f=input(); let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        let layout=StructDef { name:"Pair".into(),fields:vec![("a".into(),crate::ast::Type::int())],span:crate::span::Span::new(0,0) };
        cache.insert(1,entry(&f,&[layout.clone()],&cpu));
        let mut changed=layout.clone(); changed.fields.push(("b".into(),crate::ast::Type::Bool));
        assert!(cache.lookup(1,&f,&[changed],OptTier::O2,&cpu).is_none());
        assert!(cache.lookup(1,&f,&[],OptTier::O2,&cpu).is_none());
        macro_rules! check_bits { ($($field:ident),*)=> { $(
            let mut other=cpu.clone(); other.$field=!other.$field;
            assert_eq!(other.profile_name,cpu.profile_name);
            assert!(cache.lookup(1,&f,&[layout.clone()],OptTier::O2,&other).is_none(),stringify!($field));
            assert_ne!(fnv1a_hash_func(&f,&[layout.clone()],OptTier::O2,&cpu),fnv1a_hash_func(&f,&[layout.clone()],OptTier::O2,&other));
        )* }; }
        check_bits!(is_native,sse4_2,popcnt,lzcnt,bmi1,bmi2,avx2,fma,avx512f,
            avx512vl,avx512dq,avx512bw,avx512_vpopcntdq,movbe,adx,erms);
        assert!(cache.lookup(1,&f,&[layout],OptTier::O2,&cpu).is_some());
    }
    #[test]
    fn string_cpu_fields_are_exact_dependencies() {
        let f=input(); let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        cache.insert(1,entry(&f,&[],&cpu));
        assert!(cache.lookup(1,&f,&[],OptTier::O2,&cpu).is_some());
        // Each string field flipped alone: exact lookup and key hash must both see it.
        let mut p=cpu.clone(); p.profile_name.push('!');
        let mut m=cpu.clone(); m.model_name.push('!');
        let mut v=cpu.clone(); v.vendor.push('!');
        // Boundary shift: one byte moved from profile_name into model_name must still differ.
        let mut s=cpu.clone(); let c=s.profile_name.pop().unwrap(); s.model_name.insert(0,c);
        for (label,other) in [("profile_name",p),("model_name",m),("vendor",v),("boundary_shift",s)] {
            assert!(cache.lookup(1,&f,&[],OptTier::O2,&other).is_none(),"{label}");
            assert_ne!(fnv1a_hash_func(&f,&[],OptTier::O2,&cpu),fnv1a_hash_func(&f,&[],OptTier::O2,&other),"{label}");
        }
    }
    #[test]
    fn span_is_a_conservative_key_component() {
        // Span is part of SirFunc's derived Hash and PartialEq. A span-only change is a
        // false miss (recomputed), never a wrong hit.
        let f=input(); let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        cache.insert(1,entry(&f,&[],&cpu));
        let mut moved=f.clone(); moved.span=crate::span::Span::new(5,9);
        assert_ne!(f.span,moved.span);
        assert!(cache.lookup(1,&moved,&[],OptTier::O2,&cpu).is_none());
        assert_ne!(fnv1a_hash_func(&f,&[],OptTier::O2,&cpu),fnv1a_hash_func(&moved,&[],OptTier::O2,&cpu));
    }
    #[test]
    fn exact_byte_cap_fit_and_overflow_evicts_oldest() {
        let f=input(); let cpu=CpuFeatures::baseline();
        let make_entry=|| entry(&f,&[],&cpu);
        let first_size=retained_entry_size(&make_entry()).unwrap();
        let mut exact=FunctionCache::with_limits(8,first_size);
        exact.insert(7,make_entry());
        assert_eq!(exact.entries,1);
        assert_eq!(exact.retained_bytes,first_size);
        assert!(exact.lookup(7,&f,&[],OptTier::O2,&cpu).is_some());
        // Two equal entries total exactly one byte over this cap. The oldest
        // is evicted, while the new exact-fit-after-eviction entry is admitted.
        let overflow_cap=first_size*2-1;
        let mut cache=FunctionCache::with_limits(8,overflow_cap);
        cache.insert(7,make_entry());
        let mut second=make_entry(); second.tier=OptTier::O3;
        assert_eq!(first_size*2,overflow_cap+1);
        cache.insert(7,second);
        assert_eq!(cache.entries,1);
        assert_eq!(cache.retained_bytes,first_size);
        assert!(cache.lookup(7,&f,&[],OptTier::O2,&cpu).is_none());
        assert!(cache.lookup(7,&f,&[],OptTier::O3,&cpu).is_some());
        assert_eq!(cache.oldest.len(),1);
    }
    #[test]
    fn entry_cap_also_evicts_oldest() {
        let f=input(); let cpu=CpuFeatures::baseline();
        let first=entry(&f,&[],&cpu);
        let mut second=entry(&f,&[],&cpu); second.tier=OptTier::O3;
        let mut cache=FunctionCache::with_limits(1,usize::MAX);
        cache.insert(7,first);
        cache.insert(7,second);
        assert_eq!(cache.entries,1);
        assert!(cache.lookup(7,&f,&[],OptTier::O2,&cpu).is_none());
        assert!(cache.lookup(7,&f,&[],OptTier::O3,&cpu).is_some());
    }
    #[test]
    fn oversized_entry_refusal_preserves_existing_cache() {
        let f=input(); let cpu=CpuFeatures::baseline();
        let first=entry(&f,&[],&cpu);
        let first_size=retained_entry_size(&first).unwrap();
        let mut cache=FunctionCache::with_limits(8,first_size);
        cache.insert(1,first);
        let before=cache.retained_bytes;
        let mut oversized=entry(&f,&[],&cpu);
        oversized.input.name="x".repeat(first_size+1);
        assert!(retained_entry_size(&oversized).unwrap()>first_size);
        cache.insert(2,oversized);
        assert_eq!(cache.entries,1);
        assert_eq!(cache.retained_bytes,before);
        assert!(cache.lookup(1,&f,&[],OptTier::O2,&cpu).is_some());
        assert!(cache.lookup(2,&f,&[],OptTier::O2,&cpu).is_none());
    }
    #[test]
    fn refused_entry_still_returns_fresh_compilation() {
        let mut f=input(); f.name="b2_refusal_compilation".into();
        let mut cpu=CpuFeatures::baseline(); cpu.profile_name="b2-refusal-test".into();
        let previous={
            let mut guard=INCREMENTAL_FUNC_CACHE.lock().unwrap();
            guard.replace(FunctionCache::with_limits(1,1))
        };
        let first=optimize_single_function_cached(f.clone(),&[],OptTier::O0,&cpu,crate::trust::Policy::Legacy,None).unwrap();
        let second=optimize_single_function_cached(f.clone(),&[],OptTier::O0,&cpu,crate::trust::Policy::Legacy,None).unwrap();
        assert!(!first.2); assert!(!second.2);
        assert_eq!(first.0,second.0);
        *INCREMENTAL_FUNC_CACHE.lock().unwrap()=previous;
    }
    #[test]
    fn retained_size_covers_nested_sir_and_report_notes() {
        let f=input(); let cpu=CpuFeatures::baseline();
        let base_size=retained_entry_size(&entry(&f,&[],&cpu)).unwrap();
        let mut nested_f=f.clone();
        nested_f.body.push(crate::ast::SirStmt::Expr(crate::ast::SirExpr::Call {
            func_name:"nested".repeat(32),
            args:vec![crate::ast::SirExpr::Int(1);4],
        }));
        assert!(retained_entry_size(&entry(&nested_f,&[],&cpu)).unwrap()>base_size);
        let mut noted=entry(&f,&[],&cpu);
        noted.report.notes.push("note".repeat(128));
        assert!(retained_entry_size(&noted).unwrap()>base_size);
    }
    #[test]
    fn retained_size_overflow_is_rejected() {
        let mut size=RetainedSize::new(usize::MAX); size.add(1);
        assert_eq!(size.finish(),None);
        let mut size=RetainedSize::new(0); size.add_capacity::<u64>(usize::MAX);
        assert_eq!(size.finish(),None);
    }
}

/// Owned-revision adapter for legacy mutable passes. The entire candidate and
/// environment are invalidated and rechecked; no per-pass preservation claims,
/// caller-set dirty flags or incremental fast path are trusted here. Baseline
/// remains usable on Result::Err. Cloning cost is explicit and currently whole-
/// program, so this is not substituted silently for the latency-sensitive API.
pub fn optimize_revision_with_tier(
    baseline:&crate::verified::VerifiedRevision,
    tier:OptTier,
    cpu:&CpuFeatures,
    pgo_weights:Option<&HashMap<String,u64>>,
)->Result<(crate::verified::VerifiedRevision,SuperoptReport),crate::diag::Diagnostic> {
    let mut transaction=baseline.edit();
    let report=optimize_program_with_tier(transaction.whole_program_mut(),tier,cpu,pgo_weights)?;
    let candidate=transaction.commit()?;
    Ok((candidate,report))
}

/// Budgeted revision adapter for the Phase-B slice, lazy candidate clone and
/// commit verifier.  The legacy wrapper is unchanged.  Arc publication remains
/// an explicit residual; baseline is never a fallback on an error.
pub fn optimize_revision_with_tier_with_budget(
    baseline:&crate::verified::VerifiedRevision,
    tier:OptTier,
    cpu:&CpuFeatures,
    pgo_weights:Option<&HashMap<String,u64>>,
    budget:&InvocationBudget,
)->Result<(crate::verified::VerifiedRevision,SuperoptReport),crate::diag::Diagnostic> {
    ensure_tier_budget(Some(budget),baseline.program())?;
    let mut transaction=baseline.edit();
    let report=optimize_program_with_tier_with_budget(
        transaction.program_mut_with_budget(budget)?,
        tier,
        cpu,
        pgo_weights,
        budget,
    )?;
    ensure_tier_budget(Some(budget),baseline.program())?;
    let candidate=transaction.commit_with_budget(budget)?;
    Ok((candidate,report))
}

#[cfg(test)]
mod r24_budget_tests;
#[cfg(test)]
mod option_b_budget_tests;
