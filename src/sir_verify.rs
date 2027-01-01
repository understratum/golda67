//! Bounded SIR validation: representation, logical/register types, metadata,
//! definite initialization and conservative interprocedural frame escapes.
//! Not a complete ownership/loan, refinement, or semantic equivalence proof.
use crate::ast::*;
use crate::diag::Diagnostic;
use crate::stdlib::StdFn;
use std::collections::{HashMap, HashSet};
use crate::verifier_budget as vb;
use crate::input_budgets::BudgetErrorKind;

fn error(f: &SirFunc, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error("E0901",format!("invalid SIR in `{}`: {}",f.name,message.into()),f.span,
        "compiler representation invariant violated")
        .with_fix("report this compiler bug with the source and optimization level; do not use the output binary")
}

/// Resource-limit exhaustion caused by the input (verifier count/depth/work
/// caps).  Reported as the existing E0905 resource diagnostic; the message
/// text is the caller's, unchanged.  Structural invariants keep `error()`.
fn budget_error(f: &SirFunc, kind: BudgetErrorKind, message: &str) -> Diagnostic {
    crate::input_budgets::resource_diagnostic(
        f.span,
        &crate::input_budgets::BudgetError::new(kind, message),
    )
}

/// A borrowed, allocation-free, exhaustive child iterator. Adding an expression
/// variant requires an explicit decision here; wide nodes borrow their slice.
#[derive(Clone)]
pub enum ExprChildren<'a> {
    Fixed(std::array::IntoIter<Option<&'a SirExpr>,4>),
    Slice(std::slice::Iter<'a,SirExpr>),
}
impl<'a> Iterator for ExprChildren<'a> {
    type Item=&'a SirExpr;
    fn next(&mut self)->Option<Self::Item> {
        match self { Self::Fixed(i)=>i.find_map(|x|x),Self::Slice(i)=>i.next() }
    }
    fn size_hint(&self)->(usize,Option<usize>) { let n=self.len(); (n,Some(n)) }
}
impl DoubleEndedIterator for ExprChildren<'_> {
    fn next_back(&mut self)->Option<Self::Item> {
        match self { Self::Fixed(i)=>i.rev().find_map(|x|x),Self::Slice(i)=>i.next_back() }
    }
}
impl ExactSizeIterator for ExprChildren<'_> {
    fn len(&self)->usize {
        match self { Self::Fixed(i)=>i.as_slice().iter().filter(|x|x.is_some()).count(),Self::Slice(i)=>i.len() }
    }
}
pub fn expr_children(e:&SirExpr)->ExprChildren<'_> {
    use SirExpr::*;
    let a=match e {
        Int(_)|FloatBits(_)|Bool(_)|StrId(_)|Var(_)|FieldLoad { .. }|Await { .. }=>[None;4],
        Unary { expr,.. }|Popcnt(expr)|Tzcnt(expr)|Lzcnt(expr)|Bswap(expr)|Abs(expr)
        |Blsr(expr)|Blsi(expr)|ArrayRepeat { val:expr,.. }|ClosedFormSquareSum { end:expr }
        |ClosedFormXorZeroToN { end:expr }=>[Some(expr.as_ref()),None,None,None],
        Binary { lhs,rhs,.. }|FloatBin { lhs,rhs,.. }|Rotl(lhs,rhs)|Rotr(lhs,rhs)
        |Min(lhs,rhs)|Max(lhs,rhs)|AndNot(lhs,rhs)|RuntimeDivMagic { dividend:lhs,divisor:rhs,.. }
        |ClosedFormLinearSum { start:lhs,end:rhs,.. }=>[Some(lhs.as_ref()),Some(rhs.as_ref()),None,None],
        Clamp(a,b,c)|Fma { a,b,c }|Select { cond:a,then_val:b,else_val:c }=>[Some(a.as_ref()),Some(b.as_ref()),Some(c.as_ref()),None],
        Lea { base,index,.. }=>[base.as_deref(),Some(index.as_ref()),None,None],
        ArrayLit { elems,.. }|StructLit { fields:elems,.. }|Call { args:elems,.. }|StdCall { args:elems,.. }=>return ExprChildren::Slice(elems.iter()),
        Index { idx,.. }=>[Some(idx.as_ref()),None,None,None],
        SafeGetOr { idx,fallback,.. }=>[Some(idx.as_ref()),Some(fallback.as_ref()),None,None],
        ParReduce { start,end,init,body_expr,.. }=>[Some(start.as_ref()),Some(end.as_ref()),Some(init.as_ref()),Some(body_expr.as_ref())],
    };
    ExprChildren::Fixed(a.into_iter())
}

/// An address operand cannot be replaced by its scalar value. Conservative
/// optimization guard until parameter-storage remapping is implemented.
pub(crate) fn takes_shared_address(e:&SirExpr)->bool {
    let mut stack=vec![e];while let Some(e)=stack.pop(){if matches!(e,SirExpr::StdCall {func:StdFn::SharedBorrow|StdFn::SretBorrow,..}){return true;}stack.extend(expr_children(e));}false
}
pub(crate) fn has_shared_addresses(f:&SirFunc)->bool {!shared_address_slots(f).is_empty()}
pub(crate) fn shared_address_slots(f:&SirFunc)->HashSet<usize> {
    let mut slots=HashSet::new();
    let mut stmts:Vec<_>=f.body.iter().collect();
    while let Some(s)=stmts.pop(){let mut exprs=Vec::new();match s {
        SirStmt::Let {init,..}|SirStmt::Assign {val:init,..}|SirStmt::Expr(init)|SirStmt::Return(Some(init))|SirStmt::FieldAssign {val:init,..}=>exprs.push(init),
        SirStmt::IndexAssign {idx,val,..}=>exprs.extend([idx,val]),
        SirStmt::If {cond,then_body,else_body}=>{exprs.push(cond);stmts.extend(then_body);stmts.extend(else_body);},
        SirStmt::While {cond,body}=>{exprs.push(cond);stmts.extend(body);},
        SirStmt::ForRange {start,end,body,..}=>{exprs.extend([start,end]);stmts.extend(body);},
        SirStmt::Switch {scrut,cases,default_body}=>{exprs.push(scrut);for (_,b) in cases{stmts.extend(b);}stmts.extend(default_body);},
        SirStmt::CfgGraph {blocks,..}=>for b in blocks{stmts.extend(&b.stmts);match &b.term{SirCfgTerm::Branch {cond,..}|SirCfgTerm::Return(Some(cond))=>exprs.push(cond),_=>{}}},
        SirStmt::TailCallSelf {args}=>exprs.extend(args),SirStmt::Prefetch {idx,..}=>exprs.push(idx),_=>{},
    }
    while let Some(e)=exprs.pop(){
        if let SirExpr::StdCall {func:StdFn::SharedBorrow|StdFn::SretBorrow,args}=e {if let Some(SirExpr::Var(slot))=args.first(){slots.insert(*slot);}}
        exprs.extend(expr_children(e));
    }}slots
}

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
enum Scalar { Sret, Ref,Int,Bool,Float,Str,Void,Array,Slice,Struct,Owned,Mapped,ScopedFutex,ScopedParticipant,PageAccess,PageAdvice,Dma,Flight,Device,Irq,Vector,Fat }
fn scalar_type(t:&Type)->Option<Scalar> {
    match t { Type::AbiWord {..}=>Some(Scalar::Int),Type::Sret(_)=>Some(Scalar::Sret),Type::Ref(_)=>Some(Scalar::Ref),Type::Int(_)|Type::BitInt { .. }=>Some(Scalar::Int),Type::Bool=>Some(Scalar::Bool),
        Type::Float(_)|Type::F32=>Some(Scalar::Float),Type::Str=>Some(Scalar::Str),Type::Void=>Some(Scalar::Void),
        Type::Array(..)=>Some(Scalar::Array),Type::Slice {..}=>Some(Scalar::Slice),Type::Struct(_)=>Some(Scalar::Struct),
        Type::OwnedBuf=>Some(Scalar::Owned),Type::MappedPages=>Some(Scalar::Mapped),Type::ScopedFutexWord=>Some(Scalar::ScopedFutex),Type::ScopedFutexParticipant=>Some(Scalar::ScopedParticipant),Type::Enum(name) if name=="PageAccess"=>Some(Scalar::PageAccess),Type::Enum(name) if name=="PageAdvice"=>Some(Scalar::PageAdvice),Type::DmaBuf=>Some(Scalar::Dma),Type::DmaInFlight=>Some(Scalar::Flight),
        Type::DeviceCap(_)=>Some(Scalar::Device),Type::IrqCap(_)=>Some(Scalar::Irq),Type::Future(..)=>Some(Scalar::Int),Type::Chan(..)=>Some(Scalar::Int),Type::Enum(_)=>Some(Scalar::Int),Type::I64x4|Type::F64x4=>Some(Scalar::Vector) }
}
fn compatible(a:Option<Scalar>,b:Option<Scalar>,f:&SirFunc)->Result<(),Diagnostic> {
    // Scalar logical Bool and Int are distinct; physical aggregate words are
    // checked separately, never by a blanket scalar compatibility exemption.
    if a.is_none() && b.is_some(){return Err(error(f,"missing expression type at a checked boundary"));}
    if let (Some(a),Some(b))=(a,b) {
        if a!=b && !matches!((a,b),(Scalar::Fat,Scalar::Str|Scalar::Slice|Scalar::Ref)|(Scalar::Str|Scalar::Slice|Scalar::Ref,Scalar::Fat)) {
            return Err(error(f,format!("scalar ABI class mismatch: {a:?} vs {b:?}")));
        }
    }
    Ok(())
}

