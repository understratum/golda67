//! Whole-program confinement gate for the verified execute form and the
//! bounded owner form of the scoped futex, plus fail-closed rejection of
//! everything outside them.
//!
//! The gate admits exactly five operation classes: the complete-scope
//! `ScopedExecute` entry (site-checked against a bound worker signature),
//! the owner form (`ScopedWordCreate` bound to a fresh nominal owner local
//! with a frame-derived status slice, `ScopedRun` site-checked against a
//! direct owner local and a bounded count, `ScopedWordDrop` only as a
//! discarded statement consuming that local), atomic word operations
//! borrowed directly by a participant parameter of a worker that some
//! execute or run site binds by name, and the boolean `Assert`. Every other
//! intrinsic, parallel and async constructs are rejected everywhere rather
//! than trusted from a partial list of unsafe operations. Reserved owner
//! metadata is confined by the candidate nested-capability checks to direct
//! locals of the owning function (never parameters, returns, struct fields
//! or aggregate elements); participant metadata is confined to direct worker
//! parameters. This is syntactic confinement: provenance, linear lifetime
//! and no-leak discipline for the owner are enforced independently by the
//! type checkers and the definite-initialization/resource-lifetime dataflow
//! over these same sites, the runtime helpers fail closed on join, and the
//! remaining evidence lives in `docs/LINUX_FUTEX_V1_DESIGN.md`.
use crate::{ast::*,diag::Diagnostic,sir_verify::{expr_children,VerificationLimits},verifier_budget as vb};

fn error(message:&str)->Diagnostic {
    Diagnostic::error("E0901",message,crate::span::Span::new(0,0),"scoped futex confinement is not established")
}

/// Conservative optimizer guard for direct reserved scope metadata. A valid
/// candidate run must use a direct owner local and its worker a participant
/// parameter. This is not a verifier and must not authorize malformed SIR.
pub(crate) fn has_direct_capability(f:&SirFunc)->bool {
    let reserved=|ty:&Type|matches!(ty,Type::ScopedFutexWord|Type::ScopedFutexParticipant);
    reserved(&f.ret_ty) || f.params.iter().any(|(_,ty,_)|reserved(ty)) ||
        f.locals.iter().any(|local|reserved(&local.ty))
}

/// Independent optimizer defense: detect reserved operations and nested
/// capability metadata even in forged SIR. Exhaustion is an error, not a
/// clean result. This does not validate types, worker binding or confinement.
pub(crate) fn reject_optimizer_operations(p:&CompiledProgram,mut left:usize)->Result<(),Diagnostic> {
    use crate::stdlib::StdFn;
    enum Task<'a>{Stmt(&'a SirStmt),Expr(&'a SirExpr)}
    let mut todo=Vec::new();
    let limits=VerificationLimits::default();
    macro_rules! spend {()=>{vb::charge_work(1,crate::span::Span::new(0,0))?;left=left.checked_sub(1).ok_or_else(||error("scoped optimizer scan work limit exceeded"))?};}
    macro_rules! add {($item:expr)=>{{spend!();todo.push($item);}};}
    // Every struct definition is inspected, including unused ones. Named
    // references therefore need no recursive struct-graph traversal here;
    // missing names and layout validity are the mandatory verifier's job.
    for structure in &p.structs {
        spend!();
        for (_,ty) in &structure.fields {reject_nested_capability(ty,false,false,limits,&mut left)?;}
    }
    for f in &p.funcs {
        spend!();
        reject_nested_capability(&f.ret_ty,false,false,limits,&mut left)?;
        for (_,ty,_) in &f.params {reject_nested_capability(ty,false,false,limits,&mut left)?;}
        for local in &f.locals {reject_nested_capability(&local.ty,false,false,limits,&mut left)?;}
        for s in &f.body {add!(Task::Stmt(s));}
    }
    while let Some(t)=todo.pop() {
        match t {
            Task::Expr(e)=>{
                if matches!(e,SirExpr::StdCall {func:StdFn::ScopedExecute {..}|StdFn::ScopedRun {..}|
                    StdFn::ScopedWordCreate|StdFn::ScopedWordDrop|StdFn::ScopedWordLoad|
                    StdFn::ScopedWordStore|StdFn::ScopedWordCas|StdFn::ScopedWordWait|StdFn::ScopedWordWake,..}) {
                    return Err(error("scoped optimizer fence is closed"));
                }
                for child in expr_children(e) {add!(Task::Expr(child));}
            }
            Task::Stmt(s)=>match s {
                SirStmt::Let {init,..}|SirStmt::Assign {val:init,..}|SirStmt::Expr(init)|
                SirStmt::Return(Some(init))|SirStmt::FieldAssign {val:init,..}|SirStmt::Prefetch {idx:init,..}=>add!(Task::Expr(init)),
                SirStmt::IndexAssign {idx,val,..}=>{add!(Task::Expr(idx));add!(Task::Expr(val));},
                SirStmt::If {cond,then_body,else_body}=>{
                    add!(Task::Expr(cond));for s in then_body.iter().chain(else_body){add!(Task::Stmt(s));}
                },
                SirStmt::While {cond,body}=>{add!(Task::Expr(cond));for s in body{add!(Task::Stmt(s));}},
                SirStmt::ForRange {start,end,body,..}=>{
                    add!(Task::Expr(start));add!(Task::Expr(end));for s in body{add!(Task::Stmt(s));}
                },
                SirStmt::Switch {scrut,cases,default_body}=>{
                    add!(Task::Expr(scrut));for s in default_body{add!(Task::Stmt(s));}
                    for (_,body) in cases {spend!();for s in body{add!(Task::Stmt(s));}}
                },
                SirStmt::CfgGraph {blocks,..}=>for b in blocks {
                    spend!();for s in &b.stmts{add!(Task::Stmt(s));}
                    match &b.term {SirCfgTerm::Branch {cond,..}|SirCfgTerm::Return(Some(cond))=>add!(Task::Expr(cond)),_=>{}}
                },
                SirStmt::TailCallSelf {args}=>for e in args{add!(Task::Expr(e));},
                SirStmt::SimdVecLoop {..}|SirStmt::Return(None)|SirStmt::Break|SirStmt::Continue=>{},
            }
        }
    }
    Ok(())
}

