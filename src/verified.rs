//! Process-local borrowed seals. A receipt cannot outlive or mutate its exact
//! SIR object: Rust's shared borrow closes that boundary without hashing/cloning.
//! These receipts certify only the invariants currently checked by sir_verify.
//! They are not semantic-equivalence, lifetime, or machine-layout certificates.
use crate::ast::{CompiledProgram,TargetOs};
use crate::diag::Diagnostic;
use crate::sir_verify::{self,VerificationStats};

/// Private constructor fields prevent callers from asserting validity themselves.
/// The underlying SIR has no interior-mutability API.
/// ```compile_fail
/// use golda::{ast::OptTier, verified::VerifiedProgram};
/// let mut raw=golda::compile_to_sir_with_tier("fn main() -> int { return 0 }",OptTier::O0).unwrap();
/// let seal=VerifiedProgram::new(&raw).unwrap();
/// raw.funcs.clear();
/// println!("{}",seal.program().funcs.len());
/// ```
pub struct VerifiedProgram<'a> {
    program:&'a CompiledProgram,
    stats:VerificationStats,
}
impl<'a> VerifiedProgram<'a> {
    pub fn new(program:&'a CompiledProgram)->Result<Self,Diagnostic> {
        let stats=sir_verify::verify_program_with_stats(program)?;
        Ok(Self { program,stats })
    }
    pub fn program(&self)->&'a CompiledProgram { self.program }
    pub fn stats(&self)->VerificationStats { self.stats }
    pub fn for_target(self,target:TargetOs)->Result<TargetVerifiedProgram<'a>,Diagnostic> {
        sir_verify::verify_target(self.program,target)?;
        Ok(TargetVerifiedProgram { seal:self,target })
    }
}
/// Target is bound inside the receipt, never supplied separately to the emitter.
pub struct TargetVerifiedProgram<'a> { seal:VerifiedProgram<'a>,target:TargetOs }
impl<'a> TargetVerifiedProgram<'a> {
    pub fn program(&self)->&'a CompiledProgram { self.seal.program }
    pub fn target(&self)->TargetOs { self.target }
    pub fn stats(&self)->VerificationStats { self.seal.stats }
    pub(crate) fn require(&self,target:TargetOs)->Result<(),Diagnostic> {
        if self.target==target { Ok(()) } else {
            Err(Diagnostic::error("E0902","verified target does not match the selected emitter",
                crate::span::Span::new(0,0),"wrong backend")
                .with_fix("use the emitter corresponding to the target bound in the receipt"))
        }
    }
}

/// Owned immutable SIR/environment revision. Cloning this object shares the
/// exact revision, not a mutable program. Edits use isolated candidates and a
/// full checked commit; no incremental preservation claims exist yet.
/// ```compile_fail
/// use golda::{ast::OptTier,verified::VerifiedRevision};
/// let raw=golda::compile_to_sir_with_tier("fn main() -> int { return 0 }",OptTier::O0).unwrap();
/// let revision=VerifiedRevision::new(raw).unwrap();
/// revision.program().funcs.clear();
/// ```
#[derive(Clone)]
pub struct VerifiedRevision { inner:std::sync::Arc<RevisionData> }
/// `call_edges`: sorted, deduplicated `(caller, callee)` pairs of user calls,
/// read off the revision's own structural pass (P2 S2). Immutable like the program.
struct RevisionData { program:CompiledProgram, stats:VerificationStats, call_edges:Vec<(String,String)> }
/// An opaque function handle binds its index to the exact immutable environment.
/// Equal content in a new revision does not make an old handle current.
#[derive(Clone)]
pub struct FuncId { revision:VerifiedRevision, index:usize }
/// Nominally different from a function handle; bound to owner AND revision.
/// ```compile_fail
/// use golda::{ast::OptTier,verified::VerifiedRevision};
/// let raw=golda::compile_to_sir_with_tier("pure fn f(x: int) -> int { return x }\nfn main() -> int { return 0 }",OptTier::O0).unwrap();
/// let revision=VerifiedRevision::new(raw).unwrap();
/// let function=revision.function_id("f").unwrap();
/// let local=revision.local_id(&function,0).unwrap();
/// revision.function(&local);
/// ```
#[derive(Clone)]
pub struct LocalId { function:FuncId, index:usize }
/// An isolated edit of one baseline revision. Committing consumes it, so a committed
/// transaction cannot be edited again; the committed revision has no mutable API.
/// ```compile_fail
/// use golda::{ast::OptTier,verified::VerifiedRevision};
/// let raw=golda::compile_to_sir_with_tier("fn main() -> int { return 0 }",OptTier::O0).unwrap();
/// let base=VerifiedRevision::new(raw).unwrap();
/// let tx=base.edit();
/// let _next=tx.commit().unwrap();
/// let _ = tx.baseline();
/// ```
/// ```compile_fail
/// use golda::{ast::OptTier,verified::VerifiedRevision};
/// let raw=golda::compile_to_sir_with_tier("fn main() -> int { return 0 }",OptTier::O0).unwrap();
/// let next=VerifiedRevision::new(raw).unwrap().edit().commit().unwrap();
/// next.whole_program_mut();
/// ```
pub struct EditTransaction { baseline:VerifiedRevision, candidate:Option<CompiledProgram>, touched:Vec<usize> }