#[inline]
fn leaf_type(e:&SirExpr,f:&SirFunc,p:&CompiledProgram,layouts:&crate::sir_layout::Layouts<'_>)->Result<Option<Option<Scalar>>,Diagnostic> {
    let ty=match e {
        SirExpr::Int(_)=>Some(Some(Scalar::Int)),
        SirExpr::Bool(_)=>Some(Some(Scalar::Bool)),
        SirExpr::FloatBits(_)=>Some(Some(Scalar::Float)),
        SirExpr::Var(s)=>{
            let local=f.locals.get(*s).ok_or_else(||error(f,format!("slot {s} out of range")))?;
            if local.qword_count==0 {return Err(error(f,format!("use of retired local storage `{}` (slot {s})",local.name)));}
            Some(scalar_type(&local.ty))
        },
        SirExpr::StrId(i)=> {
            if *i>=p.strings.len() { return Err(error(f,"invalid string pool index")); }
            Some(Some(Scalar::Str))
        }
        SirExpr::FieldLoad { base_slot,offset_slots }=> {
            let local=f.locals.get(*base_slot).ok_or_else(||error(f,"invalid field base slot"))?;
            if *offset_slots>=local.qword_count { return Err(error(f,"field offset outside aggregate storage")); }
            let ty=layouts.field(&local.ty,*offset_slots).ok_or_else(||error(f,"field offset is not a declared struct field"))?;
            Some(scalar_type(ty))
        }
        SirExpr::Await { future_slot } => {
            let local=f.locals.get(*future_slot).ok_or_else(||error(f,"invalid await future slot"))?;
            match &local.ty {
                Type::Future(inner, _)=>Some(scalar_type(inner)),
                _=>return Err(error(f,"await requires a linear Future value")),
            }
        }
        _=>None,
    };
    Ok(ty)
}
#[inline]
fn binary_type(op:BinOp,a:Option<Scalar>,b:Option<Scalar>,f:&SirFunc)->Result<Option<Scalar>,Diagnostic> {
    compatible(a,b,f)?;
    if matches!(op,BinOp::And|BinOp::Or) { compatible(a,Some(Scalar::Bool),f)?; }
    else if !matches!((op,a),(BinOp::Eq|BinOp::Ne,Some(Scalar::Bool))) {compatible(a,Some(Scalar::Int),f)?;}
    Ok(Some(if matches!(op,BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge|BinOp::And|BinOp::Or) { Scalar::Bool } else { Scalar::Int }))
}