/// Narrow necessary condition for a future structured worker. It permits a
/// single nominal participant only as operand zero of five word operations;
/// no user calls, other intrinsics, aggregate storage, async or parallel work.
/// Scalar reads are restricted to parameters and literal-initialized entry
/// locals; this is not general initialization or control-flow verification.
/// It validates neither participant provenance nor caller, lifetime,
/// arithmetic, target or scope cleanup. Even a successful check must still be
/// rejected by the current SIR preflight.
fn verify_worker(f:&SirFunc,limits:VerificationLimits,left:&mut usize)->Result<(),Diagnostic> {
    use crate::stdlib::StdFn;
    if f.name=="main" || f.is_async || f.params.len()!=2 || f.locals.len()>limits.max_nodes ||
       f.params[0].1!=Type::ScopedFutexParticipant || f.params[1].1!=Type::int() || f.ret_ty!=Type::int() {
        return Err(error("invalid scoped worker signature"));
    }
    let participant=f.params[0].2;let index=f.params[1].2;
    if participant==index || f.locals.get(participant).map(|l|&l.ty)!=Some(&Type::ScopedFutexParticipant) ||
       f.locals.get(index).map(|l|&l.ty)!=Some(&Type::int()) {
        return Err(error("scoped worker parameter slots do not match their nominal types"));
    }
    for (slot,local) in f.locals.iter().enumerate() {
        vb::charge_work(1,crate::span::Span::new(0,0))?;*left=left.checked_sub(1).ok_or_else(||error("scoped worker work limit exceeded"))?;
        if local.qword_count!=1 || if slot==participant {local.ty!=Type::ScopedFutexParticipant}
            else {!matches!(local.ty,Type::Int(_)|Type::BitInt {..}|Type::Bool)} {
            return Err(error("scoped worker locals must be scalar and contain exactly one participant"));
        }
    }
    // Conservative definite-initialization subset: apart from the two ABI
    // parameters, a scalar may be read only if a top-level entry prefix
    // unconditionally initialized it with a literal. Writes elsewhere do not
    // upgrade the set, even in an apparently unconditional branch or loop.
    // This avoids trusting control-flow facts or a may-write as initialization.
    // It is not the general SIR initialization verifier or an owner proof.
    let mut initialized=vec![false;f.locals.len()];
    initialized[participant]=true;initialized[index]=true;
    for stmt in &f.body {
        vb::charge_work(1,crate::span::Span::new(0,0))?;*left=left.checked_sub(1).ok_or_else(||error("scoped worker work limit exceeded"))?;
        match stmt {
            SirStmt::Let {slot,init:SirExpr::Int(_)|SirExpr::Bool(_)} if *slot<f.locals.len() && *slot!=participant=>
                initialized[*slot]=true,
            _=>break,
        }
    }
    enum Task<'a>{Stmt(&'a SirStmt,usize,usize),Expr(&'a SirExpr,usize)}
    let mut todo=Vec::new();
    macro_rules! add {($task:expr)=>{{if todo.len()>=*left{return Err(error("scoped worker work limit exceeded"));}todo.push($task);}};}
    for stmt in &f.body {add!(Task::Stmt(stmt,0,0));}
    while let Some(task)=todo.pop() {
        vb::charge_work(1,crate::span::Span::new(0,0))?;*left=left.checked_sub(1).ok_or_else(||error("scoped worker work limit exceeded"))?;
        match task {
            Task::Expr(e,depth)=>{
                if depth>limits.max_depth{return Err(error("scoped worker depth limit exceeded"));}
                match e {
                    SirExpr::Int(_)|SirExpr::Bool(_)=>{},
                    SirExpr::Var(slot) if *slot<f.locals.len() && *slot!=participant && initialized[*slot]=>{},
                    SirExpr::StdCall {func,args}=>{
                        if !matches!(func,StdFn::ScopedWordLoad|StdFn::ScopedWordStore|StdFn::ScopedWordCas|StdFn::ScopedWordWait|StdFn::ScopedWordWake) ||
                           !func.sir_arity().accepts(args.len()) || !matches!(args.first(),Some(SirExpr::Var(s)) if *s==participant) {
                            return Err(error("scoped worker operation must borrow its participant directly"));
                        }
                        for child in args.iter().skip(1){add!(Task::Expr(child,depth+1));}
                    }
                    // Do not trust SIR interval annotations to rule out
                    // divide-by-zero or signed division overflow. SafeDiv and
                    // shifts also stay outside this subset until their exact
                    // cross-tier semantics have independent validation.
                    SirExpr::Binary {op:BinOp::Div|BinOp::SafeDiv|BinOp::Rem|BinOp::Shl|BinOp::Shr,..}=>
                        return Err(error("unverified arithmetic operation in scoped worker")),
                    SirExpr::Binary {op:BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::BitAnd|BinOp::BitOr|
                        BinOp::BitXor|BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge|
                        BinOp::And|BinOp::Or,..}|SirExpr::Unary {..}|SirExpr::Select {..}=>
                        for child in expr_children(e){add!(Task::Expr(child,depth+1));},
                    _=>return Err(error("unconfined expression in scoped worker")),
                }
            }
            Task::Stmt(s,depth,loop_depth)=>{
                if depth>limits.max_depth{return Err(error("scoped worker depth limit exceeded"));}
                match s {
                    SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>{
                        if *slot>=f.locals.len() || *slot==participant{return Err(error("scoped worker cannot rebind participant"));}
                        add!(Task::Expr(init,depth+1));
                    }
                    SirStmt::Expr(e)|SirStmt::Return(Some(e))=>add!(Task::Expr(e,depth+1)),
                    SirStmt::If {cond,then_body,else_body}=>{
                        add!(Task::Expr(cond,depth+1));
                        for stmt in then_body.iter().chain(else_body){add!(Task::Stmt(stmt,depth+1,loop_depth));}
                    }
                    SirStmt::While {cond,body}=>{add!(Task::Expr(cond,depth+1));for stmt in body{add!(Task::Stmt(stmt,depth+1,loop_depth+1));}},
                    SirStmt::ForRange {iter_slot,start,end,body,is_parallel:false}=>{
                        if *iter_slot>=f.locals.len() || *iter_slot==participant{return Err(error("invalid scoped worker iterator"));}
                        add!(Task::Expr(start,depth+1));add!(Task::Expr(end,depth+1));
                        for stmt in body{add!(Task::Stmt(stmt,depth+1,loop_depth+1));}
                    }
                    SirStmt::Break|SirStmt::Continue if loop_depth>0=>{},
                    SirStmt::Break|SirStmt::Continue=>return Err(error("scoped worker loop control outside a loop")),
                    _=>return Err(error("unconfined statement in scoped worker")),
                }
            }
        }
    }
    // Require an explicit terminal return in the outer statement sequence.
    // This deliberately rejects even some functions whose branches all return;
    // no reachability, termination, or optimizer-equivalence proof is implied.
    // The lexical loop-control check above rules out escaping past this return
    // via malformed break/continue. A worker can still block indefinitely.
    if !matches!(f.body.last(),Some(SirStmt::Return(Some(_)))) {
        return Err(error("scoped worker requires an explicit final return"));
    }
    Ok(())
}
/// Necessary syntactic checks on a candidate run site and its symbolic target.
/// A successful result is NOT a receipt: it proves no owner initialization,
/// exclusivity, runtime join success, quiescence, cleanup, or absence of
/// other reapers. Owner liveness at this site (created before, not yet
/// dropped) comes from the mandatory initialization and resource-lifetime
/// dataflow over this exact snapshot; join and reaper behavior stay
/// runtime-side evidence.
fn verify_run_site(p:&CompiledProgram,caller:usize,worker:usize,args:&[SirExpr],
                   limits:VerificationLimits,left:&mut usize)->Result<(),Diagnostic> {
    let f=p.funcs.get(caller).ok_or_else(||error("invalid scoped run caller"))?;
    if f.is_async || args.len()!=2 {
        return Err(error("invalid scoped run context or arity"));
    }
    let owner=match args.first() {
        Some(SirExpr::Var(slot))=>f.locals.get(*slot),
        _=>None,
    };
    if !owner.is_some_and(|l|l.ty==Type::ScopedFutexWord && l.qword_count==1) {
        return Err(error("scoped run requires a direct nominal owner local"));
    }
    match &args[1] {
        SirExpr::Int(n) if (0..=64).contains(n)=>{},
        SirExpr::Var(slot) if initialized_scope_operand(f,*slot,left)?=>{},
        _=>return Err(error("scoped run count must be a bounded literal or initialized integer local")),
    }
    verify_worker_target(p,caller,worker,limits,left)
}

// An intentionally narrow entry-fact check for integer scope operands. ABI
// parameters and literal-only top-level entry lets are initialized before any
// scope expression can occur. This is not the general SIR initialization
// analysis: assignments, branches, loops and CFG facts do not establish an
// entry fact, and later expressions still require independent validation.
fn initialized_scope_operand(f:&SirFunc,slot:usize,left:&mut usize)->Result<bool,Diagnostic> {
    if !f.locals.get(slot).is_some_and(|l|l.ty==Type::int() && l.qword_count==1) {return Ok(false);}
    for (_,ty,param_slot) in &f.params {
        vb::charge_work(1,crate::span::Span::new(0,0))?;*left=left.checked_sub(1).ok_or_else(||error("scoped operand work limit exceeded"))?;
        if *param_slot==slot && *ty==Type::int() {return Ok(true);}
    }
    for stmt in &f.body {
        vb::charge_work(1,crate::span::Span::new(0,0))?;*left=left.checked_sub(1).ok_or_else(||error("scoped operand work limit exceeded"))?;
        match stmt {
            SirStmt::Let {slot:init_slot,init:SirExpr::Int(_)|SirExpr::Bool(_)}=>{
                if *init_slot==slot && matches!(stmt,SirStmt::Let {init:SirExpr::Int(_),..}) {return Ok(true);}
            }
            _=>break,
        }
    }
    Ok(false)
}

/// Necessary subset for the private complete-scope form. Operands are literals
/// or direct integer locals with a narrow entry initialization fact; runtime
/// checks numeric ranges. This is not a proof of the rest of the program's
/// initialization, worker provenance, process confinement, or safe cleanup.
fn verify_execute_site(p:&CompiledProgram,caller:usize,worker:usize,args:&[SirExpr],
                       limits:VerificationLimits,left:&mut usize)->Result<(),Diagnostic> {
    let f=p.funcs.get(caller).ok_or_else(||error("invalid scoped execute caller"))?;
    if f.is_async || args.len()!=2 {return Err(error("invalid scoped execute context or arity"));}
    for arg in args {
        match arg {
            SirExpr::Int(_)=>{},
            SirExpr::Var(slot) if initialized_scope_operand(f,*slot,left)?=>{},
            _=>return Err(error("scoped execute operands must be initialized direct integer values")),
        }
    }
    verify_worker_target(p,caller,worker,limits,left)
}

// --- Bounded owner form (v2) site checks -----------------------------------