/// Structural facts of one program state (stats and sorted, unique user-call
/// edges), produced only by `verify_structural_facts`.
pub(crate) struct StructuralFacts { stats:VerificationStats, call_edges:Vec<(String,String)> }

/// One structural pass that yields both the stats and the dependency record.
pub(crate) fn verify_structural_facts(program:&CompiledProgram)->Result<StructuralFacts,Diagnostic> {
    let mut edges=Vec::new();
    let stats=sir_verify::verify_structural(program,sir_verify::VerificationLimits::default(),&mut edges)?;
    let mut call_edges:Vec<(String,String)>=edges.into_iter().map(|(caller,callee)|(caller.to_string(),callee.to_string())).collect();
    call_edges.sort();
    call_edges.dedup();
    Ok(StructuralFacts {stats,call_edges})
}

impl VerifiedRevision {
    pub fn new(program:CompiledProgram)->Result<Self,Diagnostic> {
        let facts=verify_structural_facts(&program)?;
        Ok(Self::from_verified_facts(program,facts))
    }
    /// Crate-internal handoff (P2 S3). `facts` must be the result of
    /// `verify_structural_facts` on this exact `program`: the optimizer's final
    /// structural pass. `StructuralFacts` has private fields, so no other facts
    /// can be constructed outside this module.
    pub(crate) fn from_verified_facts(program:CompiledProgram,facts:StructuralFacts)->Self {
        Self {inner:std::sync::Arc::new(RevisionData {program,stats:facts.stats,call_edges:facts.call_edges})}
    }
    /// Budgeted construction counterpart.  Verification uses the caller's
    /// sticky invocation budget.  The Arc allocation/publication itself is an
    /// explicit residual: no allocator-header or deep-payload size is guessed.
    pub fn new_with_budget(
        program:CompiledProgram,
        budget:&crate::input_budgets::InvocationBudget,
    )->Result<Self,Diagnostic> {
        let mut edges=Vec::new();
        let stats=sir_verify::verify_structural_with_budget(
            &program,
            sir_verify::VerificationLimits::default(),
            budget,
            &mut edges,
        )?;
        let mut call_edges:Vec<(String,String)>=edges.into_iter().map(|(caller,callee)|(caller.to_string(),callee.to_string())).collect();
        call_edges.sort();
        call_edges.dedup();
        Ok(Self {inner:std::sync::Arc::new(RevisionData {program,stats,call_edges})})
    }
    pub fn program(&self)->&CompiledProgram { &self.inner.program }
    /// Dependency record of this immutable revision: sorted, unique `(caller, callee)`
    /// user-call edges. Stale or foreign revisions cannot change it (no mutable API).
    pub fn call_edges(&self)->&[(String,String)] { &self.inner.call_edges }
    pub fn same_revision(&self,other:&Self)->bool { std::sync::Arc::ptr_eq(&self.inner,&other.inner) }
    /// Reuses only structural facts from this exact immutable object. Target
    /// capability and later machine layout gates still run normally.
    pub fn borrowed(&self)->VerifiedProgram<'_> {
        VerifiedProgram {program:self.program(),stats:self.inner.stats}
    }
    pub fn edit(&self)->EditTransaction { EditTransaction {baseline:self.clone(),candidate:None,touched:Vec::new()} }
    pub fn function_id(&self,name:&str)->Option<FuncId> {
        let index=self.program().funcs.iter().position(|f|f.name==name)?;
        Some(FuncId {revision:self.clone(),index})
    }
    pub fn function(&self,id:&FuncId)->Result<&crate::ast::SirFunc,Diagnostic> {
        if !self.same_revision(&id.revision) { return Err(revision_error("foreign or stale function handle")); }
        self.program().funcs.get(id.index).ok_or_else(||revision_error("invalid function handle"))
    }
    pub fn local_id(&self,function:&FuncId,index:usize)->Result<LocalId,Diagnostic> {
        if index>=self.function(function)?.locals.len() { return Err(revision_error("invalid local index")); }
        Ok(LocalId {function:function.clone(),index})
    }
    pub fn local(&self,function:&FuncId,id:&LocalId)->Result<&crate::ast::LocalSlot,Diagnostic> {
        self.function(function)?;
        if !self.same_revision(&id.function.revision) || function.index!=id.function.index {
            return Err(revision_error("foreign, stale or wrong-owner local handle"));
        }
        self.program().funcs[function.index].locals.get(id.index).ok_or_else(||revision_error("invalid local handle"))
    }
    /// Leaving the immutable API discards its receipt. A shared snapshot is
    /// cloned rather than exposing mutable aliases or transferring stale facts.
    pub fn into_program(self)->CompiledProgram {
        match std::sync::Arc::try_unwrap(self.inner) {
            Ok(data)=>data.program,
            Err(data)=>data.program.clone(),
        }
    }
}
impl EditTransaction {
    pub fn baseline(&self)->&VerifiedRevision { &self.baseline }
    /// Function-scoped edit (P2 S4). The handle must belong to this transaction's
    /// baseline (E0901 otherwise), and the touched function index is recorded.
    pub fn function_mut(&mut self,id:&FuncId)->Result<&mut crate::ast::SirFunc,Diagnostic> {
        if !self.baseline.same_revision(&id.revision) { return Err(revision_error("foreign or stale function handle")); }
        let index=id.index;
        if index>=self.baseline.program().funcs.len() { return Err(revision_error("invalid function handle")); }
        if !self.touched.contains(&index) { self.touched.push(index); }
        let candidate=self.candidate.get_or_insert_with(||self.baseline.program().clone());
        Ok(&mut candidate.funcs[index])
    }
    /// Indices of the functions this transaction edited through `function_mut`.
    pub fn touched_functions(&self)->&[usize] { &self.touched }
    /// Whole-program edit path. Any access invalidates the WHOLE environment and
    /// records no touched function. Prefer `function_mut`; use this only for edits
    /// one function cannot express (reordering/removing functions, struct-table
    /// edits, the optimizer). There is deliberately no caller-controlled changed flag.
    pub fn whole_program_mut(&mut self)->&mut CompiledProgram {
        self.candidate.get_or_insert_with(||self.baseline.program().clone())
    }
    /// Budgeted counterpart of `whole_program_mut`.  The baseline is cloned only
    /// once, after the complete pre-clone measurement and allocation charge.  The
    /// unbudgeted `whole_program_mut` is unchanged.
    pub fn program_mut_with_budget(
        &mut self,
        budget:&crate::input_budgets::InvocationBudget,
    )->Result<&mut CompiledProgram,Diagnostic> {
        if self.candidate.is_none() {
            let candidate=self.baseline.program().clone_with_budget(budget).map_err(|error|{
                let span=self.baseline.program().funcs.first().map(|f|f.span)
                    .unwrap_or_else(||crate::span::Span::new(0,0));
                budget.resource_diagnostic(span,&error)
            })?;
            self.candidate=Some(candidate);
        }
        Ok(self.candidate.as_mut().expect("budgeted candidate was initialized"))
    }
    /// Validate candidate before publication. Failure or dropping a transaction
    /// cannot mutate the baseline. An untouched transaction shares its revision.
    pub fn commit(self)->Result<VerifiedRevision,Diagnostic> {
        match self.candidate {
            Some(candidate)=>VerifiedRevision::new(candidate),
            None=>Ok(self.baseline),
        }
    }
    /// Budgeted counterpart of `commit`.  The candidate is verified with the
    /// caller's shared sticky budget before publication.  An untouched
    /// transaction still returns the identical baseline revision.  Arc
    /// publication remains an explicit, uncharged residual; no header size or
    /// deep-payload formula is invented here.
    pub fn commit_with_budget(
        self,
        budget:&crate::input_budgets::InvocationBudget,
    )->Result<VerifiedRevision,Diagnostic> {
        let span=self.baseline.program().funcs.first().map(|f|f.span)
            .unwrap_or_default();
        if let Err(error)=budget.ensure_ok() {
            return Err(budget.resource_diagnostic(span,&error));
        }
        match self.candidate {
            Some(candidate)=>VerifiedRevision::new_with_budget(candidate,budget),
            None=>Ok(self.baseline),
        }
    }
}
fn revision_error(message:&str)->Diagnostic {
    Diagnostic::error("E0901",message,crate::span::Span::new(0,0),"invalid immutable revision handle")
        .with_fix("resolve a new typed handle in the current revision and owner function")
}