/// Work limits also protect downstream recursive consumers. This verifier is
/// iterative, but accepting unbounded depth for today's emitters would be unsafe.
#[derive(Debug,Clone,Copy)]
pub struct VerificationLimits { pub max_nodes:usize, pub max_depth:usize }
impl Default for VerificationLimits {
    fn default()->Self { Self { max_nodes:1_000_000,max_depth:256 } }
}
#[derive(Debug,Default,Clone,Copy)]
pub struct VerificationStats {
    pub functions:usize,
    pub expressions:usize,
    pub statements:usize,
    pub cfg_terms:usize,
    pub signature_lookups:usize,
    /// Exact fused operations found by the mandatory traversal of this revision.
    pub exact_fma_operations:usize,
    pub max_pending:usize,
    /// Independently checked closed scalar integer-range fragment. These are
    /// coverage counts, not a claim about aggregate/indirect range obligations.
    pub scalar_range_functions:usize,
    pub uncovered_range_functions:usize,
}
enum Task<'a> {
    Expr(&'a SirExpr,usize),
    Finish(&'a SirExpr,usize),
    Stmt(&'a SirStmt,usize,usize), // loops, nesting depth
    Term(&'a SirCfgTerm,usize,usize), // block count, nesting depth
    Expect(Option<Scalar>),
}
fn push_expr<'a>(tasks:&mut Vec<Task<'a>>,e:&'a SirExpr,expected:Option<Scalar>,depth:usize) {
    tasks.push(Task::Expect(expected)); tasks.push(Task::Expr(e,depth));
}
fn push_stmts<'a>(tasks:&mut Vec<Task<'a>>,ss:&'a [SirStmt],loops:usize,depth:usize) {
    tasks.extend(ss.iter().rev().map(|s|Task::Stmt(s,loops,depth)));
}

pub fn verify_program(p:&CompiledProgram)->Result<(),Diagnostic> {
    verify_program_with_limits(p,VerificationLimits::default()).map(|_|())
}
pub fn verify_program_with_stats(p:&CompiledProgram)->Result<VerificationStats,Diagnostic> {
    verify_program_with_limits(p,VerificationLimits::default())
}
thread_local! {
    static STRUCTURAL_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
/// Measurement hook (P2 S1): number of structural verification passes started
/// on the calling thread. Read-only observation; no verification behaviour
/// depends on it.
#[doc(hidden)]
pub fn structural_pass_count()->usize { STRUCTURAL_PASSES.with(|c|c.get()) }
pub fn verify_program_with_limits(p:&CompiledProgram,limits:VerificationLimits)->Result<VerificationStats,Diagnostic> {
    verify_structural(p,limits,&mut Vec::new())
}
/// Same structural pass as [`verify_program_with_limits`], additionally reporting
/// every resolved user call edge `(caller, callee)` it visits (P2 S2). The edges
/// are read off the single existing pass; no second traversal is made.
pub(crate) fn verify_structural<'a>(p:&'a CompiledProgram,limits:VerificationLimits,edges:&mut Vec<(&'a str,&'a str)>)->Result<VerificationStats,Diagnostic> {
    STRUCTURAL_PASSES.with(|c|c.set(c.get()+1));
    // Reject wide externally supplied directories before allocating metadata.
    if p.funcs.len()>limits.max_nodes {
        return Err(budget_error(&p.funcs[0],BudgetErrorKind::AstNodes,"verification function-count limit exceeded"));
    }
    vb::set_pass("layout");
    let layouts=crate::sir_layout::validate(p,limits)?;
    // One program directory, not a linear name search per call/type query.
    vb::set_pass("directory");
    let mut funcs=HashMap::with_capacity(p.funcs.len());
    for f in &p.funcs {
        vb::charge_node(f.span)?;
        if funcs.insert(f.name.as_str(),f).is_some() { return Err(error(f,"duplicate function symbol")); }
    }
    let mut stats=VerificationStats::default();
    let mut tasks=Vec::new();
    let mut types:Vec<Option<Scalar>>=Vec::new();
    let mut params=Vec::new();
    let mut remaining=limits.max_nodes;
    vb::set_pass("structural");
    // Run the whole-program confinement receipt once when a scoped operation
    // appears. Reserved metadata already triggered it in layout preflight,
    // but operation-only SIR (no reserved type anywhere) must not bypass it.
    let mut scoped_confinement_checked=false;
    let mut has_parallel=false;
    for f in &p.funcs {
        vb::set_pass("structural");
        vb::charge_node(f.span)?;
        stats.functions+=1;
        if f.locals.len()>limits.max_nodes { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification local-count limit exceeded")); }
        vb::charge_work(f.locals.len(),f.span)?;
        let words=f.locals.iter().try_fold(0usize,|n,l|n.checked_add(l.qword_count.max(1)));
        if words.and_then(|n|n.checked_mul(8)).map_or(true,|n|n>(i32::MAX as usize)-4096) {
            return Err(error(f,"frame storage exceeds signed 32-bit displacement limit"));
        }
        let slot=|s:usize| if s<f.locals.len() { Ok(()) } else { Err(error(f,format!("slot {s} out of range"))) };
        params.clear(); params.resize(f.locals.len(),false);
        vb::charge_work(f.params.len(),f.span)?;
        for (_,ty,s) in &f.params {
            slot(*s)?;
            if params[*s] { return Err(error(f,"duplicate parameter slot")); }
            params[*s]=true;
            if f.locals[*s].ty!=*ty { return Err(error(f,"parameter/local type mismatch")); }
        }
        tasks.clear(); types.clear();
        if f.body.len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification work limit exceeded")); }
        push_stmts(&mut tasks,&f.body,0,0);
        while let Some(task)=tasks.pop() {
            stats.max_pending=stats.max_pending.max(tasks.len()+1);
            // Limit pending work as well as visits before allocating a wide node.
            if tasks.len()>limits.max_nodes.saturating_mul(3) { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification pending-work limit exceeded")); }
            match task {
                Task::Expect(expected)=> {
                    vb::charge_work(1,f.span)?;
                    let actual=types.pop().ok_or_else(||error(f,"verifier type stack underflow"))?;
                    compatible(actual,expected,f)?;
                }
                Task::Expr(e,depth)=> {
                    if depth>limits.max_depth || remaining==0 { return Err(budget_error(f,BudgetErrorKind::NestingDepth,"verification depth/work limit exceeded")); }
                    vb::charge_node(f.span)?;
                    remaining-=1; stats.expressions+=1;
                    // Leaf nodes need no postorder continuation or child iterator.
                    // This is the hot path for variable-heavy straight-line code.
                    if let Some(ty)=leaf_type(e,f,p,&layouts)? { types.push(ty);continue; }
                    // A local fast path for the common two-leaf scalar tree.
                    // Both leaves still receive slot/pool/type/depth/work checks;
                    // only the scheduler continuations are eliminated.
                    if let SirExpr::Binary { op,lhs,rhs,.. }=e {
                        if let (Some(a),Some(b))=(leaf_type(lhs,f,p,&layouts)?,leaf_type(rhs,f,p,&layouts)?) {
                            if remaining<2 || depth>=limits.max_depth { return Err(budget_error(f,BudgetErrorKind::NestingDepth,"verification depth/work limit exceeded")); }
                            vb::charge_nodes(2,f.span)?;vb::charge_work(2,f.span)?;
                            remaining-=2;stats.expressions+=2;
                            types.push(binary_type(*op,a,b,f)?);
                            continue;
                        }
                    }
                    let children=expr_children(e);
                    let n=children.len();
                    if n>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification child-count limit exceeded")); }
                    match e {
                        SirExpr::Var(s)=>slot(*s)?,
                        SirExpr::StrId(i) if *i>=p.strings.len()=>return Err(error(f,"invalid string pool index")),
                        SirExpr::RuntimeDivMagic { mul_slot,shift_slot,.. }=> {
                            slot(*mul_slot)?;slot(*shift_slot)?;
                            compatible(scalar_type(&f.locals[*mul_slot].ty),Some(Scalar::Int),f)?;
                            compatible(scalar_type(&f.locals[*shift_slot].ty),Some(Scalar::Int),f)?;
                        }
                        SirExpr::ArrayLit { slot:s,elems }=> {
                            slot(*s)?;
                            if !matches!(&f.locals[*s].ty,Type::Array(_,n) if *n==elems.len()) { return Err(error(f,"array literal storage/length mismatch")); }
                        }
                        SirExpr::ArrayRepeat { slot:s,len,.. }=> {
                            slot(*s)?;
                            if !matches!(&f.locals[*s].ty,Type::Array(_,n) if n==len) { return Err(error(f,"array repeat storage/length mismatch")); }
                        }
                        SirExpr::StructLit { slot:s,fields }=> {
                            slot(*s)?;
                            if fields.len()>f.locals[*s].qword_count { return Err(error(f,"struct literal exceeds storage")); }
                        }
                        SirExpr::FieldLoad { base_slot,offset_slots }=> {
                            slot(*base_slot)?;
                            if *offset_slots>=f.locals[*base_slot].qword_count { return Err(error(f,"field offset outside aggregate storage")); }
                        }
                        SirExpr::Index { base_slot,elem_size,.. }=> {
                            slot(*base_slot)?;
                            let Type::Array(elem,_)=&f.locals[*base_slot].ty else{return Err(error(f,"invalid array load storage"));};
                            if !matches!(elem_size,1|2|4|8)||layouts.bytes(elem)?!=*elem_size {return Err(error(f,"array load descriptor disagrees with element layout"));}
                        }
                        SirExpr::SafeGetOr { base_slot,len,.. }=> {
                            slot(*base_slot)?;
                            if !matches!(&f.locals[*base_slot].ty,Type::Array(_,n) if n==len) { return Err(error(f,"safe array load length mismatch")); }
                        }
                        SirExpr::Lea { scale,.. } if !matches!(scale,1|2|4|8)=>return Err(error(f,"invalid LEA scale")),
                        SirExpr::Call { func_name,args }=> {
                            stats.signature_lookups+=1;
                            edges.push((f.name.as_str(),func_name.as_str()));
                            let callee=funcs.get(func_name.as_str()).ok_or_else(||error(f,format!("unknown callee `{func_name}`")))?;
                            if args.len()!=callee.params.len() { return Err(error(f,format!("ABI arity mismatch calling `{func_name}`"))); }
                        }
                        SirExpr::StdCall { func,args }=> {
                            if !func.sir_arity().accepts(args.len()) { return Err(error(f,format!("{func:?}: invalid lowered intrinsic arity {}",args.len()))); }
                            // The execute form, the bounded owner form and
                            // participant word operations are admissible
                            // only behind the whole-program confinement
                            // receipt: worker binding, owner site arity,
                            // operand and statement-context rules are
                            // rechecked on this exact snapshot. Argument
                            // types and result shapes (including the
                            // owner's status slice) are checked
                            // independently below by intrinsic_type and
                            // again by the dedicated SIR type pass; the
                            // linear owner discipline is established by the
                            // definite-initialization and resource-lifetime
                            // dataflow that follows on the same program.
                            if matches!(func,StdFn::ScopedExecute {..}|StdFn::ScopedRun {..}|StdFn::ScopedWordCreate|StdFn::ScopedWordDrop|
                                StdFn::ScopedWordLoad|StdFn::ScopedWordStore|StdFn::ScopedWordCas|StdFn::ScopedWordWait|StdFn::ScopedWordWake) {
                                if !scoped_confinement_checked {
                                    scoped_confinement_checked=true;
                                    vb::set_pass("scope_confinement");
                                    crate::sir_scope_confinement::verify(p,limits)?;
                                    vb::set_pass("structural");
                                }
                            }
                            if matches!(func,StdFn::Print|StdFn::Println|StdFn::Eprintln) {
                                for pair in args.chunks_exact(2) {
                                    if !matches!(pair[0],SirExpr::Int(0..=3)) { return Err(error(f,"invalid print type tag")); }
                                }
                            }
                            match func {
                                StdFn::SliceGet { elem_size,bits,is_f32,.. }=> {
                                    if !matches!(elem_size,1|2|4|8) || (*is_f32 && *elem_size!=4) || (!*is_f32 && (*bits==0 || u16::from(*bits)>u16::from(*elem_size)*8)) { return Err(error(f,"invalid typed slice load descriptor")); }
                                }
                                StdFn::SliceSet { elem_size,is_f32 }=>if !matches!(elem_size,1|2|4|8) || (*is_f32 && *elem_size!=4) { return Err(error(f,"invalid typed slice store descriptor")); },
                                StdFn::SliceSum { elem_size,bits,.. }=>if !matches!(elem_size,1|2|4|8) || *bits==0 || u16::from(*bits)>u16::from(*elem_size)*8 { return Err(error(f,"invalid typed slice sum descriptor")); },
                                StdFn::SliceSubslice { elem_size }=>if !matches!(elem_size,1|2|4|8) { return Err(error(f,"invalid subslice descriptor")); },
                                _=>{}
                            }
                        }
                        // Rotl/Rotr/Min/Max are lowered to dedicated nodes, not StdCall; the same int64-only gate applies.
                        SirExpr::Rotl(a,b)|SirExpr::Rotr(a,b)|SirExpr::Min(a,b)|SirExpr::Max(a,b)
                            if reads_bitint(a,f)||reads_bitint(b,f) => {
                            return Err(error(f,"scalar node: BitInt operand is unsupported in the scalar group (int64-only ABI); convert with @int_cast(int, x)"));
                        }
                        SirExpr::Fma {..}=>stats.exact_fma_operations+=1,
                        SirExpr::ParReduce { iter_slot,.. }=>{
                            has_parallel=true;
                            slot(*iter_slot)?;
                            if !f.locals[*iter_slot].ty.is_int(){return Err(error(f,"reduction iterator requires integer storage, not a nominal tag"));}
                        },
                        _=>{}
                    }
                    tasks.push(Task::Finish(e,n));
                    for c in children.rev() { tasks.push(Task::Expr(c,depth+1)); }
                }
                Task::Finish(e,n)=> {
                    vb::charge_work(1,f.span)?;
                    let start=types.len().checked_sub(n).ok_or_else(||error(f,"verifier child type stack underflow"))?;
                    let c=&types[start..];
                    use SirExpr::*;
                    let result=match e {
                        Int(_)=>Some(Scalar::Int),Bool(_)=>Some(Scalar::Bool),FloatBits(_)=>Some(Scalar::Float),StrId(_)=>Some(Scalar::Str),
                        Var(s)=>scalar_type(&f.locals[*s].ty),
                        Await { future_slot } => match &f.locals[*future_slot].ty {
                            Type::Future(inner, _) => scalar_type(inner),
                            _ => None,
                        },
                        Unary { op,.. }=> {
                            compatible(c[0],Some(if *op==UnaryOp::Not { Scalar::Bool } else { Scalar::Int }),f)?;
                            if *op==UnaryOp::Not { Some(Scalar::Bool) } else { c[0] }
                        }
                        Binary { op,.. }=> {
                            binary_type(*op,c[0],c[1],f)?
                        }
                        FloatBin { op,.. }=>{
                            for ty in c {compatible(*ty,Some(Scalar::Float),f)?;}
                            if !matches!(op,BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::Div|BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge) {return Err(error(f,"unsupported float binary operator"));}
                            Some(if matches!(op,BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge) {Scalar::Bool}else{Scalar::Float})
                        },
                        Select { .. }=> { compatible(c[0],Some(Scalar::Bool),f)?;compatible(c[1],c[2],f)?;c[1] }
                        Call { func_name,.. }=> {
                            stats.signature_lookups+=1;
                            let callee=funcs[func_name.as_str()];
                            for (actual,(_,ty,_)) in c.iter().zip(&callee.params) { compatible(*actual,scalar_type(ty),f)?; }
                            scalar_type(&callee.ret_ty)
                        }
                        Fma {..}=>{for ty in c{compatible(*ty,Some(Scalar::Float),f)?;}Some(Scalar::Float)},
                        Popcnt(_)|Tzcnt(_)|Lzcnt(_)|Bswap(_)|Rotl(..)|Rotr(..)|Abs(_)|Min(..)|Max(..)|Clamp(..)|AndNot(..)|Blsr(_)|Blsi(_)|Lea {..}|ClosedFormLinearSum {..}|ClosedFormSquareSum {..}|ClosedFormXorZeroToN {..}|RuntimeDivMagic {..}=>{
                            for ty in c{compatible(*ty,Some(Scalar::Int),f)?;}Some(Scalar::Int)
                        },
                        Index {base_slot,..}|SafeGetOr {base_slot,..}=>{
                            compatible(c[0],Some(Scalar::Int),f)?;
                            let Type::Array(elem,_)=&f.locals[*base_slot].ty else{return Err(error(f,"indexed value is not an array"));};
                            if c.len()==2 {compatible(c[1],scalar_type(elem),f)?;}
                            scalar_type(elem)
                        },
                        ArrayLit {slot,elems}=>{
                            let Type::Array(elem,_)=&f.locals[*slot].ty else{return Err(error(f,"array literal type mismatch"));};
                            for ty in &c[..elems.len()]{compatible(*ty,scalar_type(elem),f)?;}
                            Some(Scalar::Array)
                        },
                        ArrayRepeat {slot,..}=>{
                            let Type::Array(elem,_)=&f.locals[*slot].ty else{return Err(error(f,"array repeat type mismatch"));};
                            compatible(c[0],scalar_type(elem),f)?;Some(Scalar::Array)
                        },
                        StructLit {slot,fields}=>{
                            for (i,ty) in c.iter().enumerate() {
                                let field=layouts.field(&f.locals[*slot].ty,i).ok_or_else(||error(f,"unknown struct literal field type"))?;
                                compatible(*ty,scalar_type(field),f)?;
                            }
                            if layouts.field(&f.locals[*slot].ty,fields.len()).is_some(){return Err(error(f,"incomplete struct literal"));}
                            Some(Scalar::Struct)
                        },
                        ParReduce {..}=>{compatible(c[0],Some(Scalar::Int),f)?;compatible(c[1],Some(Scalar::Int),f)?;compatible(c[2],c[3],f)?;c[2]},
                        StdCall {func,args}=>intrinsic_type(*func,args,c,f)?,
                        FieldLoad {base_slot,offset_slots}=>layouts.field(&f.locals[*base_slot].ty,*offset_slots).and_then(scalar_type),
                    };
                    types.truncate(start); types.push(result);
                }
                Task::Stmt(s,loops,depth)=> {
                    if depth>limits.max_depth || remaining==0 { return Err(budget_error(f,BudgetErrorKind::NestingDepth,"verification depth/work limit exceeded")); }
                    vb::charge_node(f.span)?;
                    remaining-=1;stats.statements+=1;
                    match s {
                        SirStmt::Let { slot:s,init }|SirStmt::Assign { slot:s,val:init }=> { slot(*s)?;push_expr(&mut tasks,init,scalar_type(&f.locals[*s].ty),depth+1); }
                        SirStmt::Expr(e)=>push_expr(&mut tasks,e,None,depth+1),
                        SirStmt::Return(e)=> {
                            if e.is_some()==matches!(f.ret_ty,Type::Void) { return Err(error(f,"return value presence disagrees with ABI return type")); }
                            if let Some(e)=e { push_expr(&mut tasks,e,scalar_type(&f.ret_ty),depth+1); }
                        }
                        SirStmt::IndexAssign { base_slot,idx,val }=> {
                            slot(*base_slot)?;
                            let Type::Array(elem,_)=&f.locals[*base_slot].ty else{return Err(error(f,"store to non-array storage"));};
                            push_expr(&mut tasks,val,scalar_type(elem),depth+1);push_expr(&mut tasks,idx,Some(Scalar::Int),depth+1);
                        }
                        SirStmt::FieldAssign { base_slot,offset_slots,val }=> {
                            slot(*base_slot)?;
                            if *offset_slots>=f.locals[*base_slot].qword_count { return Err(error(f,"field write outside storage")); }
                            push_expr(&mut tasks,val,None,depth+1);
                        }
                        SirStmt::If { cond,then_body,else_body }=> {
                            if then_body.len().saturating_add(else_body.len())>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification branch-count limit exceeded")); }
                            push_stmts(&mut tasks,else_body,loops,depth+1);push_stmts(&mut tasks,then_body,loops,depth+1);
                            push_expr(&mut tasks,cond,Some(Scalar::Bool),depth+1);
                        }
                        SirStmt::While { cond,body }=> {
                            if body.len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification body-count limit exceeded")); }
                            push_stmts(&mut tasks,body,loops+1,depth+1);push_expr(&mut tasks,cond,Some(Scalar::Bool),depth+1);
                        }
                        SirStmt::ForRange { iter_slot,start,end,body,is_parallel }=> {
                            has_parallel |= *is_parallel;
                            slot(*iter_slot)?;
                            if !f.locals[*iter_slot].ty.is_int(){return Err(error(f,"range iterator requires integer storage, not a nominal tag"));}
                            if body.len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification body-count limit exceeded")); }
                            compatible(scalar_type(&f.locals[*iter_slot].ty),Some(Scalar::Int),f)?;
                            push_stmts(&mut tasks,body,loops+1,depth+1);push_expr(&mut tasks,end,Some(Scalar::Int),depth+1);push_expr(&mut tasks,start,Some(Scalar::Int),depth+1);
                        }
                        SirStmt::Switch { scrut,cases,default_body }=> {
                            let mut labels=HashSet::new();
                            let mut count=default_body.len();
                            for (vs,b) in cases {
                                count=count.saturating_add(b.len()).saturating_add(vs.len());
                                if count>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification switch-count limit exceeded")); }
                                for v in vs { if !labels.insert(*v) { return Err(error(f,"duplicate switch case")); } }
                                push_stmts(&mut tasks,b,loops,depth+1);
                            }
                            push_stmts(&mut tasks,default_body,loops,depth+1);push_expr(&mut tasks,scrut,None,depth+1);
                        }
                        SirStmt::Break|SirStmt::Continue if loops==0=>return Err(error(f,"loop control outside loop")),
                        SirStmt::Break|SirStmt::Continue=>{}
                        SirStmt::TailCallSelf { args }=> {
                            if args.len()!=f.params.len() { return Err(error(f,"tail-call arity mismatch")); }
                            for (a,(_,ty,_)) in args.iter().zip(&f.params) { push_expr(&mut tasks,a,scalar_type(ty),depth+1); }
                        }
                        SirStmt::Prefetch { base_slot,idx }=> { slot(*base_slot)?;push_expr(&mut tasks,idx,None,depth+1); }
                        SirStmt::SimdVecLoop { dst_slot,src_a,src_b,kind,.. }=> {
                            if matches!(kind,VecLoopKind::FmaF64){stats.exact_fma_operations+=1;}
                            slot(*dst_slot)?;slot(*src_a)?;if let Some(b)=src_b { slot(*b)?; }
                            if let Some(s)=kind.dyn_len_slot() { slot(s)?; }
                        }
                        SirStmt::CfgGraph { entry,blocks }=> {
                            if blocks.len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification CFG-count limit exceeded")); }
                            if *entry>=blocks.len() { return Err(error(f,"missing CFG entry")); }
                            let count=blocks.iter().try_fold(blocks.len(),|n,b|n.checked_add(b.stmts.len()));
                            if count.map_or(true,|n|n>remaining) { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification CFG body-count limit exceeded")); }
                            for (i,b) in blocks.iter().enumerate() {
                                if b.id!=i { return Err(error(f,"CFG block IDs must match dense storage indices")); }
                                if b.stmts.len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"verification CFG body-count limit exceeded")); }
                                tasks.push(Task::Term(&b.term,blocks.len(),depth+1));
                                push_stmts(&mut tasks,&b.stmts,loops,depth+1);
                            }
                        }
                    }
                }
                Task::Term(term,count,depth)=> {
                    if remaining==0 || depth>limits.max_depth { return Err(budget_error(f,BudgetErrorKind::NestingDepth,"verification CFG work/depth limit exceeded")); }
                    vb::charge_node(f.span)?;
                    remaining-=1;stats.cfg_terms+=1;
                    let target=|b:usize| if b<count { Ok(()) } else { Err(error(f,"dangling CFG edge")) };
                    match term {
                        SirCfgTerm::Jump(b)=>target(*b)?,
                        SirCfgTerm::Branch { cond,then_bb,else_bb }=> { target(*then_bb)?;target(*else_bb)?;push_expr(&mut tasks,cond,Some(Scalar::Bool),depth+1); }
                        SirCfgTerm::Return(e)=> {
                            if e.is_some()==matches!(f.ret_ty,Type::Void) { return Err(error(f,"CFG return value presence disagrees with ABI return type")); }
                            if let Some(e)=e { push_expr(&mut tasks,e,scalar_type(&f.ret_ty),depth+1); }
                        }
                        SirCfgTerm::ExitCfg=>{}
                    }
                }
            }
        }
        if !types.is_empty() { return Err(error(f,"verifier type stack not empty at function boundary")); }
        vb::set_pass("types");
        crate::sir_types::verify(f,&funcs,&layouts)?;
        vb::set_pass("async_safety");
        crate::async_safety::verify_async_safety_fn(f)?;
    }
    // Effects inspect bodies from this exact program only, after all callees
    // have passed structural/logical validation. Never trust is_pure metadata.
    vb::set_pass("effects");
    let effects=if stats.signature_lookups==0 {
        // The exhaustive structural traversal proved there is no user-call
        // expression to consume a summary. Tail-self edges use ownership rules.
        crate::sir_effects::Summaries::default()
    }else{crate::sir_effects::analyze(p,limits.max_nodes)?};
    if has_parallel {
        vb::set_pass("parallel_purity");
        crate::sir_effects::verify_parallel_purity(p,limits.max_nodes)?;
    }
    vb::set_pass("initialization");
    for f in &p.funcs {crate::sir_init::verify(f,&funcs,&effects,&layouts,&p.strings)?;}
    vb::set_pass("regions");
    crate::sir_regions::verify(p,&layouts)?;
    vb::set_pass("ranges");
    let ranges=crate::sir_ranges::verify(p,&funcs)?;
    stats.scalar_range_functions=ranges.checked;
    stats.uncovered_range_functions=ranges.uncovered;
    Ok(stats)
}

/// Budgeted compatibility entry point for callers which only need validation.
pub fn verify_program_with_budget(
    p:&CompiledProgram,
    budget:&crate::input_budgets::InvocationBudget,
)->Result<(),Diagnostic> {
    verify_program_with_stats_with_budget(p,budget).map(|_|())
}

/// Budgeted counterpart of `verify_program_with_stats`.
///
/// The complete verifier invocation shares one sticky `InvocationBudget`.
/// Legacy entry points do not install the accounting guard and retain their
/// original behavior.  Arc publication is deliberately outside this function;
/// its payload accounting is a separate revision-layer residual.
pub fn verify_program_with_stats_with_budget(
    p:&CompiledProgram,
    budget:&crate::input_budgets::InvocationBudget,
)->Result<VerificationStats,Diagnostic> {
    verify_program_with_limits_and_budget(p,VerificationLimits::default(),budget)
}

/// Run the single structural pass under the caller's budget and collect its
/// resolved call edges. Resource failures are checked before returning any
/// verifier result so a poisoned budget cannot be hidden by a semantic error.
pub(crate) fn verify_structural_with_budget<'a>(
    p:&'a CompiledProgram,
    limits:VerificationLimits,
    budget:&crate::input_budgets::InvocationBudget,
    edges:&mut Vec<(&'a str,&'a str)>,
)->Result<VerificationStats,Diagnostic> {
    let span=p.funcs.first().map(|f|f.span).unwrap_or_default();
    if let Err(error)=budget.ensure_ok() {
        return Err(budget.resource_diagnostic(span,&error));
    }
    let _guard=vb::Guard::new(budget);
    vb::set_pass("verifier");
    let result=verify_structural(p,limits,edges);
    if let Err(error)=budget.ensure_ok() {
        return Err(budget.resource_diagnostic(span,&error));
    }
    result
}