/// Provenance shape of the status operand of `ScopedWordCreate/Drop`: a
/// direct slice local of full-width mutable ints whose admitted producer in
/// a scoped program is `SliceFromArray` over a frame array with a literal
/// extent that matches that storage. Position and definite initialization
/// are NOT proven here: the mandatory definite-initialization and
/// resource-lifetime dataflow over this exact snapshot establishes that
/// the defining let executed before the site and that the storage is live.
/// This check only excludes raw addresses, caller-provided parameter
/// slices and foreign buffers from the status role.
fn verify_status_slice(f:&SirFunc,arg:&SirExpr,left:&mut usize)->Result<(),Diagnostic> {
    let SirExpr::Var(slot)=arg else {
        return Err(error("internal scoped futex operation status requires a direct nominal slice local"));
    };
    let local=f.locals.get(*slot).ok_or_else(||error("internal scoped futex operation status requires a direct nominal slice local"))?;
    if !matches!(&local.ty,Type::Slice {elem,mutable:true} if **elem==Type::int()) || local.qword_count==0 {
        return Err(error("internal scoped futex operation status requires a direct nominal slice local"));
    }
    // Bounded shape scan over every statement, including unreachable and
    // nested ones: the slice must be defined somewhere by a let or assign
    // of `SliceFromArray(frame_array, literal_extent)` with matching
    // full-width int storage. Exhaustion is an error, never a clean result.
    let mut stmts:Vec<&SirStmt>=f.body.iter().collect();
    while let Some(s)=stmts.pop() {
        vb::charge_work(1,crate::span::Span::new(0,0))?;let Some(n)=left.checked_sub(1) else{return Err(error("scoped status slice work limit exceeded"));};
        *left=n;
        match s {
            SirStmt::Let {slot:def_slot,init:SirExpr::StdCall {func:crate::stdlib::StdFn::SliceFromArray,args}}|
            SirStmt::Assign {slot:def_slot,val:SirExpr::StdCall {func:crate::stdlib::StdFn::SliceFromArray,args}}=>{
                if *def_slot==*slot && args.len()==2 {
                    if let (SirExpr::Var(array_slot),SirExpr::Int(len))=(&args[0],&args[1]) {
                        if let Some(array)=f.locals.get(*array_slot) {
                            if let Type::Array(elem,count)=&array.ty {
                                if **elem==Type::int() && *len>0 && usize::try_from(*len).ok()==Some(*count) {
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
            },
            SirStmt::If {then_body,else_body,..}=>{stmts.extend(then_body.iter());stmts.extend(else_body.iter());},
            SirStmt::While {body,..}|SirStmt::ForRange {body,..}=>{stmts.extend(body.iter());},
            SirStmt::Switch {cases,default_body,..}=>{
                for (_,body) in cases {stmts.extend(body.iter());}
                stmts.extend(default_body.iter());
            },
            SirStmt::CfgGraph {blocks,..}=>for b in blocks {stmts.extend(b.stmts.iter());},
            _=>{},
        }
    }
    Err(error("internal scoped futex operation status requires a frame-derived slice from SliceFromArray"))
}

/// Necessary syntactic checks for a bounded owner-form create site: the
/// result binds one direct nominal owner local from a let or assign, the
/// initial word is a bounded literal or initialized integer local, and the
/// status operand passes the frame-derived slice check. A successful
/// result is NOT a receipt: it proves no runtime success, no join, no
/// absence of other reapers and no cleanup. The mandatory initialization
/// and resource-lifetime passes independently establish the linear
/// discipline (fresh define over a dead slot, single consume, no use after
/// drop, no live owner at exit) on this exact snapshot, and the runtime
/// helper fails closed on invalid input.
fn verify_create_site(p:&CompiledProgram,caller:usize,slot:usize,args:&[SirExpr],
                      left:&mut usize)->Result<(),Diagnostic> {
    let f=p.funcs.get(caller).ok_or_else(||error("invalid scoped create caller"))?;
    let shape=||error("internal scoped futex operation requires a direct nominal owner local binding at its own statement");
    if f.is_async || args.len()!=2 {return Err(shape());}
    if !f.locals.get(slot).is_some_and(|l|l.ty==Type::ScopedFutexWord && l.qword_count==1) {
        return Err(shape());
    }
    match &args[0] {
        SirExpr::Int(n) if (0..=0xFFFF_FFFF).contains(n)=>{},
        SirExpr::Var(s) if initialized_scope_operand(f,*s,left)?=>{},
        _=>return Err(error("scoped create initial word must be a u32-bounded literal or initialized integer local")),
    }
    verify_status_slice(f,&args[1],left)
}

/// Necessary syntactic checks for a bounded owner-form drop site: only a
/// direct statement expression may consume the owner, operand zero must be
/// the direct nominal owner local, and the status operand passes the
/// frame-derived slice check. The discarded result carries no capability
/// (on failure the runtime returns the unchanged owner, which is dropped
/// here and can never be used again — a failed unmap may leak a page but
/// cannot produce a use-after-free). Linear consume, double-drop and
/// exit-leak discipline come from the mandatory resource-lifetime dataflow.
fn verify_drop_site(p:&CompiledProgram,caller:usize,args:&[SirExpr],
                    left:&mut usize)->Result<(),Diagnostic> {
    let f=p.funcs.get(caller).ok_or_else(||error("invalid scoped drop caller"))?;
    let shape=||error("internal scoped futex operation requires a direct nominal owner local");
    if f.is_async || args.len()!=2 {return Err(shape());}
    match args.first() {
        Some(SirExpr::Var(slot)) if f.locals.get(*slot).is_some_and(|l|l.ty==Type::ScopedFutexWord && l.qword_count==1)=>{},
        _=>return Err(shape()),
    }
    verify_status_slice(f,&args[1],left)
}

fn verify_worker_target(p:&CompiledProgram,caller:usize,worker:usize,
                        limits:VerificationLimits,left:&mut usize)->Result<(),Diagnostic> {
    let symbol=p.strings.get(worker).ok_or_else(||error("invalid scoped worker symbol"))?;
    vb::charge_work(symbol.len(),crate::span::Span::new(0,0))?;*left=left.checked_sub(symbol.len()).ok_or_else(||error("scoped worker symbol work limit exceeded"))?;
    // Bind the string-table symbol to exactly one function in this snapshot.
    // All transformations must preserve/remap it and final verification must
    // repeat the check. This helper by itself is not an authorization receipt.
    let mut target=None;
    for (idx,other) in p.funcs.iter().enumerate() {
        let work=1usize.saturating_add(other.name.len().min(symbol.len()));
        vb::charge_work(work,crate::span::Span::new(0,0))?;*left=left.checked_sub(work).ok_or_else(||error("scoped run work limit exceeded"))?;
        if other.name==*symbol {
            if target.is_some() {return Err(error("ambiguous scoped worker name"));}
            target=Some((idx,other));
        }
    }
    let (target_idx,target)=target.ok_or_else(||error("missing scoped worker function"))?;
    if target_idx==caller {return Err(error("scoped worker cannot call itself as a run site"));}
    verify_worker(target,limits,left)
}
// Inspect nested metadata without trusting that a nominal capability is a
// valid aggregate element. Struct definitions are visited separately by the
// caller; unknown or malformed layouts remain the main verifier's concern.
// An owner type is admitted only as a direct local (depth zero) of a
// function the caller marks with `allow_owner`: never as a parameter (the
// caller would supply unproven provenance), never as a return value, and
// never nested inside an array, slice, reference or struct field.
fn reject_nested_capability(ty:&Type,allow_participant:bool,allow_owner:bool,limits:VerificationLimits,left:&mut usize)->Result<(),Diagnostic> {
    let mut todo=vec![(ty,0usize)];
    while let Some((ty,depth))=todo.pop() {
        vb::charge_work(1,crate::span::Span::new(0,0))?;*left=left.checked_sub(1).ok_or_else(||error("scoped metadata work limit exceeded"))?;
        if depth>limits.max_depth {return Err(error("scoped metadata depth limit exceeded"));}
        match ty {
            Type::ScopedFutexWord if depth!=0 || !allow_owner=>
                return Err(error("complete scope cannot expose an owner type outside a direct local")),
            Type::ScopedFutexParticipant if depth!=0 || !allow_participant=>
                return Err(error("participant may only be direct worker metadata")),
            Type::Array(inner,_)|Type::Slice {elem:inner,..}|Type::Ref(inner)|Type::Future(inner,_)|
                Type::Chan(inner,_)|Type::AbiWord {view:inner,..}=>todo.push((inner,depth+1)),
            _=>{},
        }
    }
    Ok(())
}

/// Check only the syntactic containment shape of a possible complete-scope
/// program. This is not a verifier receipt: in particular it does not prove
/// initialization, arithmetic safety, target behavior, reaper policy, process
/// confinement, optimization preservation or cleanup. No caller may use a
/// successful result to bypass the unconditional SIR and optimizer fences.
pub(crate) fn candidate_preflight(p:&CompiledProgram,limits:VerificationLimits)->Result<(),Diagnostic>{
    vb::set_pass("scope_confinement");
    verify_with_mode(p,limits,true)
}

/// Reject incompatible constructs anywhere in a candidate scoped program,
/// including uncalled functions and unreachable branches. This is not a
/// lifetime verifier. It is invoked from the mandatory layout preflight when
/// reserved metadata exists and from the structural verifier at the first
/// scoped operation, so operation-only SIR receives the same receipt.
pub(crate) fn verify(p:&CompiledProgram,limits:VerificationLimits)->Result<(),Diagnostic>{
    vb::set_pass("scope_confinement");
    verify_with_mode(p,limits,false)
}

/// Name-level liveness scope for worker participants: the set of functions
/// bound as the target of at least one `ScopedExecute` or `ScopedRun` site
/// anywhere in this exact snapshot. Word operations are only admitted inside
/// a worker from this set, so a participant parameter alone never authorizes
/// atomic access. This does not prove the site is reachable, that a scope
/// runs successfully, or that no optimizer later rewrites the symbol; final
/// verification repeats this binding after every transformation.
fn collect_bound_workers(p:&CompiledProgram,mut left:usize)->std::collections::HashSet<usize> {
    let mut bound=std::collections::HashSet::new();
    let mut stmts:Vec<&SirStmt>=Vec::new();
    let mut exprs:Vec<&SirExpr>=Vec::new();
    for f in &p.funcs {for s in &f.body {stmts.push(s);}}
    while let Some(s)=stmts.pop() {
        if vb::charge_work(1,crate::span::Span::new(0,0)).is_err(){return bound;}let Some(n)=left.checked_sub(1) else{return bound;};
        left=n;
        match s {
            SirStmt::Let {init,..}|SirStmt::Assign {val:init,..}|SirStmt::Expr(init)|SirStmt::Return(Some(init))=>exprs.push(init),
            SirStmt::IndexAssign {idx,val,..}=>{exprs.push(idx);exprs.push(val);},
            SirStmt::FieldAssign {val,..}=>exprs.push(val),
            SirStmt::If {cond,then_body,else_body}=>{exprs.push(cond);for x in then_body.iter().chain(else_body){stmts.push(x);}},
            SirStmt::While {cond,body}=>{exprs.push(cond);for x in body{stmts.push(x);}},
            SirStmt::ForRange {start,end,body,..}=>{exprs.push(start);exprs.push(end);for x in body{stmts.push(x);}},
            SirStmt::Switch {scrut,cases,default_body}=>{exprs.push(scrut);
                for (_,body) in cases {for x in body{stmts.push(x);}}for x in default_body{stmts.push(x);}},
            SirStmt::CfgGraph {blocks,..}=>for b in blocks {
                for x in &b.stmts{stmts.push(x);}
                match &b.term {SirCfgTerm::Branch {cond,..}|SirCfgTerm::Return(Some(cond))=>exprs.push(cond),_=>{}}
            },
            SirStmt::TailCallSelf {args}=>exprs.extend(args.iter()),
            SirStmt::Prefetch {idx,..}=>exprs.push(idx),
            SirStmt::SimdVecLoop {..}|SirStmt::Return(None)|SirStmt::Break|SirStmt::Continue=>{},
        }
    }
    while let Some(e)=exprs.pop() {
        if vb::charge_work(1,crate::span::Span::new(0,0)).is_err(){return bound;}let Some(n)=left.checked_sub(1) else{return bound;};
        left=n;
        if let SirExpr::StdCall {func:crate::stdlib::StdFn::ScopedExecute {worker}|crate::stdlib::StdFn::ScopedRun {worker},..}=e {
            // An unresolvable symbol binds nothing here; the site check
            // reports it with the authoritative diagnostic.
            if let Some(symbol)=p.strings.get(*worker) {
                for (idx,other) in p.funcs.iter().enumerate() {
                    if other.name==*symbol {bound.insert(idx);}
                }
            }
        }
        for child in expr_children(e) {exprs.push(child);}
    }
    bound
}

fn verify_with_mode(p:&CompiledProgram,limits:VerificationLimits,candidate:bool)->Result<(),Diagnostic>{
    enum Task<'a>{Stmt(&'a SirStmt),Expr(&'a SirExpr),Term(&'a SirCfgTerm)}
    let mut todo=Vec::new();let mut left=limits.max_nodes;
    let mut worker_names=std::collections::HashSet::new();
    let mut worker_indices=std::collections::HashSet::new();
    // Candidate-only, body-derived reverse call graph. This rejects a pure
    // annotation on an effectful scope/worker or its transitive caller, even
    // if a call occurs in unreachable code. It is not an optimizer proof.
    let mut directory=std::collections::HashMap::new();
    let mut callers=vec![Vec::<usize>::new();p.funcs.len().min(limits.max_nodes)];
    let mut scoped_effect=vec![false;p.funcs.len().min(limits.max_nodes)];
    let mut current;
    macro_rules! add {($t:expr)=>{{if todo.len()>=limits.max_nodes{return Err(error("scoped-futex preflight work limit exceeded"));}todo.push(($t,current));}};}
    if p.funcs.len()>limits.max_nodes {return Err(error("scoped-futex preflight work limit exceeded"));}
    if candidate {
        // Bind every ordinary call against this exact snapshot, not a stale
        // purity annotation or an ambiguous name. Name hashing and edges are
        // charged to the same global budget as the traversal.
        for (idx,f) in p.funcs.iter().enumerate() {
            let work=f.name.len().checked_add(1).ok_or_else(||error("scoped call directory work limit exceeded"))?;
            vb::charge_work(work,crate::span::Span::new(0,0))?;left=left.checked_sub(work).ok_or_else(||error("scoped call directory work limit exceeded"))?;
            if directory.insert(f.name.as_str(),idx).is_some() {return Err(error("ambiguous scoped program function name"));}
        }
        // Inspect all declared field types, even of unused structs. Named
        // references need no graph walk because every declaration is checked.
        vb::charge_work(p.structs.len(),crate::span::Span::new(0,0))?;left=left.checked_sub(p.structs.len()).ok_or_else(||error("scoped metadata work limit exceeded"))?;
        for structure in &p.structs {for (_,ty) in &structure.fields {
            reject_nested_capability(ty,false,false,limits,&mut left)?;
        }}
    }
    for (idx,f) in p.funcs.iter().enumerate() {
        current=idx;
        // Charge every function and parameter before scanning for participant
        // metadata. A per-function length cap alone allows max_nodes functions
        // each with max_nodes parameters to consume quadratic work, even when
        // no body task is ever queued. This budget covers both strict and
        // candidate modes; downstream checks may conservatively charge again.
        vb::charge_work(f.params.len(),crate::span::Span::new(0,0))?;vb::charge_work(1,crate::span::Span::new(0,0))?;left=left.checked_sub(1).and_then(|n|n.checked_sub(f.params.len()))
            .ok_or_else(||error("scoped-futex preflight work limit exceeded"))?;
        if f.is_async {return Err(error("async functions are not confined with scoped futex capabilities"));}
        let is_worker=f.params.iter().any(|(_,ty,_)|*ty==Type::ScopedFutexParticipant);
        if is_worker {
            verify_worker(f,limits,&mut left)?;
            vb::charge_work(f.name.len(),crate::span::Span::new(0,0))?;left=left.checked_sub(f.name.len()).ok_or_else(||error("scoped worker name work limit exceeded"))?;
            if candidate {scoped_effect[idx]=true;}
            worker_names.insert(f.name.as_str());worker_indices.insert(idx);
        }
        if candidate {
            reject_nested_capability(&f.ret_ty,false,false,limits,&mut left)?;
            for (i,(_,ty,_)) in f.params.iter().enumerate() {
                // An owner is never a parameter: the caller would hand over
                // unproven provenance. Only a worker's direct participant
                // parameter is admissible here.
                reject_nested_capability(ty,is_worker && i==0,false,limits,&mut left)?;
            }
            let participant=if is_worker {Some(f.params[0].2)}else{None};
            for (slot,local) in f.locals.iter().enumerate() {
                // Direct owner locals are the one admissible owner shape;
                // nesting inside aggregates is still rejected above.
                reject_nested_capability(&local.ty,participant==Some(slot),true,limits,&mut left)?;
            }
        }
        for s in &f.body {add!(Task::Stmt(s));}
    }
    let bound_workers=collect_bound_workers(p,left);
    while let Some((task,idx))=todo.pop(){
        current=idx;
        vb::charge_work(1,crate::span::Span::new(0,0))?;left=left.checked_sub(1).ok_or_else(||error("scoped-futex preflight work limit exceeded"))?;
        match task {
            Task::Expr(e)=>{
                match e {
                    SirExpr::StdCall {func:crate::stdlib::StdFn::ScopedRun {worker},args}=>{
                        verify_run_site(p,current,*worker,args,limits,&mut left)?;
                        if candidate {scoped_effect[current]=true;}
                    },
                    SirExpr::StdCall {func:crate::stdlib::StdFn::ScopedExecute {worker},args}=>{
                        verify_execute_site(p,current,*worker,args,limits,&mut left)?;
                        if candidate {scoped_effect[current]=true;}
                    },
                    _=>{},
                }
                if let SirExpr::Call {func_name,..}=e {
                    vb::charge_work(func_name.len(),crate::span::Span::new(0,0))?;left=left.checked_sub(func_name.len()).ok_or_else(||error("scoped call name work limit exceeded"))?;
                    if worker_names.contains(func_name.as_str()) {
                        return Err(error("a scoped worker cannot be called by ordinary SIR"));
                    }
                    if candidate {
                        vb::charge_work(1,crate::span::Span::new(0,0))?;left=left.checked_sub(1).ok_or_else(||error("scoped call graph work limit exceeded"))?;
                        let callee=*directory.get(func_name.as_str()).ok_or_else(||error("unknown scoped program callee"))?;
                        callers[callee].push(current);
                    }
                }
                // Owner create/drop are authorized only by their direct
                // statement context, checked when that statement is visited
                // below. Any other expression position is a forged owner
                // operation and fails closed with the structural diagnostic.
                if matches!(e,SirExpr::StdCall {func:crate::stdlib::StdFn::ScopedWordCreate|crate::stdlib::StdFn::ScopedWordDrop,..}) {
                    return Err(error("internal scoped futex operation must consume or bind a direct nominal owner local at its own statement"));
                }
                // Fail-closed operation allowlist for the verified execute
                // form and the bounded owner form. Every entry names its own
                // justification: the complete-scope entry and the owner-form
                // run site are site-checked above (owner create/drop never
                // reach this list — they are statement-checked), atomic words
                // are only reachable through a participant parameter of a
                // worker that some execute or run site binds, `SliceFromArray`
                // only re-expresses existing frame storage as the status
                // slice those sites require, and Assert observes only
                // booleans. Scheduling, memory, printing and every other
                // intrinsic stay outside the gate, as do parallel and async
                // constructs.
                let allowed_scoped_intrinsic=match e {
                    SirExpr::StdCall {func:crate::stdlib::StdFn::ScopedExecute {..}|crate::stdlib::StdFn::ScopedRun {..},..}=>true,
                    SirExpr::StdCall {func:crate::stdlib::StdFn::ScopedWordLoad|crate::stdlib::StdFn::ScopedWordStore|
                        crate::stdlib::StdFn::ScopedWordCas|crate::stdlib::StdFn::ScopedWordWait|
                        crate::stdlib::StdFn::ScopedWordWake,..}=>
                        worker_indices.contains(&current)&&bound_workers.contains(&current),
                    SirExpr::StdCall {func:crate::stdlib::StdFn::SliceFromArray,..}=>true,
                    SirExpr::StdCall {func:crate::stdlib::StdFn::Assert,..}=>true,
                    _=>false,
                };
                if matches!(e,SirExpr::StdCall {..}|SirExpr::ParReduce {..}|SirExpr::Await {..}) && !allowed_scoped_intrinsic {
                    return Err(error("intrinsic, parallel or async operation with scoped futex capability is not confined"));
                }
                for child in expr_children(e) {add!(Task::Expr(child));}
            }
            Task::Stmt(s)=>match s {
                // The owner form's two statement sites. Both authorize the
                // operation, charge the effect and then walk only the
                // operands: the create/drop node itself never re-enters the
                // generic expression walk, where it would be rejected as a
                // forged position.
                SirStmt::Let {slot,init:SirExpr::StdCall {func:crate::stdlib::StdFn::ScopedWordCreate,args}}|
                SirStmt::Assign {slot,val:SirExpr::StdCall {func:crate::stdlib::StdFn::ScopedWordCreate,args}}=>{
                    verify_create_site(p,current,*slot,args,&mut left)?;
                    if candidate {scoped_effect[current]=true;}
                    for arg in args {add!(Task::Expr(arg));}
                },
                SirStmt::Expr(SirExpr::StdCall {func:crate::stdlib::StdFn::ScopedWordDrop,args})=>{
                    verify_drop_site(p,current,args,&mut left)?;
                    if candidate {scoped_effect[current]=true;}
                    for arg in args {add!(Task::Expr(arg));}
                },
                SirStmt::Let {init,..}|SirStmt::Assign {val:init,..}|SirStmt::Expr(init)|SirStmt::Return(Some(init))=>add!(Task::Expr(init)),
                SirStmt::IndexAssign {idx,val,..}=>{add!(Task::Expr(idx));add!(Task::Expr(val));},
                SirStmt::FieldAssign {val,..}=>add!(Task::Expr(val)),
                SirStmt::If {cond,then_body,else_body}=>{add!(Task::Expr(cond));for s in then_body.iter().chain(else_body){add!(Task::Stmt(s));}},
                SirStmt::While {cond,body}=>{add!(Task::Expr(cond));for s in body{add!(Task::Stmt(s));}},
                SirStmt::ForRange {start,end,body,is_parallel,..}=>{
                    if *is_parallel{return Err(error("parallel loop with scoped futex capability is not confined"));}
                    add!(Task::Expr(start));add!(Task::Expr(end));for s in body{add!(Task::Stmt(s));}
                }
                SirStmt::Switch {scrut,cases,default_body}=>{
                    add!(Task::Expr(scrut));for s in default_body{add!(Task::Stmt(s));}
                    for (_,body) in cases {
                        vb::charge_work(1,crate::span::Span::new(0,0))?;left=left.checked_sub(1).ok_or_else(||error("scoped-futex preflight work limit exceeded"))?;
                        for s in body{add!(Task::Stmt(s));}
                    }
                }
                SirStmt::CfgGraph {blocks,..}=>for b in blocks {
                    vb::charge_work(1,crate::span::Span::new(0,0))?;left=left.checked_sub(1).ok_or_else(||error("scoped-futex preflight work limit exceeded"))?;
                    add!(Task::Term(&b.term));for s in &b.stmts{add!(Task::Stmt(s));}
                },
                SirStmt::TailCallSelf {args}=>for e in args{add!(Task::Expr(e));},
                SirStmt::Prefetch {idx,..}=>add!(Task::Expr(idx)),
                SirStmt::SimdVecLoop {..}|SirStmt::Return(None)|SirStmt::Break|SirStmt::Continue=>{}
            },
            Task::Term(t)=>match t {
                SirCfgTerm::Branch {cond,..}|SirCfgTerm::Return(Some(cond))=>add!(Task::Expr(cond)),
                SirCfgTerm::Jump(_)|SirCfgTerm::Return(None)|SirCfgTerm::ExitCfg=>{}
            }
        }
    }
    if candidate {
        let mut queue=std::collections::VecDeque::new();
        for (idx,effect) in scoped_effect.iter().enumerate() {if *effect {queue.push_back(idx);}}
        while let Some(idx)=queue.pop_front() {
            vb::charge_work(1,crate::span::Span::new(0,0))?;left=left.checked_sub(1).ok_or_else(||error("scoped call graph work limit exceeded"))?;
            if p.funcs[idx].is_pure {return Err(error("scoped effect cannot have pure function metadata"));}
            for &caller in &callers[idx] {
                vb::charge_work(1,crate::span::Span::new(0,0))?;left=left.checked_sub(1).ok_or_else(||error("scoped call graph work limit exceeded"))?;
                if !scoped_effect[caller] {scoped_effect[caller]=true;queue.push_back(caller);}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stdlib::StdFn;
    fn program()->CompiledProgram {
        crate::compile_source_with_options("fn main()->int {return 0}",TargetOs::LinuxX86_64,
            crate::cpu::CpuFeatures::baseline(),OptTier::O0,None).unwrap().program
    }
    fn worker()->SirFunc {
        let mut f=program().funcs[0].clone();
        f.name="scope_worker".into();
        f.params=vec![("participant".into(),Type::ScopedFutexParticipant,0),("index".into(),Type::int(),1)];
        f.locals=vec![LocalSlot {name:"participant".into(),ty:Type::ScopedFutexParticipant,qword_count:1},
            LocalSlot {name:"index".into(),ty:Type::int(),qword_count:1},
            LocalSlot {name:"tmp".into(),ty:Type::int(),qword_count:1}];
        f.ret_ty=Type::int();f.is_async=false;
        f.body=vec![SirStmt::Return(Some(SirExpr::Int(0)))];f
    }
    fn check_worker(f:&SirFunc)->Result<(),Diagnostic> {
        let limits=VerificationLimits::default();let mut left=limits.max_nodes;
        verify_worker(f,limits,&mut left)
    }
    #[test]
    fn optimizer_scan_rejects_reserved_operations_without_capability_metadata() {
        let funcs=[StdFn::ScopedExecute {worker:0},StdFn::ScopedRun {worker:0},
            StdFn::ScopedWordCreate,StdFn::ScopedWordDrop,StdFn::ScopedWordLoad,
            StdFn::ScopedWordStore,StdFn::ScopedWordCas,StdFn::ScopedWordWait,StdFn::ScopedWordWake];
        let mut p=program();
        assert!(reject_optimizer_operations(&p,1000).is_ok());
        assert!(reject_optimizer_operations(&p,0).is_err());
        for func in funcs {
            // An unreachable nested expression still blocks optimization, even
            // though no owner or participant appears in any function metadata.
            p.funcs[0].body=vec![SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![
                SirStmt::Return(Some(SirExpr::Select {cond:Box::new(SirExpr::Bool(true)),then_val:Box::new(SirExpr::Int(1)),
                    else_val:Box::new(SirExpr::StdCall {func,args:vec![]})}))],else_body:vec![]}];
            assert!(reject_optimizer_operations(&p,1000).is_err(),"{func:?}");
            assert!(reject_optimizer_operations(&p,3).is_err(),"budget exhaustion: {func:?}");
        }
        // Empty switch cases consume fuel too, even without statements.
        p.funcs[0].body=vec![SirStmt::Switch {scrut:SirExpr::Int(0),
            cases:vec![(vec![0],vec![]),(vec![1],vec![]),(vec![2],vec![])],default_body:vec![]}];
        assert!(reject_optimizer_operations(&p,1000).is_ok());
        assert!(reject_optimizer_operations(&p,4).is_err());
        let call=||SirExpr::StdCall {func:StdFn::ScopedExecute {worker:0},args:vec![]};
        for term in [SirCfgTerm::Return(Some(call())),SirCfgTerm::Branch {
            cond:call(),then_bb:0,else_bb:0}] {
            p.funcs[0].body=vec![SirStmt::CfgGraph {entry:0,blocks:vec![SirCfgBlock {
                id:0,stmts:vec![],term}]}];
            assert!(reject_optimizer_operations(&p,1000).is_err());
        }
        p.funcs[0].body=vec![SirStmt::Expr(SirExpr::StdCall {func:StdFn::Abs,args:vec![SirExpr::Int(1)]})];
        assert!(reject_optimizer_operations(&p,1000).is_ok());
    }
    #[test]
    fn optimizer_scan_rejects_nested_reserved_metadata_without_a_valid_program() {
        let p=program();
        let hidden=[
            Type::Array(Box::new(Type::ScopedFutexWord),1),
            Type::Slice {elem:Box::new(Type::ScopedFutexParticipant),mutable:false},
            Type::Ref(Box::new(Type::ScopedFutexWord)),
            Type::Array(Box::new(Type::Ref(Box::new(Type::ScopedFutexParticipant))),2),
        ];
        for ty in hidden {
            let mut local=p.clone();local.funcs[0].locals.push(LocalSlot {name:"hidden".into(),ty:ty.clone(),qword_count:1});
            assert!(!has_direct_capability(&local.funcs[0]));
            assert!(reject_optimizer_operations(&local,1000).is_err(),"local {ty:?}");
            let mut param=p.clone();param.funcs[0].params.push(("hidden".into(),ty.clone(),0));
            assert!(reject_optimizer_operations(&param,1000).is_err(),"param {ty:?}");
            let mut ret=p.clone();ret.funcs[0].ret_ty=ty.clone();
            assert!(reject_optimizer_operations(&ret,1000).is_err(),"return {ty:?}");
            let mut structure=p.clone();structure.structs.push(StructDef {name:"Hidden".into(),
                fields:vec![("x".into(),ty.clone())],span:crate::span::Span::new(0,0)});
            assert!(reject_optimizer_operations(&structure,1000).is_err(),"unused struct {ty:?}");
        }
        let mut deep=Type::int();
        for _ in 0..=VerificationLimits::default().max_depth {deep=Type::Array(Box::new(deep),1);}
        let mut p=p;p.funcs[0].ret_ty=deep;
        assert!(reject_optimizer_operations(&p,1000).is_err()); // depth exhaustion is not a clean scan
    }
    #[test]
    fn worker_subset_borrows_participant_only_for_atomic_operations() {
        for func in [StdFn::ScopedWordLoad,StdFn::ScopedWordStore,StdFn::ScopedWordCas,StdFn::ScopedWordWait,StdFn::ScopedWordWake] {
            let mut f=worker();let mut args=vec![SirExpr::Int(0);func.signature().arguments.len()];args[0]=SirExpr::Var(0);
            f.body.insert(0,SirStmt::Expr(SirExpr::StdCall {func,args}));
            assert!(check_worker(&f).is_ok(),"{func:?}");
            let mut p=program();p.funcs.push(f);
            // A participant parameter alone never binds the worker: with no
            // execute/run site naming it, the word operation stays
            // unconfined and the whole program is rejected.
            assert_eq!(verify(&p,VerificationLimits::default()).unwrap_err().code,"E0901");
        }
        let mut f=worker();
        f.body.insert(0,SirStmt::While {cond:SirExpr::Bool(false),body:vec![
            SirStmt::Assign {slot:2,val:SirExpr::StdCall {func:StdFn::ScopedWordLoad,args:vec![SirExpr::Var(0)]}}]});
        assert!(check_worker(&f).is_ok());
    }
    #[test]
    fn worker_loop_control_is_lexically_scoped_even_in_unreachable_code() {
        for control in [SirStmt::Break, SirStmt::Continue] {
            let mut f=worker();
            f.body=vec![control.clone(),SirStmt::Return(Some(SirExpr::Int(0)))];
            assert!(check_worker(&f).is_err(),"top-level {control:?}");
            f.body=vec![SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![control.clone()],else_body:vec![]},
                SirStmt::Return(Some(SirExpr::Int(0)))];
            assert!(check_worker(&f).is_err(),"unreachable branch {control:?}");
            f.body=vec![SirStmt::While {cond:SirExpr::Bool(false),body:vec![
                SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![control.clone()],else_body:vec![]}]},
                SirStmt::Return(Some(SirExpr::Int(0)))];
            assert!(check_worker(&f).is_ok(),"nested while {control:?}");
            f.body=vec![SirStmt::ForRange {iter_slot:1,start:SirExpr::Int(0),end:SirExpr::Int(0),
                body:vec![control.clone()],is_parallel:false},SirStmt::Return(Some(SirExpr::Int(0)))];
            assert!(check_worker(&f).is_ok(),"for body {control:?}");
            f.body=vec![SirStmt::While {cond:SirExpr::Bool(false),body:vec![]},control.clone(),
                SirStmt::Return(Some(SirExpr::Int(0)))];
            assert!(check_worker(&f).is_err(),"after loop {control:?}");
        }
        let mut p=program();let symbol=p.strings.len();p.strings.push("scope_worker".into());
        let mut f=worker();f.body=vec![SirStmt::Break];p.funcs.push(f);
        p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall {
            func:StdFn::ScopedExecute {worker:symbol},args:vec![SirExpr::Int(0),SirExpr::Int(1)]}))];
        assert!(candidate_preflight(&p,VerificationLimits::default()).is_err());
        assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901");
    }
    #[test]
    fn worker_requires_an_explicit_final_return_without_proving_progress() {
        let mut f=worker();f.body.clear();assert!(check_worker(&f).is_err());
        f.body=vec![SirStmt::Expr(SirExpr::Int(0))];assert!(check_worker(&f).is_err());
        f.body=vec![SirStmt::While {cond:SirExpr::Bool(true),body:vec![]}];
        assert!(check_worker(&f).is_err()); // do not infer divergence
        f.body=vec![SirStmt::If {cond:SirExpr::Bool(true),then_body:vec![SirStmt::Return(Some(SirExpr::Int(0)))],
            else_body:vec![SirStmt::Return(Some(SirExpr::Int(1)))]}];
        assert!(check_worker(&f).is_err()); // conservative even if both arms return
        f.body.push(SirStmt::Return(Some(SirExpr::Int(2))));assert!(check_worker(&f).is_ok());
        f.body=vec![SirStmt::While {cond:SirExpr::Bool(true),body:vec![]},SirStmt::Return(Some(SirExpr::Int(0)))];
        assert!(check_worker(&f).is_ok()); // syntactic check does not prove termination
    }
    #[test]
    fn worker_rejects_division_remainder_and_shifts_without_trusting_intervals() {
        let binary=|op,lhs,rhs|SirExpr::Binary {op,lhs:Box::new(lhs),rhs:Box::new(rhs),
            // Deliberately false metadata: the syntax gate must not trust it.
            lhs_iv:Interval::exact(4),rhs_iv:Interval::exact(2)};
        for op in [BinOp::Div,BinOp::SafeDiv,BinOp::Rem,BinOp::Shl,BinOp::Shr] {
            for (lhs,rhs) in [(i64::MIN,-1),(1,0),(1,64)] {
                let dangerous=binary(op,SirExpr::Int(lhs),SirExpr::Int(rhs));
                let mut f=worker();f.body=vec![SirStmt::Return(Some(dangerous.clone()))];
                assert!(check_worker(&f).is_err(),"{op:?} {lhs} {rhs}");
                // Also reject a nested operand under a false branch and a
                // word operation; neither reachability nor metadata proves it safe.
                f.body=vec![SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![
                    SirStmt::Expr(SirExpr::StdCall {func:StdFn::ScopedWordStore,
                        args:vec![SirExpr::Var(0),binary(BinOp::Add,SirExpr::Int(1),dangerous)]})],else_body:vec![]}];
                assert!(check_worker(&f).is_err(),"nested {op:?}");
            }
        }
        for op in [BinOp::Add,BinOp::Sub,BinOp::Mul,BinOp::BitAnd,BinOp::BitOr,BinOp::BitXor,
                   BinOp::Eq,BinOp::Ne,BinOp::Lt,BinOp::Le,BinOp::Gt,BinOp::Ge,BinOp::And,BinOp::Or] {
            let mut f=worker();f.body=vec![SirStmt::Return(Some(binary(op,SirExpr::Var(1),SirExpr::Int(1))))];
            assert!(check_worker(&f).is_ok(),"{op:?}"); // subset, not a type or overflow proof
        }
        let mut p=program();let symbol=p.strings.len();p.strings.push("scope_worker".into());
        let mut f=worker();f.body=vec![SirStmt::Return(Some(binary(BinOp::Div,SirExpr::Int(1),SirExpr::Int(0))))];
        p.funcs.push(f);p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall {
            func:StdFn::ScopedExecute {worker:symbol},args:vec![SirExpr::Int(0),SirExpr::Int(1)]}))];
        assert!(candidate_preflight(&p,VerificationLimits::default()).is_err());
        assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901");
    }
    #[test]
    fn worker_scalar_reads_require_entry_initialization_not_may_writes() {
        let mut f=worker();f.body=vec![SirStmt::Return(Some(SirExpr::Var(2)))];
        assert!(check_worker(&f).is_err());
        f.body.insert(0,SirStmt::Let {slot:2,init:SirExpr::Int(0)});
        assert!(check_worker(&f).is_ok());
        f.body.insert(1,SirStmt::While {cond:SirExpr::Bool(false),body:vec![
            SirStmt::Assign {slot:2,val:SirExpr::StdCall {func:StdFn::ScopedWordLoad,args:vec![SirExpr::Var(0)]}}]});
        assert!(check_worker(&f).is_ok());
        let mut f=worker();f.body=vec![SirStmt::If {cond:SirExpr::Bool(true),then_body:vec![
            SirStmt::Assign {slot:2,val:SirExpr::Int(1)}],else_body:vec![]},SirStmt::Return(Some(SirExpr::Var(2)))];
        assert!(check_worker(&f).is_err()); // even apparently true branches are not entry facts
        let mut f=worker();f.body=vec![SirStmt::While {cond:SirExpr::Bool(false),body:vec![
            SirStmt::Assign {slot:2,val:SirExpr::Int(1)}]},SirStmt::Return(Some(SirExpr::Var(2)))];
        assert!(check_worker(&f).is_err());
        let mut f=worker();f.body=vec![SirStmt::Expr(SirExpr::Int(1)),SirStmt::Let {slot:2,init:SirExpr::Int(0)},
            SirStmt::Return(Some(SirExpr::Var(2)))];
        assert!(check_worker(&f).is_err()); // later lets are intentionally not entry facts
        let mut f=worker();f.body=vec![SirStmt::Let {slot:2,init:SirExpr::StdCall {
            func:StdFn::ScopedWordLoad,args:vec![SirExpr::Var(0)]}},SirStmt::Return(Some(SirExpr::Var(2)))];
        assert!(check_worker(&f).is_err()); // nonliteral initializer stays conservative
        let mut f=worker();f.body=vec![SirStmt::Return(Some(SirExpr::Var(1)))];
        assert!(check_worker(&f).is_ok()); // worker index is an ABI parameter
    }
    #[test]
    fn worker_subset_rejects_escape_forgery_calls_and_exhaustion() {
        let bad_expressions=vec![
            SirExpr::Var(0),
            SirExpr::StdCall {func:StdFn::ScopedWordLoad,args:vec![SirExpr::Int(0)]},
            SirExpr::StdCall {func:StdFn::ScopedWordStore,args:vec![SirExpr::Var(0),SirExpr::Var(0)]},
            SirExpr::StdCall {func:StdFn::ScopedWordDrop,args:vec![SirExpr::Var(0),SirExpr::Int(0)]},
            SirExpr::StdCall {func:StdFn::SchedFork,args:vec![]},
            SirExpr::Call {func_name:"external".into(),args:vec![SirExpr::Var(0)]},
            SirExpr::Var(999),
        ];
        for expr in bad_expressions {
            let mut f=worker();f.body.insert(0,SirStmt::Expr(expr.clone()));
            assert!(check_worker(&f).is_err(),"{expr:?}");
        }
        let mut f=worker();f.body[0]=SirStmt::Return(Some(SirExpr::Var(0)));assert!(check_worker(&f).is_err());
        let mut f=worker();f.body.insert(0,SirStmt::Assign {slot:0,val:SirExpr::Int(1)});assert!(check_worker(&f).is_err());
        let mut f=worker();f.body.insert(0,SirStmt::ForRange {iter_slot:1,start:SirExpr::Int(0),end:SirExpr::Int(1),body:vec![],is_parallel:true});assert!(check_worker(&f).is_err());
        let mut f=worker();f.is_async=true;assert!(check_worker(&f).is_err());
        let mut f=worker();f.locals[2].ty=Type::ScopedFutexParticipant;assert!(check_worker(&f).is_err());
        let mut f=worker();f.params[1].2=0;assert!(check_worker(&f).is_err());
        let mut f=worker();f.params.push(("extra".into(),Type::int(),2));assert!(check_worker(&f).is_err());
        let f=worker();let limits=VerificationLimits {max_nodes:2,max_depth:256};let mut left=limits.max_nodes;
        assert!(verify_worker(&f,limits,&mut left).is_err());
        let limits=VerificationLimits {max_nodes:100,max_depth:0};let mut left=limits.max_nodes;
        assert!(verify_worker(&f,limits,&mut left).is_err());
    }
    #[test]
    fn structured_run_candidate_binds_symbol_and_direct_nominal_owner_without_enabling_it() {
        let mut p=program();
        p.funcs[0].locals=vec![
            LocalSlot {name:"owner".into(),ty:Type::ScopedFutexWord,qword_count:1},
            LocalSlot {name:"count".into(),ty:Type::int(),qword_count:1}];
        p.funcs.push(worker());
        let symbol=p.strings.len();p.strings.push("scope_worker".into());
        let args=vec![SirExpr::Var(0),SirExpr::Var(1)];
        let check=|p:&CompiledProgram,caller,worker,args:&[SirExpr]| {
            let limits=VerificationLimits::default();let mut left=limits.max_nodes;
            verify_run_site(p,caller,worker,args,limits,&mut left)
        };
        assert!(check(&p,0,symbol,&args).is_err()); // nominal type is not an initialization fact
        p.funcs[0].body.insert(0,SirStmt::Let {slot:1,init:SirExpr::Int(2)});
        assert!(check(&p,0,symbol,&args).is_ok());
        let mut conditional=p.clone();conditional.funcs[0].body[0]=SirStmt::If {
            cond:SirExpr::Bool(true),then_body:vec![SirStmt::Let {slot:1,init:SirExpr::Int(2)}],else_body:vec![]};
        assert!(check(&conditional,0,symbol,&args).is_err());
        let mut param=p.clone();param.funcs[0].body.remove(0);
        param.funcs[0].params.push(("count".into(),Type::int(),1));
        assert!(check(&param,0,symbol,&args).is_ok());
        for n in [0,1,64] {assert!(check(&p,0,symbol,&[SirExpr::Var(0),SirExpr::Int(n)]).is_ok());}
        for n in [-1,65,i64::MAX] {assert!(check(&p,0,symbol,&[SirExpr::Var(0),SirExpr::Int(n)]).is_err());}
        assert!(check(&p,0,usize::MAX,&args).is_err());
        assert!(check(&p,usize::MAX,1,&args).is_err());
        let mut self_target=p.clone();self_target.strings[symbol]="main".into();
        assert!(check(&self_target,0,symbol,&args).is_err());
        assert!(check(&p,0,symbol,&[]).is_err());
        assert!(check(&p,0,symbol,&[SirExpr::Int(0),SirExpr::Int(1)]).is_err());
        assert!(check(&p,0,symbol,&[SirExpr::Var(1),SirExpr::Int(1)]).is_err());
        assert!(check(&p,0,symbol,&[SirExpr::Var(0),SirExpr::Var(0)]).is_err());
        let mut bad=p.clone();bad.funcs[0].locals[0].qword_count=2;assert!(check(&bad,0,symbol,&args).is_err());
        let mut bad=p.clone();bad.funcs[0].is_async=true;assert!(check(&bad,0,symbol,&args).is_err());
        let mut bad=p.clone();bad.funcs[1].params[0].1=Type::int();assert!(check(&bad,0,symbol,&args).is_err());
        let mut bad=p.clone();bad.funcs[1].body.insert(0,SirStmt::Expr(SirExpr::Var(0)));assert!(check(&bad,0,symbol,&args).is_err());
        let mut bad=p.clone();bad.funcs.push(bad.funcs[1].clone());assert!(check(&bad,0,symbol,&args).is_err());
        // Reordering the function vector must not silently retarget this site.
        let mut reordered=p.clone();let mut other=worker();other.name="other_worker".into();
        other.body.insert(0,SirStmt::Expr(SirExpr::Var(0))); // invalid if selected
        reordered.funcs.push(other);reordered.funcs.swap(1,2);
        assert_eq!(reordered.funcs[1].name,"other_worker");
        assert!(check(&reordered,0,symbol,&args).is_ok());
        reordered.funcs[2].name="renamed_worker".into();
        assert!(check(&reordered,0,symbol,&args).is_err());
        let limits=VerificationLimits::default();let mut left=1;
        assert!(verify_run_site(&p,0,symbol,&args,limits,&mut left).is_err());
        // A structurally acceptable site is still explicitly rejected both by
        // the whole-program gate and by the mandatory verifier.
        p.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall {func:StdFn::ScopedRun {worker:symbol},args}));
        assert_eq!(verify(&p,limits).unwrap_err().code,"E0901");
        assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901");
    }
    #[test]
    fn complete_scope_site_binds_confined_worker_without_exposing_owner() {
        let mut p=program();let slot=p.funcs[0].locals.len();
        p.funcs[0].locals.push(LocalSlot {name:"count".into(),ty:Type::int(),qword_count:1});
        p.funcs.push(worker());let symbol=p.strings.len();p.strings.push("scope_worker".into());
        let limits=VerificationLimits::default();
        let check=|p:&CompiledProgram,worker,args:&[SirExpr]| {
            let mut left=limits.max_nodes;verify_execute_site(p,0,worker,args,limits,&mut left)
        };
        let args=vec![SirExpr::Int(0),SirExpr::Var(slot)];
        assert!(check(&p,symbol,&args).is_err()); // local metadata is not initialization
        p.funcs[0].body.insert(0,SirStmt::Let {slot,init:SirExpr::Int(2)});
        assert!(check(&p,symbol,&args).is_ok());
        // ABI integer parameters are entry facts too.
        let mut param=p.clone();param.funcs[0].body.remove(0);
        param.funcs[0].params.push(("count".into(),Type::int(),slot));
        assert!(check(&param,symbol,&args).is_ok());
        // Conditional, loop-only and late writes cannot establish an entry
        // fact; unreachable reads are still checked rather than trusted.
        for init in [
            SirStmt::If {cond:SirExpr::Bool(true),then_body:vec![SirStmt::Let {slot,init:SirExpr::Int(2)}],else_body:vec![]},
            SirStmt::While {cond:SirExpr::Bool(false),body:vec![SirStmt::Let {slot,init:SirExpr::Int(2)}]},
            SirStmt::Assign {slot,val:SirExpr::Int(2)},
            SirStmt::Let {slot,init:SirExpr::Bool(true)},
        ] {
            let mut bad=p.clone();bad.funcs[0].body[0]=init;
            assert!(check(&bad,symbol,&args).is_err());
        }
        let mut bad=p.clone();bad.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::Int(0)));
        assert!(check(&bad,symbol,&args).is_err());
        let mut left=0;
        assert!(verify_execute_site(&p,0,symbol,&args,limits,&mut left).is_err());
        // Range errors are reported by the runtime, not accepted as proof of
        // a bounded dynamic value by this syntax-only preflight.
        assert!(check(&p,symbol,&[SirExpr::Int(-1),SirExpr::Int(65)]).is_ok());
        assert!(check(&p,usize::MAX,&args).is_err());
        assert!(check(&p,symbol,&[]).is_err());
        assert!(check(&p,symbol,&[SirExpr::Bool(true),SirExpr::Int(1)]).is_err());
        assert!(check(&p,symbol,&[SirExpr::Var(99),SirExpr::Int(1)]).is_err());
        let mut bad=p.clone();bad.funcs[0].is_async=true;assert!(check(&bad,symbol,&args).is_err());
        let mut bad=p.clone();bad.funcs[1].body.insert(0,SirStmt::Expr(SirExpr::Var(0)));
        assert!(check(&bad,symbol,&args).is_err());
        let mut bad=p.clone();bad.funcs.push(bad.funcs[1].clone());assert!(check(&bad,symbol,&args).is_err());
        p.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall {func:StdFn::ScopedExecute {worker:symbol},args}));
        assert_eq!(verify(&p,limits).unwrap_err().code,"E0901");
        assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901");
    }
    #[test]
    fn complete_scope_candidate_has_bounded_whole_program_syntactic_containment_only() {
        let mut p=program();let symbol=p.strings.len();p.strings.push("scope_worker".into());
        let mut w=worker();
        w.body.insert(0,SirStmt::Expr(SirExpr::StdCall {func:StdFn::ScopedWordLoad,args:vec![SirExpr::Var(0)]}));
        p.funcs.push(w);
        p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall {
            func:StdFn::ScopedExecute {worker:symbol},args:vec![SirExpr::Int(0),SirExpr::Int(2)]}))];
        let limits=VerificationLimits::default();
        assert!(candidate_preflight(&p,limits).is_ok());
        for idx in [0,1] {
            let mut bad=p.clone();bad.funcs[idx].is_pure=true;
            assert!(candidate_preflight(&bad,limits).is_err()); // executor and worker are effectful
        }
        let mut transitive=p.clone();
        let mut wrapper=transitive.funcs[0].clone();wrapper.name="wrapper".into();wrapper.is_pure=false;
        wrapper.body=vec![SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![SirStmt::Expr(SirExpr::Call {
            func_name:"main".into(),args:vec![]})],else_body:vec![]}];
        transitive.funcs.push(wrapper);
        let mut root=transitive.funcs[2].clone();root.name="root".into();
        root.body=vec![SirStmt::Return(Some(SirExpr::Call {func_name:"wrapper".into(),args:vec![]}))];
        transitive.funcs.push(root);
        assert!(candidate_preflight(&transitive,limits).is_ok());
        transitive.funcs[3].is_pure=true;
        assert!(candidate_preflight(&transitive,limits).is_err()); // transitive, even through dead branch
        transitive.funcs[3].is_pure=false;
        transitive.funcs[2].body.push(SirStmt::Expr(SirExpr::Call {func_name:"root".into(),args:vec![]}));
        assert!(candidate_preflight(&transitive,limits).is_ok()); // recursive graph terminates
        transitive.funcs[2].is_pure=true;
        assert!(candidate_preflight(&transitive,limits).is_err());
        let mut unknown=p.clone();unknown.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::Call {func_name:"missing".into(),args:vec![]}));
        assert!(candidate_preflight(&unknown,limits).is_err());
        let mut with_local=p.clone();
        let local=with_local.funcs[0].locals.len();
        with_local.funcs[0].locals.push(LocalSlot {name:"initial".into(),ty:Type::int(),qword_count:1});
        with_local.funcs[0].body=vec![SirStmt::Let {slot:local,init:SirExpr::Int(7)},
            SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![SirStmt::Return(Some(SirExpr::StdCall {
                func:StdFn::ScopedExecute {worker:symbol},args:vec![SirExpr::Var(local),SirExpr::Int(2)]}))],else_body:vec![]}];
        assert!(candidate_preflight(&with_local,limits).is_ok());
        with_local.funcs[0].body.remove(0);
        assert!(candidate_preflight(&with_local,limits).is_err()); // unreachable != initialized
        // The well-formed candidate is the verified execute form: mandatory
        // verification accepts it, and every optimizer tier preserves the
        // snapshot by identity (scoped fence bypass). This still asserts no
        // lifetime, cleanup or provenance proof beyond the confinement
        // receipt — those obligations remain with the runtime tests and the
        // evidence table in the design document.
        assert!(verify(&p,limits).is_ok());
        if let Err(e)=crate::sir_verify::verify_program(&p) {panic!("verify_program: {e:?}");}
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let mut clone=p.clone();
            crate::tiers::optimize_program_with_tier(&mut clone,tier,&crate::cpu::CpuFeatures::baseline(),None)
                .unwrap_or_else(|e|panic!("{tier:?}: {e:?}"));
            assert_eq!(clone.funcs,p.funcs,"{tier:?} must preserve the scoped snapshot");
        }
        for intrinsic in [StdFn::SchedFork,StdFn::SchedWait,StdFn::SchedLoad,StdFn::HostSignal,StdFn::Min] {
            let mut bad=p.clone();bad.funcs[0].body.insert(0,SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![
                SirStmt::Expr(SirExpr::StdCall {func:intrinsic,args:vec![]})],else_body:vec![]});
            assert!(candidate_preflight(&bad,limits).is_err(),"{intrinsic:?}");
        }
        let mut bad=p.clone();bad.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::Call {func_name:"scope_worker".into(),args:vec![]}));
        assert!(candidate_preflight(&bad,limits).is_err());
        let mut bad=p.clone();bad.funcs[0].body.insert(0,SirStmt::Expr(SirExpr::StdCall {func:StdFn::ScopedWordLoad,args:vec![SirExpr::Var(0)]}));
        assert!(candidate_preflight(&bad,limits).is_err());
        let mut bad=p.clone();bad.funcs[1].body.insert(0,SirStmt::Expr(SirExpr::Var(0)));
        assert!(candidate_preflight(&bad,limits).is_err());
        let mut bad=p.clone();bad.funcs[0].locals.push(LocalSlot {name:"stolen".into(),ty:Type::ScopedFutexParticipant,qword_count:1});
        assert!(candidate_preflight(&bad,limits).is_err());
        let diagnostic=crate::sir_verify::verify_program(&bad).unwrap_err();
        assert!(format!("{diagnostic:?}").contains("participant may only be direct worker metadata"),"{diagnostic:?}");
        let mut bad=p.clone();bad.funcs[0].ret_ty=Type::Array(Box::new(Type::ScopedFutexWord),1);
        assert!(candidate_preflight(&bad,limits).is_err());
        let mut bad=p.clone();bad.structs.push(StructDef {name:"Hidden".into(),fields:vec![("p".into(),
            Type::Slice {elem:Box::new(Type::ScopedFutexParticipant),mutable:false})],span:crate::span::Span::new(0,0)});
        assert!(candidate_preflight(&bad,limits).is_err());
        let mut bad=p.clone();bad.funcs.push(bad.funcs[1].clone());assert!(candidate_preflight(&bad,limits).is_err());
        let mut bad=p.clone();bad.funcs[0].is_async=true;assert!(candidate_preflight(&bad,limits).is_err());
        let mut bad=p.clone();bad.funcs[0].body.insert(0,SirStmt::ForRange {iter_slot:0,start:SirExpr::Int(0),end:SirExpr::Int(1),body:vec![],is_parallel:true});
        assert!(candidate_preflight(&bad,limits).is_err());
        assert!(candidate_preflight(&p,VerificationLimits {max_nodes:5,max_depth:256}).is_err());
        assert!(candidate_preflight(&p,VerificationLimits {max_nodes:100,max_depth:0}).is_err());
    }
    #[test]
    fn run_site_preflight_uses_the_enclosing_function_even_in_unreachable_cfg() {
        let mut p=program();let symbol=p.strings.len();p.strings.push("scope_worker".into());
        let mut caller=p.funcs[0].clone();caller.name="caller".into();
        caller.locals=vec![LocalSlot {name:"owner".into(),ty:Type::ScopedFutexWord,qword_count:1}];
        caller.body=vec![SirStmt::CfgGraph {entry:0,blocks:vec![SirCfgBlock {
            id:0,stmts:vec![],term:SirCfgTerm::Return(Some(SirExpr::StdCall {
                func:StdFn::ScopedRun {worker:symbol},args:vec![SirExpr::Var(0),SirExpr::Int(2)]}))}]}];
        p.funcs.push(caller);p.funcs.push(worker());
        // The bounded owner form admits a well-formed run site even in an
        // unreachable CFG region: reachability is not this receipt's job,
        // and the enclosing function's metadata (owner local, count, target)
        // is what the site check reads. Initialization of that owner is the
        // mandatory dataflow's job in the full pipeline, not this walk's.
        verify(&p,VerificationLimits::default())
            .unwrap_or_else(|e|panic!("valid run site in unreachable CFG must verify: {e:?}"));
        p.funcs[1].locals[0].ty=Type::int();
        let err=verify(&p,VerificationLimits::default()).unwrap_err();
        assert!(format!("{err:?}").contains("direct nominal owner"),"{err:?}");
    }
    #[test]
    fn ordinary_calls_cannot_enter_a_scoped_worker() {
        let mut p=program();p.funcs.push(worker());
        // Op-less participant metadata is confined but not itself a
        // violation; the ordinary-call edge below is.
        assert!(verify(&p,VerificationLimits::default()).is_ok());
        p.funcs[0].body.insert(0,SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![
            SirStmt::Expr(SirExpr::Call {func_name:"scope_worker".into(),args:vec![]})],else_body:vec![]});
        let err=verify(&p,VerificationLimits::default()).unwrap_err();
        assert!(format!("{err:?}").contains("cannot be called by ordinary SIR"));
        p.funcs.swap(0,1); // name directory must not depend on function order
        assert!(verify(&p,VerificationLimits::default()).is_err());
        let mut f=worker();f.body.insert(0,SirStmt::TailCallSelf {args:vec![]});
        assert!(check_worker(&f).is_err());
    }
    #[test]
    fn rejects_untracked_scheduler_operations_even_in_other_unreachable_functions() {
        for func in [StdFn::SchedMmap,StdFn::SchedFork,StdFn::SchedWait,StdFn::SchedLoad,StdFn::SchedStore,
                     StdFn::SchedSpawn,StdFn::SchedCancel,StdFn::ChanSend,StdFn::IoFuture,
                     StdFn::Min,StdFn::HostOpen] {
            let mut p=program();
            let mut unrelated=p.funcs[0].clone();unrelated.name="unreachable_hazard".into();
            unrelated.body=vec![SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![
                SirStmt::Expr(SirExpr::StdCall {func,args:vec![]})],else_body:vec![]}];
            p.funcs.push(unrelated);
            assert_eq!(verify(&p,VerificationLimits::default()).unwrap_err().code,"E0901","{func:?}");
        }
    }
    #[test]
    fn whole_program_preflight_charges_functions_and_all_parameters_globally() {
        let mut p=program();p.funcs[0].body.clear();
        p.funcs[0].params=vec![("v".into(),Type::int(),0);4];
        let mut second=p.funcs[0].clone();second.name="other".into();p.funcs.push(second);
        let low=VerificationLimits {max_nodes:9,max_depth:256};
        // Each function fits the old individual cap, and neither queues a
        // body task, but together their function/parameter scans exceed fuel.
        assert!(verify(&p,low).is_err());
        assert!(candidate_preflight(&p,low).is_err());
        assert!(verify(&p,VerificationLimits {max_nodes:10,max_depth:256}).is_ok());
        assert!(candidate_preflight(&p,VerificationLimits {max_nodes:100,max_depth:256}).is_ok());
    }
    #[test]
    fn rejects_parallel_and_async_nodes_and_work_exhaustion() {
        let mut p=program();
        p.funcs[0].body.push(SirStmt::ForRange {iter_slot:0,start:SirExpr::Int(0),end:SirExpr::Int(1),body:vec![],is_parallel:true});
        assert_eq!(verify(&p,VerificationLimits::default()).unwrap_err().code,"E0901");
        let mut p=program();p.funcs[0].body.push(SirStmt::Expr(SirExpr::Await {future_slot:0}));
        assert_eq!(verify(&p,VerificationLimits::default()).unwrap_err().code,"E0901");
        let mut p=program();p.funcs[0].body.push(SirStmt::Expr(SirExpr::ParReduce {
            iter_slot:0,start:Box::new(SirExpr::Int(0)),end:Box::new(SirExpr::Int(1)),
            init:Box::new(SirExpr::Int(0)),op:ReduceOp::Add,body_expr:Box::new(SirExpr::Int(0))}));
        assert_eq!(verify(&p,VerificationLimits::default()).unwrap_err().code,"E0901");
        let mut p=program();p.funcs[0].body.push(SirStmt::CfgGraph {entry:0,blocks:vec![SirCfgBlock {
            id:0,stmts:vec![],term:SirCfgTerm::Return(Some(SirExpr::StdCall {func:StdFn::SchedFork,args:vec![]}))}]});
        assert_eq!(verify(&p,VerificationLimits::default()).unwrap_err().code,"E0901");
        let mut p=program();p.funcs[0].is_async=true;
        assert_eq!(verify(&p,VerificationLimits::default()).unwrap_err().code,"E0901");
        let p=program();
        assert!(verify(&p,VerificationLimits::default()).is_ok());
        assert_eq!(verify(&p,VerificationLimits {max_nodes:0,max_depth:256}).unwrap_err().code,"E0901");
    }
    #[test]
    fn internal_operations_are_rejected_without_any_reserved_type_metadata() {
        for func in [StdFn::ScopedExecute {worker:0},StdFn::ScopedExecute {worker:usize::MAX},StdFn::ScopedRun {worker:0},StdFn::ScopedRun {worker:usize::MAX},StdFn::ScopedWordCreate,StdFn::ScopedWordDrop,StdFn::ScopedWordLoad,
                     StdFn::ScopedWordStore,StdFn::ScopedWordCas,StdFn::ScopedWordWait,StdFn::ScopedWordWake] {
            let mut p=program();
            let mut unrelated=p.funcs[0].clone();
            unrelated.name="unreachable_internal_operation".into();
            // An ignored constructor has no owner local/parameter/return type.
            // Even syntactically unreachable functions are verified.
            unrelated.body=vec![SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![
                SirStmt::Expr(SirExpr::StdCall {func,args:vec![SirExpr::Int(0);func.signature().arguments.len()]})
            ],else_body:vec![]},SirStmt::Return(Some(SirExpr::Int(0)))];
            p.funcs.push(unrelated);
            let err=crate::sir_verify::verify_program(&p).unwrap_err();
            assert_eq!(err.code,"E0901");
            // Owner-form operations die at their statement/site checks with
            // the structural owner diagnostic; execute and participant
            // operations die in the confinement receipt (invalid binding or
            // the fail-closed operation policy). All are E0901.
            let message=format!("{err:?}");
            assert!(["internal scoped futex operation","intrinsic, parallel or async","scoped worker","direct nominal owner"]
                .iter().any(|marker|message.contains(marker)),"{func:?}: {err:?}");
            assert_eq!(crate::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).unwrap_err().code,"E0901");
            for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
                let mut candidate=p.clone();
                let err=crate::tiers::optimize_program_with_tier(&mut candidate,tier,&crate::cpu::CpuFeatures::baseline(),None).unwrap_err();
                assert_eq!(err.code,"E0901","{func:?} {tier:?}");
                let message=format!("{err:?}");
                assert!(["internal scoped futex operation","intrinsic, parallel or async","scoped worker","direct nominal owner"]
                    .iter().any(|marker|message.contains(marker)),"{func:?} {tier:?}: {err:?}");
            }
        }
    }
    #[test]
    fn capability_preflight_applies_confinement_before_fail_closed_rejection() {
        let mut p=program();
        p.funcs[0].locals.push(LocalSlot {name:"futex".into(),ty:Type::ScopedFutexWord,qword_count:1});
        p.funcs[0].body.push(SirStmt::Expr(SirExpr::StdCall {func:StdFn::SchedFork,args:vec![]}));
        let err=crate::sir_verify::verify_program(&p).unwrap_err();
        assert_eq!(err.code,"E0901");
        // The owner local trips the nested-capability rejection inside the
        // confinement receipt itself; both this and the operation policy are
        // confinement-layer diagnostics, not an unrelated structural error.
        let message=format!("{err:?}");
        assert!(message.contains("complete scope cannot expose an owner type")||
            message.contains("intrinsic, parallel or async"),"{err:?}");
        // With participant metadata but no owner local the same program is
        // rejected by the fail-closed operation policy alone. (A program
        // with no scoped marker at all is an ordinary program: SchedFork is
        // a normal intrinsic there and no confinement receipt applies.)
        let mut scoped=program();
        scoped.funcs.push(worker());
        scoped.funcs[0].body.push(SirStmt::Expr(SirExpr::StdCall {func:StdFn::SchedFork,args:vec![]}));
        let err=crate::sir_verify::verify_program(&scoped).unwrap_err();
        assert_eq!(err.code,"E0901");
        assert!(format!("{err:?}").contains("intrinsic, parallel or async"),"{err:?}");
    }
}
