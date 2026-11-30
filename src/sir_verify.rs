//! Fail-closed SIR validation. This checks representation invariants, not full
//! source typing, definite initialization, lifetime safety, or equivalence.
use crate::ast::*;
use crate::diag::Diagnostic;
use crate::stdlib::StdFn;
use std::collections::{HashMap, HashSet};

fn error(f: &SirFunc, message: impl Into<String>) -> Diagnostic {
    Diagnostic::error("E0901",format!("invalid SIR in `{}`: {}",f.name,message.into()),f.span,
        "compiler representation invariant violated")
        .with_fix("report this compiler bug with the source and optimization level; do not use the output binary")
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
        Int(_)|FloatBits(_)|Bool(_)|StrId(_)|Var(_)|FieldLoad { .. }=>[None;4],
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

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
enum Scalar { Int,Bool,Float,Str,Void }
fn scalar_type(t:&Type)->Option<Scalar> {
    match t { Type::Int(_)|Type::BitInt { .. }=>Some(Scalar::Int),Type::Bool=>Some(Scalar::Bool),
        Type::Float(_)=>Some(Scalar::Float),Type::Str=>Some(Scalar::Str),Type::Void=>Some(Scalar::Void),_=>None }
}
fn compatible(a:Option<Scalar>,b:Option<Scalar>,f:&SirFunc)->Result<(),Diagnostic> {
    // Existing SRET lowering stores bool payloads in integer word buffers.
    // Logical types must eventually be separated from their physical ABI class.
    if let (Some(a),Some(b))=(a,b) {
        if a!=b && !matches!((a,b),(Scalar::Int,Scalar::Bool)|(Scalar::Bool,Scalar::Int)) {
            return Err(error(f,format!("scalar ABI class mismatch: {a:?} vs {b:?}")));
        }
    }
    Ok(())
}

#[inline]
fn leaf_type(e:&SirExpr,f:&SirFunc,p:&CompiledProgram)->Result<Option<Option<Scalar>>,Diagnostic> {
    let ty=match e {
        SirExpr::Int(_)=>Some(Some(Scalar::Int)),
        SirExpr::Bool(_)=>Some(Some(Scalar::Bool)),
        SirExpr::FloatBits(_)=>Some(Some(Scalar::Float)),
        SirExpr::Var(s)=>Some(scalar_type(&f.locals.get(*s).ok_or_else(||error(f,format!("slot {s} out of range")))?.ty)),
        SirExpr::StrId(i)=> {
            if *i>=p.strings.len() { return Err(error(f,"invalid string pool index")); }
            Some(Some(Scalar::Str))
        }
        SirExpr::FieldLoad { base_slot,offset_slots }=> {
            let local=f.locals.get(*base_slot).ok_or_else(||error(f,"invalid field base slot"))?;
            if *offset_slots>=local.qword_count { return Err(error(f,"field offset outside aggregate storage")); }
            Some(None)
        }
        _=>None,
    };
    Ok(ty)
}
#[inline]
fn binary_type(op:BinOp,a:Option<Scalar>,b:Option<Scalar>,f:&SirFunc)->Result<Option<Scalar>,Diagnostic> {
    compatible(a,b,f)?;
    if matches!(op,BinOp::And|BinOp::Or) { compatible(a,Some(Scalar::Bool),f)?; }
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
    pub max_pending:usize,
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
pub fn verify_program_with_limits(p:&CompiledProgram,limits:VerificationLimits)->Result<VerificationStats,Diagnostic> {
    // Reject wide externally supplied directories before allocating metadata.
    if p.funcs.len()>limits.max_nodes {
        return Err(error(&p.funcs[0],"verification function-count limit exceeded"));
    }
    // One program directory, not a linear name search per call/type query.
    let mut funcs=HashMap::with_capacity(p.funcs.len());
    for f in &p.funcs {
        if funcs.insert(f.name.as_str(),f).is_some() { return Err(error(f,"duplicate function symbol")); }
    }
    let mut stats=VerificationStats::default();
    let mut tasks=Vec::new();
    let mut types:Vec<Option<Scalar>>=Vec::new();
    let mut params=Vec::new();
    let mut remaining=limits.max_nodes;
    for f in &p.funcs {
        stats.functions+=1;
        if f.locals.len()>limits.max_nodes { return Err(error(f,"verification local-count limit exceeded")); }
        let words=f.locals.iter().try_fold(0usize,|n,l|n.checked_add(l.qword_count.max(1)));
        if words.and_then(|n|n.checked_mul(8)).map_or(true,|n|n>(i32::MAX as usize)-4096) {
            return Err(error(f,"frame storage exceeds signed 32-bit displacement limit"));
        }
        let slot=|s:usize| if s<f.locals.len() { Ok(()) } else { Err(error(f,format!("slot {s} out of range"))) };
        params.clear(); params.resize(f.locals.len(),false);
        for (_,ty,s) in &f.params {
            slot(*s)?;
            if params[*s] { return Err(error(f,"duplicate parameter slot")); }
            params[*s]=true;
            if f.locals[*s].ty!=*ty { return Err(error(f,"parameter/local type mismatch")); }
        }
        tasks.clear(); types.clear();
        if f.body.len()>remaining { return Err(error(f,"verification work limit exceeded")); }
        push_stmts(&mut tasks,&f.body,0,0);
        while let Some(task)=tasks.pop() {
            stats.max_pending=stats.max_pending.max(tasks.len()+1);
            // Limit pending work as well as visits before allocating a wide node.
            if tasks.len()>limits.max_nodes.saturating_mul(3) { return Err(error(f,"verification pending-work limit exceeded")); }
            match task {
                Task::Expect(expected)=> {
                    let actual=types.pop().ok_or_else(||error(f,"verifier type stack underflow"))?;
                    compatible(actual,expected,f)?;
                }
                Task::Expr(e,depth)=> {
                    if depth>limits.max_depth || remaining==0 { return Err(error(f,"verification depth/work limit exceeded")); }
                    remaining-=1; stats.expressions+=1;
                    // Leaf nodes need no postorder continuation or child iterator.
                    // This is the hot path for variable-heavy straight-line code.
                    if let Some(ty)=leaf_type(e,f,p)? { types.push(ty);continue; }
                    // A local fast path for the common two-leaf scalar tree.
                    // Both leaves still receive slot/pool/type/depth/work checks;
                    // only the scheduler continuations are eliminated.
                    if let SirExpr::Binary { op,lhs,rhs,.. }=e {
                        if let (Some(a),Some(b))=(leaf_type(lhs,f,p)?,leaf_type(rhs,f,p)?) {
                            if remaining<2 || depth>=limits.max_depth { return Err(error(f,"verification depth/work limit exceeded")); }
                            remaining-=2;stats.expressions+=2;
                            types.push(binary_type(*op,a,b,f)?);
                            continue;
                        }
                    }
                    let children=expr_children(e);
                    let n=children.len();
                    if n>remaining { return Err(error(f,"verification child-count limit exceeded")); }
                    match e {
                        SirExpr::Var(s)=>slot(*s)?,
                        SirExpr::StrId(i) if *i>=p.strings.len()=>return Err(error(f,"invalid string pool index")),
                        SirExpr::RuntimeDivMagic { mul_slot,shift_slot,.. }=> { slot(*mul_slot)?;slot(*shift_slot)?; }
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
                            if !matches!(f.locals[*base_slot].ty,Type::Array(_,_)) || !matches!(elem_size,1|2|4|8) { return Err(error(f,"invalid array load storage/element width")); }
                        }
                        SirExpr::SafeGetOr { base_slot,len,.. }=> {
                            slot(*base_slot)?;
                            if !matches!(&f.locals[*base_slot].ty,Type::Array(_,n) if n==len) { return Err(error(f,"safe array load length mismatch")); }
                        }
                        SirExpr::Lea { scale,.. } if !matches!(scale,1|2|4|8)=>return Err(error(f,"invalid LEA scale")),
                        SirExpr::Call { func_name,args }=> {
                            stats.signature_lookups+=1;
                            let callee=funcs.get(func_name.as_str()).ok_or_else(||error(f,format!("unknown callee `{func_name}`")))?;
                            if args.len()!=callee.params.len() { return Err(error(f,format!("ABI arity mismatch calling `{func_name}`"))); }
                        }
                        SirExpr::ParReduce { iter_slot,.. }=>slot(*iter_slot)?,
                        _=>{}
                    }
                    tasks.push(Task::Finish(e,n));
                    for c in children.rev() { tasks.push(Task::Expr(c,depth+1)); }
                }
                Task::Finish(e,n)=> {
                    let start=types.len().checked_sub(n).ok_or_else(||error(f,"verifier child type stack underflow"))?;
                    let c=&types[start..];
                    use SirExpr::*;
                    let result=match e {
                        Int(_)=>Some(Scalar::Int),Bool(_)=>Some(Scalar::Bool),FloatBits(_)|Fma { .. }=>Some(Scalar::Float),StrId(_)=>Some(Scalar::Str),
                        Var(s)=>scalar_type(&f.locals[*s].ty),
                        Unary { op,.. }=> {
                            compatible(c[0],Some(if *op==UnaryOp::Not { Scalar::Bool } else { Scalar::Int }),f)?;
                            if *op==UnaryOp::Not { Some(Scalar::Bool) } else { c[0] }
                        }
                        Binary { op,.. }=> {
                            binary_type(*op,c[0],c[1],f)?
                        }
                        FloatBin { op,.. }=>Some(if matches!(op,BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge) { Scalar::Bool } else { Scalar::Float }),
                        Select { .. }=> { compatible(c[0],Some(Scalar::Bool),f)?;compatible(c[1],c[2],f)?;c[1] }
                        Call { func_name,.. }=> {
                            stats.signature_lookups+=1;
                            let callee=funcs[func_name.as_str()];
                            for (actual,(_,ty,_)) in c.iter().zip(&callee.params) { compatible(*actual,scalar_type(ty),f)?; }
                            scalar_type(&callee.ret_ty)
                        }
                        _=>None,
                    };
                    types.truncate(start); types.push(result);
                }
                Task::Stmt(s,loops,depth)=> {
                    if depth>limits.max_depth || remaining==0 { return Err(error(f,"verification depth/work limit exceeded")); }
                    remaining-=1;stats.statements+=1;
                    match s {
                        SirStmt::Let { slot:s,init }|SirStmt::Assign { slot:s,val:init }=> { slot(*s)?;push_expr(&mut tasks,init,scalar_type(&f.locals[*s].ty),depth+1); }
                        SirStmt::Expr(e)=>push_expr(&mut tasks,e,None,depth+1),
                        SirStmt::Return(e)=> {
                            if e.is_some()==matches!(f.ret_ty,Type::Void) { return Err(error(f,"return value presence disagrees with ABI return type")); }
                            if let Some(e)=e { push_expr(&mut tasks,e,scalar_type(&f.ret_ty),depth+1); }
                        }
                        SirStmt::IndexAssign { base_slot,idx,val }=> { slot(*base_slot)?;push_expr(&mut tasks,val,None,depth+1);push_expr(&mut tasks,idx,None,depth+1); }
                        SirStmt::FieldAssign { base_slot,offset_slots,val }=> {
                            slot(*base_slot)?;
                            if *offset_slots>=f.locals[*base_slot].qword_count { return Err(error(f,"field write outside storage")); }
                            push_expr(&mut tasks,val,None,depth+1);
                        }
                        SirStmt::If { cond,then_body,else_body }=> {
                            if then_body.len().saturating_add(else_body.len())>remaining { return Err(error(f,"verification branch-count limit exceeded")); }
                            push_stmts(&mut tasks,else_body,loops,depth+1);push_stmts(&mut tasks,then_body,loops,depth+1);
                            push_expr(&mut tasks,cond,Some(Scalar::Bool),depth+1);
                        }
                        SirStmt::While { cond,body }=> {
                            if body.len()>remaining { return Err(error(f,"verification body-count limit exceeded")); }
                            push_stmts(&mut tasks,body,loops+1,depth+1);push_expr(&mut tasks,cond,Some(Scalar::Bool),depth+1);
                        }
                        SirStmt::ForRange { iter_slot,start,end,body }=> {
                            slot(*iter_slot)?;
                            if body.len()>remaining { return Err(error(f,"verification body-count limit exceeded")); }
                            push_stmts(&mut tasks,body,loops+1,depth+1);push_expr(&mut tasks,end,None,depth+1);push_expr(&mut tasks,start,None,depth+1);
                        }
                        SirStmt::Switch { scrut,cases,default_body }=> {
                            let mut labels=HashSet::new();
                            let mut count=default_body.len();
                            for (vs,b) in cases {
                                count=count.saturating_add(b.len()).saturating_add(vs.len());
                                if count>remaining { return Err(error(f,"verification switch-count limit exceeded")); }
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
                            slot(*dst_slot)?;slot(*src_a)?;if let Some(b)=src_b { slot(*b)?; }
                            if let Some(s)=kind.dyn_len_slot() { slot(s)?; }
                        }
                        SirStmt::CfgGraph { entry,blocks }=> {
                            if blocks.len()>remaining { return Err(error(f,"verification CFG-count limit exceeded")); }
                            if *entry>=blocks.len() { return Err(error(f,"missing CFG entry")); }
                            let count=blocks.iter().try_fold(blocks.len(),|n,b|n.checked_add(b.stmts.len()));
                            if count.map_or(true,|n|n>remaining) { return Err(error(f,"verification CFG body-count limit exceeded")); }
                            for (i,b) in blocks.iter().enumerate() {
                                if b.id!=i { return Err(error(f,"CFG block IDs must match dense storage indices")); }
                                if b.stmts.len()>remaining { return Err(error(f,"verification CFG body-count limit exceeded")); }
                                tasks.push(Task::Term(&b.term,blocks.len(),depth+1));
                                push_stmts(&mut tasks,&b.stmts,loops,depth+1);
                            }
                        }
                    }
                }
                Task::Term(term,count,depth)=> {
                    if remaining==0 || depth>limits.max_depth { return Err(error(f,"verification CFG work/depth limit exceeded")); }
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
    }
    Ok(stats)
}

/// Conservative cross-target contract; unsupported expressions and statements
/// are rejected before either partial backend runs.
pub fn verify_target(p:&CompiledProgram,target:TargetOs)->Result<(),Diagnostic> {
    if matches!(target,TargetOs::LinuxX86_64|TargetOs::WindowsX86_64) { return Ok(()); }
    fn scalar(t:&Type)->bool { matches!(t,Type::Int(_)|Type::Bool|Type::Void) }
    fn unsupported(f:&SirFunc,t:TargetOs,what:&str)->Diagnostic {
        Diagnostic::error("E0902",format!("{t:?}: unsupported {what} in `{}`",f.name),f.span,"backend capability is not implemented")
            .with_fix("use linux-x86_64/windows-x86_64 or rewrite using the documented scalar cross-target subset")
    }
    // Iterative even for direct callers that have not yet run structural checks.
    for f in &p.funcs {
        if target==TargetOs::LinuxRiscv64 && f.locals.len()>240 { return Err(unsupported(f,target,"RV64 frame larger than immediate prologue range")); }
        if f.params.len()>8 || !scalar(&f.ret_ty) || f.locals.iter().any(|l|!scalar(&l.ty)) { return Err(unsupported(f,target,"ABI type or parameter count")); }
        let mut remaining=VerificationLimits::default().max_nodes;
        if f.body.len()>remaining { return Err(unsupported(f,target,"function body width")); }
        let mut tasks=Vec::new();push_stmts(&mut tasks,&f.body,0,0);
        while let Some(task)=tasks.pop() {
            if remaining==0 { return Err(unsupported(f,target,"capability work limit")); } remaining-=1;
            match task {
                Task::Expr(e,depth)=> {
                    if depth>256 { return Err(unsupported(f,target,"expression depth")); }
                    use SirExpr::*;
                    let supported=match e {
                        Int(_)|Bool(_)|Var(_)|Unary { .. }|Binary { .. }|Call { .. }=>true,
                        AndNot(_,_)|Select { .. }=>target==TargetOs::LinuxAarch64,
                        StdCall { func,args }=>matches!((func,args.len()),(StdFn::Exit,1)|(StdFn::MulHi64,2)|(StdFn::UMulHi64,2)),
                        _=>false,
                    };
                    if !supported { return Err(unsupported(f,target,"SIR expression")); }
                    if matches!(e,Binary { op:BinOp::Div|BinOp::Rem|BinOp::SafeDiv|BinOp::And|BinOp::Or,.. }) { return Err(unsupported(f,target,"division/remainder or short-circuit boolean operation")); }
                    if expr_children(e).len()>remaining { return Err(unsupported(f,target,"expression width")); }
                    for c in expr_children(e) { tasks.push(Task::Expr(c,depth+1)); }
                }
                Task::Stmt(s,_,depth)=> {
                    if depth>256 { return Err(unsupported(f,target,"statement depth")); }
                    match s {
                        SirStmt::Let { init,.. }|SirStmt::Assign { val:init,.. }|SirStmt::Expr(init)=>tasks.push(Task::Expr(init,depth+1)),
                        SirStmt::Return(Some(e))=>tasks.push(Task::Expr(e,depth+1)),
                        SirStmt::Return(None)=>{},
                        SirStmt::If { cond,then_body,else_body }=> {
                            if then_body.len().saturating_add(else_body.len())>remaining { return Err(unsupported(f,target,"branch width")); }
                            push_stmts(&mut tasks,then_body,0,depth+1);push_stmts(&mut tasks,else_body,0,depth+1);tasks.push(Task::Expr(cond,depth+1));
                        }
                        _=>return Err(unsupported(f,target,"SIR statement (only scalar assignments, if and return are currently validated)")),
                    }
                }
                _=>unreachable!("capability traversal never schedules type tasks"),
            }
        }
    }
    Ok(())
}