/// Budgeted counterpart of `verify_program_with_limits` with explicit legacy
/// verification limits. Resource failures are checked before returning any
/// verifier result so a poisoned budget cannot be hidden by a semantic error.
pub fn verify_program_with_limits_and_budget(
    p:&CompiledProgram,
    limits:VerificationLimits,
    budget:&crate::input_budgets::InvocationBudget,
)->Result<VerificationStats,Diagnostic> {
    verify_structural_with_budget(p,limits,budget,&mut Vec::new())
}

/// Conservative cross-target contract; unsupported expressions and statements
/// are rejected before either partial backend runs.
pub fn verify_target(p:&CompiledProgram,target:TargetOs)->Result<(),Diagnostic> {
    if matches!(target,TargetOs::LinuxX86_64|TargetOs::WindowsX86_64|TargetOs::BareMetalX86_64) {
        crate::sir_physical_abi::validate(p)?;
        return verify_x86_intrinsics(p,target,None);
    }
    fn page_subset_type(t:&Type)->bool {
        match t {
            Type::Int(_) | Type::Bool | Type::Void | Type::MappedPages => true,
            Type::Enum(name) if name == "PageAccess" => true,
            Type::Slice { elem, mutable: true } => matches!(elem.as_ref(), Type::Int(_)),
            Type::Array(elem, len) => *len <= 128 && matches!(elem.as_ref(), Type::Int(_)),
            Type::Struct(name) | Type::Sret(name) => name == "PageUnmapResult",
            _ => false,
        }
    }
    fn unsupported(f:&SirFunc,t:TargetOs,what:&str)->Diagnostic {
        Diagnostic::error("E0902",format!("{t:?}: unsupported {what} in `{}`",f.name),f.span,"backend capability is not implemented")
            .with_fix("use linux-x86_64/windows-x86_64 or rewrite using the documented scalar cross-target subset")
    }
    // Emit user-declared functions as before (including externally inspected
    // helper symbols), but ignore unreachable generated std catalog bodies.
    // Reachable generated helpers remain subject to the same fail-closed gate.
    let emitted=crate::whole_prog::backend_emit_functions(&p.funcs);
    // Iterative even for direct callers that have not yet run structural checks.
    for f in p.funcs.iter().filter(|f|emitted.contains(&f.name)) {
        let frame_words:usize=f.locals.iter().fold(0usize,|sum,local|sum.saturating_add(local.qword_count.max(1)));
        let abi_words:usize=f.params.iter().fold(0usize,|sum,(_,ty,_)|sum.saturating_add(if matches!(ty,Type::Slice {..}) {2} else {1}));
        if target==TargetOs::LinuxRiscv64 && (f.locals.len()>240 || frame_words>250) { return Err(unsupported(f,target,"RV64 frame larger than immediate prologue range")); }
        if abi_words>8 || !matches!(&f.ret_ty,Type::Int(_)|Type::Bool|Type::Void) || f.locals.iter().any(|l|!page_subset_type(&l.ty)) || f.params.iter().any(|(_,ty,_)|!page_subset_type(ty)) { return Err(unsupported(f,target,"page-mapping ABI type or parameter count")); }
        let mut remaining=VerificationLimits::default().max_nodes;
        if f.body.len()>remaining { return Err(unsupported(f,target,"function body width")); }
        let mut tasks=Vec::new();push_stmts(&mut tasks,&f.body,0,0);
        while let Some(task)=tasks.pop() {
            if remaining==0 { return Err(unsupported(f,target,"capability work limit")); } remaining-=1;
            match task {
                Task::Expr(e,depth)=> {
                    if depth>256 { return Err(unsupported(f,target,"expression depth")); }
                    use SirExpr::*;
                    let page_sir_supported=match e {
                        ArrayLit { slot, .. }|ArrayRepeat { slot, .. }=>f.locals.get(*slot).is_some_and(|local|matches!(&local.ty,Type::Array(..))),
                        StructLit { slot, fields }=>fields.len()==3 && f.locals.get(*slot).is_some_and(|local|matches!(&local.ty,Type::Struct(name) if name=="PageUnmapResult")),
                        FieldLoad { base_slot, offset_slots }=>*offset_slots<3 && f.locals.get(*base_slot).is_some_and(|local|matches!(&local.ty,Type::Struct(name) if name=="PageUnmapResult")),
                        StdCall { func,args }=>match func {
                            StdFn::Exit=>args.len()==1,
                            StdFn::MulHi64|StdFn::UMulHi64=>args.len()==2,
                            StdFn::MapPages=>args.len()==2,
                            StdFn::ProtectPages=>args.len()==3,
                            StdFn::UnmapPages=>args.len()==2,
                            StdFn::MappedLen=>args.len()==1,
                            StdFn::MappedRead=>args.len()==2,
                            StdFn::MappedWrite=>args.len()==3,
                            StdFn::DropEmptyMappedPages=>args.len()==1,
                            StdFn::SliceFromArray=>args.len()==2,
                            StdFn::SliceGet { elem_size:8,signed:true,bits:64,is_f32:false }=>args.len()==2,
                            StdFn::SliceSet { elem_size:8,is_f32:false }=>args.len()==3,
                            StdFn::DivOr | StdFn::ModOr=>args.len()==3,
                            StdFn::SretBorrow=>args.len()==1 && matches!(args.first(),Some(Var(slot)) if f.locals.get(*slot).is_some_and(|local|matches!(&local.ty,Type::Struct(name) if name=="PageUnmapResult"))),
                            StdFn::SretStore { field }=>*field<3 && args.len()==2 && matches!(args.first(),Some(Var(slot)) if f.locals.get(*slot).is_some_and(|local|matches!(&local.ty,Type::Sret(name) if name=="PageUnmapResult"))),
                            _=>false,
                        },
                        _=>false,
                    };
                    let supported=match e {
                        Int(_)|Bool(_)|Var(_)|Unary { .. }|Binary { .. }|Call { .. }=>true,
                        AndNot(_,_)=>target==TargetOs::LinuxAarch64,
                        // LEA is emitted as shift + ADD for scales 1/2/4/8 on AArch64
                        // (codegen_aarch64.rs) and RISC-V (codegen_riscv64.rs SirExpr::Lea).
                        // Other scales stay rejected.
                        Lea { scale,.. }=>matches!(target,TargetOs::LinuxAarch64|TargetOs::LinuxRiscv64) && matches!(scale,1|2|4|8),
                        Select { .. }=>true,
                        _=>page_sir_supported,
                    };
                    if let SirExpr::StdCall {func,..}=e {
                        if func.group_schema().is_some_and(|g|!g.cross_target) {
                            return Err(Diagnostic::error("E0902",format!("{target:?}: {func:?} is not implemented (group member) in `{}`",f.name),f.span,"unsupported backend operation")
                                .with_fix("use linux-x86_64 for this intrinsic, or rewrite with the cross-target scalar and fixed-array subset"));
                        }
                    }
                    if !supported { return Err(unsupported(f,target,"SIR expression")); }
                    // Div/Rem/SafeDiv now have guarded lowering on both
                    // cross-target backends. Short-circuit booleans remain
                    // outside this conservative subset.
                    if matches!(e,Binary { op:BinOp::And|BinOp::Or,.. }) { return Err(unsupported(f,target,"short-circuit boolean operation")); }
                    if expr_children(e).len()>remaining { return Err(unsupported(f,target,"expression width")); }
                    for c in expr_children(e) { tasks.push(Task::Expr(c,depth+1)); }
                }
                Task::Stmt(s,_,depth)=> {
                    if depth>256 { return Err(unsupported(f,target,"statement depth")); }
                    match s {
                        SirStmt::Let { init,.. }|SirStmt::Assign { val:init,.. }|SirStmt::Expr(init)=>tasks.push(Task::Expr(init,depth+1)),
                        SirStmt::FieldAssign { base_slot,offset_slots,val }=>{
                            if *offset_slots>=3 || !f.locals.get(*base_slot).is_some_and(|local|matches!(&local.ty,Type::Struct(name) if name=="PageUnmapResult")) { return Err(unsupported(f,target,"field write outside PageUnmapResult")); }
                            tasks.push(Task::Expr(val,depth+1));
                        },
                        SirStmt::Return(Some(e))=>tasks.push(Task::Expr(e,depth+1)),
                        SirStmt::Return(None)=>{},
                        SirStmt::If { cond,then_body,else_body }=> {
                            if then_body.len().saturating_add(else_body.len())>remaining { return Err(unsupported(f,target,"branch width")); }
                            push_stmts(&mut tasks,then_body,0,depth+1);push_stmts(&mut tasks,else_body,0,depth+1);tasks.push(Task::Expr(cond,depth+1));
                        }
                        SirStmt::TailCallSelf { args }=>for arg in args { tasks.push(Task::Expr(arg,depth+1)); },
                        SirStmt::CfgGraph { blocks,.. }=>{
                            if blocks.iter().fold(0usize,|sum,block|sum.saturating_add(block.stmts.len()))>remaining { return Err(unsupported(f,target,"CFG body width")); }
                            for block in blocks {
                                push_stmts(&mut tasks,&block.stmts,0,depth+1);
                                match &block.term {
                                    SirCfgTerm::Branch { cond,.. }|SirCfgTerm::Return(Some(cond))=>tasks.push(Task::Expr(cond,depth+1)),
                                    SirCfgTerm::Jump(_)|SirCfgTerm::Return(None)|SirCfgTerm::ExitCfg=>{},
                                }
                            }
                        }
                        _=>return Err(unsupported(f,target,"SIR statement outside the page-mapping scalar/ADT subset")),
                    }
                }
                _=>unreachable!("capability traversal never schedules type tasks"),
            }
        }
    }
    Ok(())
}

// A target receipt binds the architecture, not the caller-supplied CPU profile.
// Recheck this boundary on EVERY emit_verified call, including diagnostic mode.
pub(crate) fn verify_x86_cpu(_verified:&crate::verified::TargetVerifiedProgram<'_>,_cpu:&crate::cpu::CpuFeatures)->Result<(),Diagnostic> {
    // All exact scalar/vector FMA sites have integer-only software lowering.
    // Architecture capability checks still run when sealing each revision.
    Ok(())
}
fn verify_x86_intrinsics(p:&CompiledProgram,target:TargetOs,_cpu:Option<&crate::cpu::CpuFeatures>)->Result<(),Diagnostic> {
    let mut tasks=Vec::new();
    let mut remaining=VerificationLimits::default().max_nodes;
    for f in &p.funcs {
        let linux_os_file_api = matches!(f.name.as_str(),
            "__std_os_open_bytes" | "__std_os_open_dir_bytes" |
            "__std_os_read_some" | "__std_os_write_some" | "__std_os_write_all" |
            "__std_os_close" | "__std_os_seek" | "__std_os_truncate" |
            "__std_os_fstat_raw" | "__std_os_read_dir");
        if linux_os_file_api && target != TargetOs::LinuxX86_64 {
            return Err(Diagnostic::error("E0902",format!("{target:?}: std.os file-descriptor API is implemented only for Linux x86-64 (in `{}`)",f.name),f.span,"unsupported backend operation"));
        }
        if f.body.len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability work limit")); }
        push_stmts(&mut tasks,&f.body,0,0);
        while let Some(task)=tasks.pop() {
            if remaining==0 { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability work limit")); } remaining-=1;
            match task {
                Task::Expr(e,depth)=> {
                    if depth>256 { return Err(budget_error(f,BudgetErrorKind::NestingDepth,"target capability depth limit")); }
                    if let SirExpr::Call {func_name,args}=e {
                        let callee=p.funcs.iter().find(|f|f.name==*func_name).ok_or_else(||error(f,"unknown physical ABI callee"))?;
                        crate::sir_physical_abi::argument_forms(f,args,callee,p)?;
                    }
                    if let SirExpr::StdCall { func,.. }=e {
                        if func.group_schema().is_some_and(|g|!g.x86_native) {
                            return Err(Diagnostic::error("E0902",format!("{target:?}: runtime intrinsic {func:?} is not implemented (group member)"),f.span,"unsupported backend operation")
                                .with_fix("use constant arguments for comptime evaluation, or implement this operation with supported source functions"));
                        }
                    }
                    if let SirExpr::StdCall { func,.. }=e {
                        if !func.x86_runtime_supported() || (func.linux_only_host() && target!=TargetOs::LinuxX86_64)
                            // The fallible resize helper uses mmap/munmap on Linux;
                            // bare metal must not silently emit those syscalls.
                            || (*func==StdFn::TryResizeBuf && target==TargetOs::BareMetalX86_64)
                            || (target!=TargetOs::LinuxX86_64 && matches!(func,StdFn::SchedMmap|StdFn::SchedFork|StdFn::SchedWait|StdFn::SchedLoad|StdFn::SchedStore|StdFn::SchedWorkers)) {
                            return Err(Diagnostic::error("E0902",format!("{target:?}: runtime intrinsic {func:?} is not implemented"),f.span,"unsupported backend operation")
                                .with_fix("use constant arguments for comptime evaluation, or implement this operation with supported source functions"));
                        }
                    }
                    if expr_children(e).len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability expression width limit")); }
                    for c in expr_children(e) { tasks.push(Task::Expr(c,depth+1)); }
                }
                Task::Stmt(s,_,depth)=> {
                    if depth>256 { return Err(budget_error(f,BudgetErrorKind::NestingDepth,"target capability depth limit")); }
                    match s {
                        SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>{
                            if f.locals.get(*slot).is_some_and(|l|matches!(l.ty,Type::Array(..)|Type::Struct(_)))&&!crate::sir_physical_abi::address_form(init){return Err(error(f,"aggregate assignment has no checked backing-storage form"));}
                            tasks.push(Task::Expr(init,depth+1));
                        },
                        SirStmt::Expr(init)|SirStmt::FieldAssign { val:init,.. }=>tasks.push(Task::Expr(init,depth+1)),
                        SirStmt::IndexAssign { idx,val,.. }=> { tasks.push(Task::Expr(idx,depth+1));tasks.push(Task::Expr(val,depth+1)); }
                        SirStmt::If { cond,then_body,else_body }=> {
                            if then_body.len().saturating_add(else_body.len())>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability body width limit")); }
                            tasks.push(Task::Expr(cond,depth+1));push_stmts(&mut tasks,then_body,0,depth+1);push_stmts(&mut tasks,else_body,0,depth+1);
                        }
                        SirStmt::While { cond,body }=> {
                            if body.len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability body width limit")); }
                            tasks.push(Task::Expr(cond,depth+1));push_stmts(&mut tasks,body,0,depth+1);
                        }
                        SirStmt::ForRange { start,end,body,.. }=> {
                            if body.len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability body width limit")); }
                            tasks.push(Task::Expr(start,depth+1));tasks.push(Task::Expr(end,depth+1));push_stmts(&mut tasks,body,0,depth+1);
                        }
                        SirStmt::Switch { scrut,cases,default_body }=> {
                            let width=cases.iter().try_fold(default_body.len(),|n,(_,b)|n.checked_add(b.len()));
                            if width.map_or(true,|n|n>remaining) { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability switch width limit")); }
                            tasks.push(Task::Expr(scrut,depth+1));for (_,b) in cases { push_stmts(&mut tasks,b,0,depth+1); }push_stmts(&mut tasks,default_body,0,depth+1);
                        }
                        SirStmt::Return(e)=>if let Some(e)=e { tasks.push(Task::Expr(e,depth+1)); },
                        SirStmt::TailCallSelf { args }=> {
                            crate::sir_physical_abi::argument_forms(f,args,f,p)?;
                            if args.len()>remaining { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability call width limit")); }
                            for e in args { tasks.push(Task::Expr(e,depth+1)); }
                        }
                        SirStmt::Prefetch { idx,.. }=>tasks.push(Task::Expr(idx,depth+1)),
                        SirStmt::CfgGraph { blocks,.. }=> {
                            let width=blocks.iter().try_fold(blocks.len(),|n,b|n.checked_add(b.stmts.len()));
                            if width.map_or(true,|n|n>remaining) { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability CFG width limit")); }
                            for b in blocks { push_stmts(&mut tasks,&b.stmts,0,depth+1);tasks.push(Task::Term(&b.term,blocks.len(),depth+1)); }
                        }
                        SirStmt::SimdVecLoop {kind:VecLoopKind::DotI64|VecLoopKind::DotF64,..}=>return Err(Diagnostic::error("E0902",format!("{target:?}: SIMD dot reduction is not implemented"),f.span,"unsupported backend operation")),
                        SirStmt::Break|SirStmt::Continue|SirStmt::SimdVecLoop { .. }=>{}
                    }
                }
                Task::Term(t,_,depth)=>match t {
                    SirCfgTerm::Branch { cond,.. }|SirCfgTerm::Return(Some(cond))=>tasks.push(Task::Expr(cond,depth+1)),
                    _=>{}
                },
                Task::Expect(_)|Task::Finish(_,_)=>unreachable!(),
            }
            if tasks.len()>VerificationLimits::default().max_nodes { return Err(budget_error(f,BudgetErrorKind::AstNodes,"target capability pending-work limit")); }
        }
    }
    Ok(())
}

/// True when a narrow (`bits < 64`) `BitInt` local/param is read anywhere in `e`.
/// The int64 ABI of the scalar group cannot honour narrow width (P1 variant 1).
/// Variant 1 (fail-closed, int64-only ABI): any `BitInt` value (every width and
/// sign, including `u64`/`i64`) read by a width-sensitive scalar-group operation is
/// rejected. The legal path is `@int_cast(int, x)`, which the frontend lowers to a
/// normalization shape over the `BitInt` read (see `is_bitint_normalizer`).
fn reads_bitint(e:&SirExpr,f:&SirFunc)->bool {
    if is_bitint_normalizer(e,f) { return false; }
    if let SirExpr::Var(s)=e {
        if matches!(f.locals.get(*s).map(|l|&l.ty),Some(Type::BitInt{..})) { return true; }
    }
    expr_children(e).any(|c|reads_bitint(c,f))
}
/// True for the exact int-typed normalization of a direct `BitInt` local read:
/// `x & m` with `m >= -1`, or `(x << s) >> s` (arithmetic). Locals of narrow type
/// always hold in-range values (stores are masked), so the 64-bit result equals the
/// mathematical value of `x`. Any other shape over a `BitInt` is not normalized.
fn is_bitint_normalizer(e:&SirExpr,f:&SirFunc)->bool {
    let is_bitint_var=|x:&SirExpr|matches!(x,SirExpr::Var(s) if matches!(f.locals.get(*s).map(|l|&l.ty),Some(Type::BitInt{..})));
    match e {
        SirExpr::Binary{op:BinOp::BitAnd,lhs,rhs,..} => {
            matches!(rhs.as_ref(),SirExpr::Int(m) if *m>=-1) && is_bitint_var(lhs)
        }
        SirExpr::Binary{op:BinOp::Shr,lhs,rhs,..} => match (lhs.as_ref(),rhs.as_ref()) {
            (SirExpr::Binary{op:BinOp::Shl,lhs:inner,rhs:s1,..},SirExpr::Int(s2)) => {
                matches!(s1.as_ref(),SirExpr::Int(s1v) if s1v==s2 && (0..64).contains(s2)) && is_bitint_var(inner)
            }
            _ => false,
        },
        _ => false,
    }
}
fn intrinsic_type(func:StdFn,args:&[SirExpr],actual:&[Option<Scalar>],f:&SirFunc)->Result<Option<Scalar>,Diagnostic> {
    use crate::intrinsic_contracts::{ArgKind as A,ResultKind as R};
    use Scalar as S;
    let accepts=|expected:A,actual:Option<S>|->bool {
        let Some(actual)=actual else{return false;};
        match expected {
            A::Sret=>actual==S::Sret,A::Ref=>matches!(actual,S::Ref|S::Fat),A::Int=>actual==S::Int,A::Bool=>actual==S::Bool,A::Float=>actual==S::Float,A::Str=>matches!(actual,S::Str|S::Fat),
            A::Array=>actual==S::Array,A::Owned=>actual==S::Owned,A::Mapped=>actual==S::Mapped,A::ScopedWord=>actual==S::ScopedFutex,A::ScopedWordAccess=>matches!(actual,S::ScopedFutex|S::ScopedParticipant),A::PageAccess=>actual==S::PageAccess,A::PageAdvice=>actual==S::PageAdvice,A::Slice|A::ByteSlice {..}=>matches!(actual,S::Slice|S::Fat),
            A::Device=>actual==S::Device,A::Irq=>actual==S::Irq,A::Dma=>actual==S::Dma,A::Flight=>actual==S::Flight,A::Any=>true,
            A::ArrayOrSlice=>matches!(actual,S::Array|S::Slice|S::Fat),A::Word=>matches!(actual,S::Int|S::Bool|S::Float),
            A::FatPtr=>matches!(actual,S::Str|S::Slice|S::Ref|S::Fat),A::Hashable=>matches!(actual,S::Int|S::Str),
            A::Sized=>matches!(actual,S::Str|S::Slice|S::Array|S::Owned|S::Fat),
            A::NominalStruct=>actual==S::Struct,
            A::Scalar=>matches!(actual,S::Int|S::Bool|S::Float),
        }
    };
    if matches!(func,StdFn::Print|StdFn::Println|StdFn::Eprintln) {
        for (pair,types) in args.chunks_exact(2).zip(actual.chunks_exact(2)) {
            let expected=match pair[0] {SirExpr::Int(0)=>A::Int,SirExpr::Int(1)=>A::Str,SirExpr::Int(2)=>A::Bool,SirExpr::Int(3)=>A::Float,_=>return Err(error(f,"invalid print tag"))};
            if !accepts(expected,types[1]){return Err(error(f,"print tag disagrees with operand type"));}
        }
        return Ok(Some(S::Void));
    }
    // Scalar-group members use their explicit schema table (fail-closed: no
    // schema means the generic signature, which is exhaustive over StdFn).
    let signature=func.scalar_schema().map(|s|crate::intrinsic_contracts::Signature{arguments:s.operands,result:s.result})
        .or_else(||func.group_schema().map(|g|crate::intrinsic_contracts::Signature{arguments:g.operands,result:g.result}))
        .unwrap_or_else(||func.signature());
    // String/slice/array group (P1 slice 3): lane width must be a supported shape, and a
    // member that writes through its first operand needs a mutable slice local.
    if !func.slice_element_shape_ok() {
        return Err(error(f,format!("{func:?}: unsupported slice element width (int64 lanes only: 1/2/4/8 bytes, bits = 8*elem_size)")));
    }
    if let Some(g)=func.group_schema() {
        if g.writes_operand0 {
            if let Some(SirExpr::Var(slot))=args.first() {
                if matches!(f.locals.get(*slot).map(|l|&l.ty),Some(Type::Slice {mutable:false,..})) {
                    return Err(error(f,format!("{func:?}: write through an immutable slice")));
                }
            }
        }
    }
    // Variant 1 (fail-closed): the scalar group is int64-only. A narrow BitInt operand
    // would be computed on 64 bits and produce wrong results, so it is rejected here.
    if func.scalar_schema().is_some() && args.iter().any(|a|reads_bitint(a,f)) {
        return Err(error(f,format!("{func:?}: BitInt operand is unsupported in the scalar group (int64-only ABI); convert with @int_cast(int, x)")));
    }
    for (i,(&expected,&actual)) in signature.arguments.iter().zip(actual).enumerate() {
        // Simple enum variants lower to integer literals in current SIR. Keep
        // PageAccess sealed to the three declared discriminants at that boundary;
        // named enum locals retain the dedicated PageAccess scalar type.
        let sealed_page_access=matches!(expected,A::PageAccess|A::PageAdvice) && actual==Some(S::Int)
            && matches!(args.get(i),Some(SirExpr::Int(0..=2)));
        if !accepts(expected,actual) && !sealed_page_access{return Err(error(f,format!("{func:?} argument {}: expected {expected:?}, got {actual:?}",i+1)));}
    }
    if matches!(func,StdFn::AssertEq|StdFn::AssertNe){compatible(actual[0],actual[1],f)?;}
    Ok(match signature.result {
        R::Sret=>Some(S::Sret),R::Ref=>Some(S::Ref),R::Int=>Some(S::Int),R::Bool=>Some(S::Bool),R::Float=>Some(S::Float),R::Str=>Some(S::Str),R::Void=>Some(S::Void),
        R::Owned=>Some(S::Owned),R::Mapped=>Some(S::Mapped),R::ScopedWord=>Some(S::ScopedFutex),R::Slice=>Some(S::Slice),R::Device=>Some(S::Device),R::Irq=>Some(S::Irq),R::Dma=>Some(S::Dma),R::Flight=>Some(S::Flight),R::Fat=>Some(S::Fat),
        R::Argument(i)=>actual.get(i).copied().ok_or_else(||error(f,"intrinsic dependent result argument missing"))?,
        R::Future=>Some(S::Int),
        R::Chan=>Some(S::Int),
    })
}
