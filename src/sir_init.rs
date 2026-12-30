//! Definite storage initialization on an explicit control-flow graph. Reachable
//! predecessor facts meet by INTERSECTION; loops/CFG backedges reach a fixed
//! point before reads are checked. Packed scalar arrays use one fact per byte;
//! other carrier/owner locals retain word facts. Array payload reads are
//! delegated to the shared object byte masks in mandatory lifetime replay, so
//! direct and indirect accesses cannot disagree on initializedness.
use crate::{ast::*,diag::Diagnostic,sir_verify::expr_children,verifier_budget as vb};
use std::collections::{VecDeque,HashMap};
use crate::{stdlib::StdFn,sir_lifetime::Event};
fn error(f:&SirFunc,msg:impl Into<String>)->Diagnostic {
    Diagnostic::error("E0901",format!("initialization in `{}`: {}",f.name,msg.into()),f.span,"SIR definite-initialization invariant violated")
}
#[derive(Clone,Copy)]
enum Access { Read(usize,usize), Write(usize,usize), Consume(usize,usize), Define(usize,usize), Exit, Reset }
// Most initialization graph nodes have zero, one or two successors. Keep
// those edges inline instead of allocating a Vec for every access and event.
// Larger dispatch tables retain their original order in a boxed slice.
pub(crate) enum Successors { None, One([usize;1]), Two([usize;2]), Many(Box<[usize]>) }
impl Successors {
    fn from_slice(edges:&[usize])->Self {
        match edges { []=>Self::None, [a]=>Self::One([*a]), [a,b]=>Self::Two([*a,*b]), _=>Self::Many(edges.into()) }
    }
    pub(crate) fn as_slice(&self)->&[usize] {match self {Self::None=>&[],Self::One(a)=>a,Self::Two(a)=>a,Self::Many(a)=>a}}
    fn as_mut_slice(&mut self)->&mut [usize] {match self {Self::None=>&mut [],Self::One(a)=>a,Self::Two(a)=>a,Self::Many(a)=>a}}
}
pub(crate) struct Node<'a> { access:Option<Access>, pub(crate) event:Option<Event<'a>>, pub(crate) next:Successors }
enum Task<'a> {
    Expr(&'a SirExpr), Move(&'a SirExpr), Life(Event<'a>), Stmt(&'a SirStmt,Option<(usize,usize)>),
    CfgTerm(&'a SirCfgTerm,usize,usize), EntryJump, TermDispatch(usize),
    Access(Access), Label(usize), Jump(usize), Branch(usize,usize), Stop,
}
struct Graph<'a> {
    f:&'a SirFunc, tasks:Vec<Task<'a>>, nodes:Vec<Node<'a>>, labels:Vec<Option<usize>>,
    offsets:Vec<usize>, words:usize, funcs:&'a HashMap<&'a str,&'a SirFunc>,
    layouts:&'a crate::sir_layout::Layouts<'a>, owner_words:Vec<bool>, lifetime:bool,
}
#[derive(Clone)]
struct Facts { initialized:Vec<u64>, owners:Vec<u64> }
impl<'a> Graph<'a> {
    fn range(&self,slot:usize)->Result<(usize,usize),Diagnostic> {
        let l=self.f.locals.get(slot).ok_or_else(||error(self.f,"invalid local slot"))?;
        if l.qword_count==0 {return Err(error(self.f,"use of retired local storage"));}
        Ok((self.offsets[slot],self.offsets[slot+1]-self.offsets[slot]))
    }
    fn all(&self,s:usize,write:bool)->Result<Access,Diagnostic> {
        let (b,n)=self.range(s)?;Ok(if write {Access::Write(b,n)} else {Access::Read(b,n)})
    }
    fn word(&self,s:usize,q:usize,write:bool)->Result<Access,Diagnostic> {
        let (b,n)=self.range(s)?;if q>=n {return Err(error(self.f,"word offset outside local storage"));}
        Ok(if write {Access::Write(b+q,1)} else {Access::Read(b+q,1)})
    }
    fn label(&mut self)->Result<usize,Diagnostic> {
        vb::charge_work(1,self.f.span)?;
        if self.labels.len()>=1_000_000{return Err(error(self.f,"initialization label limit"));}
        let n=self.labels.len();self.labels.push(None);Ok(n)
    }
    fn push(&mut self,t:Task<'a>)->Result<(),Diagnostic> {
        if !self.lifetime&&matches!(t,Task::Life(_)){return Ok(());}
        vb::charge_work(1,self.f.span)?;
        if self.tasks.len()>=1_000_000{return Err(error(self.f,"initialization pending-work limit"));}
        self.tasks.push(t);Ok(())
    }
    fn body(&mut self,body:&'a [SirStmt],loops:Option<(usize,usize)>)->Result<(),Diagnostic> {
        vb::charge_work(body.len(),self.f.span)?;
        if body.len()>1_000_000usize.saturating_sub(self.tasks.len()){return Err(error(self.f,"initialization body width limit"));}
        self.tasks.extend(body.iter().rev().map(|s|Task::Stmt(s,loops)));Ok(())
    }
    fn node(&mut self,access:Option<Access>,next:Successors)->Result<(),Diagnostic> {
        vb::charge_node(self.f.span)?;
        if self.nodes.len()>=1_000_000{return Err(error(self.f,"initialization graph limit"));}
        let event=if self.lifetime{match access{Some(Access::Exit)=>Some(Event::Exit),Some(Access::Reset)=>Some(Event::Reenter),_=>None}}else{None};
        self.nodes.push(Node {access,event,next});Ok(())
    }
    fn linear_result(&self,mut e:&SirExpr)->bool {
        loop {match e {
            SirExpr::Var(s)=>return self.layouts.is_linear(&self.f.locals[*s].ty),
            SirExpr::FieldLoad {base_slot,offset_slots}=>return self.layouts.field(&self.f.locals[*base_slot].ty,*offset_slots).is_some_and(|ty|self.layouts.is_linear(ty)),
            SirExpr::StructLit {slot,..}|SirExpr::ArrayLit {slot,..}|SirExpr::ArrayRepeat {slot,..}=>return self.layouts.is_linear(&self.f.locals[*slot].ty),
            SirExpr::Call {func_name,..}=>return self.layouts.is_linear(&self.funcs[func_name.as_str()].ret_ty),
            SirExpr::Await { future_slot } => return match &self.f.locals[*future_slot].ty {
                Type::Future(inner, _) => self.layouts.is_linear(inner),
                _ => false,
            },
            SirExpr::Select {then_val,..}=>e=then_val,
            SirExpr::StdCall {func:StdFn::BlackBox,args}=>e=&args[0],
            SirExpr::StdCall {func,..}=>return matches!(func.signature().result,crate::intrinsic_contracts::ResultKind::Owned|crate::intrinsic_contracts::ResultKind::Dma|crate::intrinsic_contracts::ResultKind::Flight|crate::intrinsic_contracts::ResultKind::Device|crate::intrinsic_contracts::ResultKind::Irq|crate::intrinsic_contracts::ResultKind::Future|crate::intrinsic_contracts::ResultKind::Chan),
            _=>return false,
        }}
    }
    fn build(&mut self)->Result<(),Diagnostic> {
        self.body(&self.f.body,None)?;
        // Every implicit fallthrough has a successor. Label references are
        // encoded separately from sequential indices until final resolution.
        const LABEL:usize=1usize<<(usize::BITS-1);
        let mut cfg_label_storage:Vec<Vec<usize>>=Vec::new();
        // CFG term tasks borrow original blocks, but their labels need stable
        // ownership. Use block-set indices instead of references into this Vec.
        while let Some(t)=self.tasks.pop() {
            vb::charge_work(1,self.f.span)?;
            match t {
                Task::Label(l)=>self.labels[l]=Some(self.nodes.len()),
                Task::Access(a)=>self.node(Some(a),Successors::One([self.nodes.len()+1]))?,
                Task::Jump(l)=>self.node(None,Successors::One([l|LABEL]))?,
                Task::Branch(a,b)=>self.node(None,Successors::Two([a|LABEL,b|LABEL]))?,
                Task::Stop=>{self.node(Some(Access::Exit),Successors::None)?;}
                Task::Life(event)=>if self.lifetime {
                    self.node(None,Successors::One([self.nodes.len()+1]))?;
                    self.nodes.last_mut().unwrap().event=Some(event);
                },
                Task::Move(e)=>{
                    vb::charge_nodes(1,self.f.span)?;
                    match e {
                        SirExpr::Var(s)=>{
                            let (b,n)=self.range(*s)?;
                            self.push(Task::Life(Event::Consume(*s,e)))?;
                            self.push(Task::Access(Access::Consume(b,n)))?;
                            self.push(Task::Expr(e))?;
                        }
                        SirExpr::FieldLoad {base_slot,offset_slots} if self.linear_result(e)=>{
                            let ty=self.layouts.field(&self.f.locals[*base_slot].ty,*offset_slots).ok_or_else(||error(self.f,"linear field move is not a declared field"))?;
                            let count=self.layouts.storage_slots(ty)?;
                            let (base,total)=self.range(*base_slot)?;
                            if (*offset_slots).checked_add(count).is_none_or(|end|end>total){return Err(error(self.f,"linear field move exceeds aggregate storage"));}
                            self.push(Task::Life(Event::ConsumeField(*base_slot,*offset_slots,e)))?;
                            self.push(Task::Access(Access::Consume(base+offset_slots,count)))?;
                            self.push(Task::Life(Event::Eval(e)))?;
                        }
                        SirExpr::Select {cond,then_val,else_val}=>{
                            let yes=self.label()?;let no=self.label()?;let end=self.label()?;
                            self.push(Task::Label(end))?;
                            self.push(Task::Life(Event::Select(e,else_val,cond)))?;self.push(Task::Move(else_val))?;self.push(Task::Label(no))?;
                            self.push(Task::Jump(end))?;
                            self.push(Task::Life(Event::Select(e,then_val,cond)))?;self.push(Task::Move(then_val))?;self.push(Task::Label(yes))?;
                            self.push(Task::Branch(yes,no))?;self.push(Task::Expr(cond))?;
                        }
                        _=>self.push(Task::Expr(e))?,
                    }
                }
                Task::Expr(e)=>{
                    vb::charge_nodes(1,self.f.span)?;
                    if !matches!(e,SirExpr::Select {..}){
                        if let SirExpr::Call {func_name,args}=e {
                            let callee=self.funcs.get(func_name.as_str()).ok_or_else(||error(self.f,"call target missing from initialization metadata"))?;
                            for (arg,(_,ty,_)) in args.iter().zip(&callee.params) {
                                if matches!(ty,Type::Sret(_)) {
                                    if let SirExpr::StdCall {func:StdFn::SretBorrow,args}=arg {
                                        if let Some(SirExpr::Var(slot))=args.first() {
                                            let (base,count)=self.range(*slot)?;
                                            self.push(Task::Access(Access::Define(base,count)))?;
                                        }
                                    }
                                }
                            }
                        }
                        self.push(Task::Life(Event::Eval(e)))?;
                    }
                    match e {
                        SirExpr::Var(s)=>{let a=self.all(*s,false)?;self.push(Task::Access(a))?;continue;}
                        SirExpr::Await { future_slot } => {
                            let (b,n)=self.range(*future_slot)?;
                            self.push(Task::Life(Event::Consume(*future_slot,e)))?;
                            self.push(Task::Access(Access::Consume(b,n)))?;
                            continue;
                        }
                        SirExpr::FieldLoad {base_slot,offset_slots}=>{let a=self.word(*base_slot,*offset_slots,false)?;self.push(Task::Access(a))?;continue;}
                        SirExpr::Index {base_slot,idx,..}=>{
                            let a=match idx.as_ref() {SirExpr::Int(k) if *k>=0=>self.array_element(*base_slot,*k as usize,false)?,_=>self.all(*base_slot,false)?};
                            self.push(Task::Access(a))?;
                        }
                        SirExpr::SafeGetOr {base_slot,..}=>{let a=self.all(*base_slot,false)?;self.push(Task::Access(a))?;}
                        SirExpr::ArrayLit {slot,..}|SirExpr::ArrayRepeat {slot,..}=>{
                            let a=self.all(*slot,true)?;self.push(Task::Access(a))?;
                        }
                        SirExpr::StructLit {slot,fields}=>{
                            let a=self.all(*slot,true)?;self.push(Task::Access(a))?;
                            for (index,field) in fields.iter().enumerate().rev(){
                                let linear=self.layouts.field(&self.f.locals[*slot].ty,index).is_some_and(|ty|self.layouts.is_linear(ty));
                                self.push(if linear{Task::Move(field)}else{Task::Expr(field)})?;
                            }
                            continue;
                        }
                        SirExpr::Select {cond,then_val,else_val}=>{
                            let yes=self.label()?;let no=self.label()?;let end=self.label()?;
                            self.push(Task::Label(end))?;
                            self.push(Task::Life(Event::Select(e,else_val,cond)))?;self.push(Task::Expr(else_val))?;self.push(Task::Label(no))?;
                            self.push(Task::Jump(end))?;self.push(Task::Life(Event::Select(e,then_val,cond)))?;self.push(Task::Expr(then_val))?;self.push(Task::Label(yes))?;
                            self.push(Task::Branch(yes,no))?;self.push(Task::Expr(cond))?;continue;
                        }
                        SirExpr::Binary {op:BinOp::And|BinOp::Or,lhs,rhs,..}=>{
                            let run=self.label()?;let end=self.label()?;
                            self.push(Task::Label(end))?;self.push(Task::Expr(rhs))?;self.push(Task::Label(run))?;
                            self.push(Task::Branch(run,end))?;self.push(Task::Expr(lhs))?;continue;
                        }
                        SirExpr::ParReduce {iter_slot,start,end,init,body_expr,..}=>{
                            // Body may execute zero times. Its iter is defined
                            // before each body evaluation; body writes do not
                            // initialize values on the empty-range path.
                            let run=self.label()?;let done=self.label()?;
                            self.push(Task::Label(done))?;self.push(Task::Expr(body_expr))?;
                            let a=self.all(*iter_slot,true)?;self.push(Task::Access(a))?;
                            self.push(Task::Label(run))?;self.push(Task::Branch(run,done))?;
                            self.push(Task::Expr(init))?;self.push(Task::Expr(end))?;self.push(Task::Expr(start))?;continue;
                        }
                        SirExpr::Call {func_name,args}=>{
                            let params=&self.funcs[func_name.as_str()].params;
                            for (arg,(_,ty,_)) in args.iter().zip(params).rev(){self.push(if self.layouts.is_linear(ty){Task::Move(arg)}else{Task::Expr(arg)})?;}
                            continue;
                        }
                        SirExpr::StdCall {func:StdFn::SretBorrow,args}=>{
                            // Address formation does not read uninitialized output.
                            self.push(Task::Life(Event::Eval(&args[0])))?;continue;
                        }
                        SirExpr::StdCall {func,args}=>{
                            for (i,arg) in args.iter().enumerate().rev(){
                                let linear=self.linear_result(arg);
                                let consumes=(func.consumes_argument(i)&&(!matches!(*func,StdFn::SretStore {..})||linear))||(*func==StdFn::BlackBox&&linear);
                                if linear&&!consumes&&!matches!(arg,SirExpr::Var(_)|SirExpr::FieldLoad {..}) {
                                    return Err(error(self.f,"resource lifetime: a borrowed resource operand requires a stable owner local"));
                                }
                                self.push(if consumes{Task::Move(arg)}else{Task::Expr(arg)})?;
                            }
                            continue;
                        }
                        SirExpr::RuntimeDivMagic {mul_slot,shift_slot,..}=>{
                            let a=self.all(*mul_slot,false)?;self.push(Task::Access(a))?;
                            let a=self.all(*shift_slot,false)?;self.push(Task::Access(a))?;
                        }
                        _=>{}
                    }
                    let children=expr_children(e);
                    if children.len()>1_000_000usize.saturating_sub(self.tasks.len()){return Err(error(self.f,"initialization expression width limit"));}
                    for c in children.rev(){self.push(Task::Expr(c))?;}
                }
                Task::Stmt(s,loops)=>{vb::charge_nodes(1,self.f.span)?;match s {
                    SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>{
                        let linear=self.layouts.is_linear(&self.f.locals[*slot].ty);
                        self.push(Task::Life(Event::Bind(*slot,init)))?;
                        let (b,n)=self.range(*slot)?;
                        self.push(Task::Access(if linear{Access::Define(b,n)}else{Access::Write(b,n)}))?;
                        self.push(if linear{Task::Move(init)}else{Task::Expr(init)})?;
                    }
                    SirStmt::Expr(e)=>{
                        if self.linear_result(e){return Err(error(self.f,"resource lifetime: discarded linear resource result"));}
                        self.push(Task::Expr(e))?;
                    },
                    SirStmt::Return(e)=>{self.push(Task::Stop)?;if let Some(e)=e{
                        self.push(Task::Life(Event::Return(e)))?;
                        // An `async fn`'s SirFunc ret_ty is `Future[T]` (linear),
                        // but the body's `return` yields the value `T`. Decide
                        // linearity by the *produced* value type, not the Future
                        // wrapper — otherwise a plain `return <int>` would be
                        // treated as a linear move of an Int slot.
                        let ret_linear = if self.f.is_async {
                            match &self.f.ret_ty {
                                Type::Future(inner, _) => self.layouts.is_linear(inner),
                                _ => self.layouts.is_linear(&self.f.ret_ty),
                            }
                        } else {
                            self.layouts.is_linear(&self.f.ret_ty)
                        };
                        self.push(if ret_linear{Task::Move(e)}else{Task::Expr(e)})?;
                    }}
                    SirStmt::FieldAssign {base_slot,offset_slots,val}=>{
                        let ty=self.layouts.field(&self.f.locals[*base_slot].ty,*offset_slots).ok_or_else(||error(self.f,"store to undeclared struct field"))?;
                        let count=self.layouts.storage_slots(ty)?;
                        let (base,total)=self.range(*base_slot)?;
                        if (*offset_slots).checked_add(count).is_none_or(|end|end>total){return Err(error(self.f,"field store exceeds aggregate storage"));}
                        self.push(Task::Life(Event::Store(*base_slot,val)))?;
                        self.push(Task::Access(if self.layouts.is_linear(ty){Access::Define(base+*offset_slots,count)}else{Access::Write(base+*offset_slots,count)}))?;
                        self.push(if self.layouts.is_linear(ty){Task::Move(val)}else{Task::Expr(val)})?;
                    }
                    SirStmt::IndexAssign {base_slot,idx,val}=>{
                        self.push(Task::Life(Event::Store(*base_slot,val)))?;
                        // A dynamic store cannot prove which element was
                        // initialized. Fixed stores establish only their element
                        // bytes in packed arrays, or their word otherwise.
                        if let SirExpr::Int(k)=idx {
                            if *k>=0 {let a=self.array_element(*base_slot,*k as usize,true)?;self.push(Task::Access(a))?;}
                        }
                        self.push(Task::Expr(val))?;self.push(Task::Expr(idx))?;
                    }
                    SirStmt::If {cond,then_body,else_body}=>{
                        let yes=self.label()?;let no=self.label()?;let end=self.label()?;
                        self.push(Task::Label(end))?;self.body(else_body,loops)?;self.push(Task::Label(no))?;
                        self.push(Task::Jump(end))?;self.body(then_body,loops)?;self.push(Task::Label(yes))?;
                        self.push(Task::Branch(yes,no))?;self.push(Task::Expr(cond))?;
                    }
                    SirStmt::While {cond,body}=>{
                        let head=self.label()?;let run=self.label()?;let end=self.label()?;
                        self.push(Task::Label(end))?;self.push(Task::Jump(head))?;
                        self.body(body,Some((end,head)))?;self.push(Task::Label(run))?;
                        self.push(Task::Branch(run,end))?;self.push(Task::Expr(cond))?;self.push(Task::Label(head))?;
                    }
                    SirStmt::ForRange {iter_slot,start,end,body,..}=>{
                        let head=self.label()?;let run=self.label()?;let done=self.label()?;
                        self.push(Task::Label(done))?;self.push(Task::Jump(head))?;
                        self.body(body,Some((done,head)))?;self.push(Task::Label(run))?;
                        self.push(Task::Branch(run,done))?;self.push(Task::Expr(end))?;self.push(Task::Label(head))?;
                        let a=self.all(*iter_slot,true)?;self.push(Task::Access(a))?;self.push(Task::Expr(start))?;
                    }
                    SirStmt::Break|SirStmt::Continue=>{
                        let (end,head)=loops.ok_or_else(||error(self.f,"loop control outside loop"))?;
                        self.push(Task::Jump(if matches!(s,SirStmt::Break){end}else{head}))?;
                    }
                    SirStmt::Switch {scrut,cases,default_body}=>{
                        let done=self.label()?;let default=self.label()?;
                        let mut starts=Vec::new();for _ in cases {starts.push(self.label()?);}
                        self.push(Task::Label(done))?;self.body(default_body,loops)?;self.push(Task::Label(default))?;
                        for ((_,body),&start) in cases.iter().zip(&starts).rev(){
                            self.push(Task::Jump(done))?;self.body(body,loops)?;self.push(Task::Label(start))?;
                        }
                        // All arms are reachable unless a preceding analysis
                        // has physically removed them. No trusted interval flags.
                        let mut edges:Vec<_>=starts.into_iter().map(|n|n|LABEL).collect();edges.push(default|LABEL);
                        // The scrutinee is evaluated before multiway dispatch.
                        cfg_label_storage.push(edges);
                        self.push(Task::TermDispatch(cfg_label_storage.len()-1))?;
                        self.push(Task::Expr(scrut))?;
                    }
                    SirStmt::TailCallSelf {args}=>{
                        self.push(Task::EntryJump)?;
                        self.push(Task::Access(Access::Reset))?;
                        self.push(Task::Access(Access::Exit))?;
                        self.push(Task::Life(Event::Tail(args)))?;
                        for (e,(_,ty,_)) in args.iter().zip(&self.f.params).rev(){self.push(if self.layouts.is_linear(ty){Task::Move(e)}else{Task::Expr(e)})?;}
                    }
                    SirStmt::Prefetch {idx,..}=>self.push(Task::Expr(idx))?,
                    SirStmt::SimdVecLoop {dst_slot,src_a,src_b,kind,len,..}=>{
                        // A zero-cap loop is a no-op even if its sources have
                        // never been initialized. Shape/type checks still run.
                        if *len==0 {continue;}
                        self.push(Task::Life(Event::Vector {dst:*dst_slot,a:*src_a,b:*src_b,read_dst:matches!(kind,VecLoopKind::FmaF64),len:kind.dyn_len_slot(),count:*len,reduction:matches!(kind,VecLoopKind::DotI64|VecLoopKind::DotF64)}))?;
                        let reduction=matches!(kind,VecLoopKind::DotI64|VecLoopKind::DotF64);
                        let (dst,_) = self.range(*dst_slot)?;
                        if reduction {self.push(Task::Access(Access::Write(dst,1)))?;}
                        else if kind.dyn_len_slot().is_none(){self.push(Task::Access(Access::Write(dst,*len)))?;}
                        if matches!(kind,VecLoopKind::FmaF64){self.push(Task::Access(Access::Read(dst,*len)))?;}
                        let (a,_) = self.range(*src_a)?;self.push(Task::Access(Access::Read(a,*len)))?;
                        if let Some(s)=src_b{let (b,_) = self.range(*s)?;self.push(Task::Access(Access::Read(b,*len)))?;}
                        if let Some(s)=kind.dyn_len_slot(){let a=self.all(s,false)?;self.push(Task::Access(a))?;}
                    }
                    SirStmt::CfgGraph {entry,blocks}=>{
                        let done=self.label()?;
                        let mut labels=Vec::new();for _ in blocks{labels.push(self.label()?);}
                        let first=*labels.get(*entry).ok_or_else(||error(self.f,"invalid CFG entry"))?;
                        cfg_label_storage.push(labels);let set=cfg_label_storage.len()-1;
                        self.push(Task::Label(done))?;
                        for (b,&l) in blocks.iter().zip(&cfg_label_storage[set]).rev().collect::<Vec<_>>() {
                            // Copy index labels, never borrow mutable label Vec.
                            self.push(Task::CfgTerm(&b.term,set,done))?;
                            self.body(&b.stmts,loops)?;self.push(Task::Label(l))?;
                        }
                        self.push(Task::Jump(first))?;
                    }
                }},
                Task::EntryJump=>self.node(None,Successors::One([0]))?,
                Task::TermDispatch(set)=>self.node(None,Successors::from_slice(&cfg_label_storage[set]))?,
                Task::CfgTerm(term,set,done)=>match term {
                    SirCfgTerm::Jump(b)=>self.push(Task::Jump(*cfg_label_storage[set].get(*b).ok_or_else(||error(self.f,"dangling CFG edge"))?))?,
                    SirCfgTerm::Branch {cond,then_bb,else_bb}=>{
                        let yes=*cfg_label_storage[set].get(*then_bb).ok_or_else(||error(self.f,"dangling CFG edge"))?;
                        let no=*cfg_label_storage[set].get(*else_bb).ok_or_else(||error(self.f,"dangling CFG edge"))?;
                        self.push(Task::Branch(yes,no))?;self.push(Task::Expr(cond))?;
                    }
                    SirCfgTerm::Return(e)=>{self.push(Task::Stop)?;if let Some(e)=e{
                        self.push(Task::Life(Event::Return(e)))?;
                        self.push(if self.layouts.is_linear(&self.f.ret_ty){Task::Move(e)}else{Task::Expr(e)})?;
                    }}
                    SirCfgTerm::ExitCfg=>self.push(Task::Jump(done))?,
                },
            }
        }
        self.node(Some(Access::Exit),Successors::None)?;
        vb::charge_work(self.nodes.len(),self.f.span)?;
        for node in &mut self.nodes {for next in node.next.as_mut_slice() {
            if *next&LABEL!=0 {*next=self.labels.get(*next&!LABEL).and_then(|n|*n).ok_or_else(||error(self.f,"unresolved initialization label"))?;}
        }}
        Ok(())
    }
    fn array_element(&self,s:usize,index:usize,write:bool)->Result<Access,Diagnostic> {
        let l=&self.f.locals[s];
        let Type::Array(elem,len)=&l.ty else{return Err(error(self.f,"indexed non-array storage"));};
        if index>=*len {return self.all(s,false);}
        if let Some(size)=packed_element_bytes(elem) {
            // Metadata preflight checked size*len and storage extent. Each
            // physical element includes its unused high bits (e.g. u23 uses
            // four bytes), but never the next element or frame padding.
            let (base,count)=self.range(s)?;
            let offset=index.checked_mul(size).ok_or_else(||error(self.f,"packed element offset overflow"))?;
            if offset.checked_add(size).map_or(true,|end|end>count){return Err(error(self.f,"packed element outside storage facts"));}
            return Ok(if write {Access::Write(base+offset,size)} else {Access::Read(base+offset,size)});
        }
        self.word(s,index,write)
    }
    fn initial(&self)->Result<Facts,Diagnostic> {
        let mut initialized=vec![0;self.words.div_ceil(64)];let mut owners=vec![0;self.words.div_ceil(64)];
        for (_,ty,slot) in &self.f.params {
            let (base,count)=self.range(*slot)?;set(&mut initialized,base,count);
            for offset in self.layouts.linear_offsets(ty)? {
                if offset>=count{return Err(error(self.f,"linear parameter exceeds local storage"));}
                set(&mut owners,base+offset,1);
            }
        }
        Ok(Facts {initialized,owners})
    }
    fn solve(&self)->Result<(),Diagnostic> {
        if self.words>1_000_000{return Err(error(self.f,"initialization fact limit"));}
        vb::charge_work(self.words.max(1),self.f.span)?;
        let initial=self.initial()?;
        // Common branch-free path: no per-node fact snapshots or dataflow queue.
        if self.nodes.iter().enumerate().all(|(i,n)|n.next.as_slice().is_empty()||n.next.as_slice()==[i+1]) {
            let mut facts=initial.clone();
            for n in &self.nodes {
                vb::charge_work(self.words.max(1),self.f.span)?;
                self.transfer(n,&mut facts,&initial,true)?;
                if n.next.as_slice().is_empty(){break;}
            }
            return Ok(());
        }
        let state_words=initial.initialized.len().checked_add(initial.owners.len()).ok_or_else(||error(self.f,"initialization state size overflow"))?;
        let bytes=state_words.checked_mul(8).and_then(|n|n.checked_mul(self.nodes.len())).ok_or_else(||error(self.f,"initialization state size overflow"))?;
        if bytes>64*1024*1024{return Err(error(self.f,"initialization state memory limit"));}
        vb::charge_work(state_words,self.f.span)?;
        let mut incoming:Vec<Option<Facts>>=vec![None;self.nodes.len()];
        incoming[0]=Some(initial.clone());
        let mut queue=VecDeque::from([0]);let mut queued=vec![false;self.nodes.len()];queued[0]=true;
        let mut work=20_000_000usize;let mut out=initial.clone();
        while let Some(i)=queue.pop_front() {
            queued[i]=false;
            out.clone_from(incoming[i].as_ref().unwrap());
            vb::charge_work(state_words.max(1),self.f.span)?;
            work=work.checked_sub(state_words.max(1)).ok_or_else(||error(self.f,"initialization solver work limit"))?;
            self.transfer(&self.nodes[i],&mut out,&initial,false)?;
            for &next in self.nodes[i].next.as_slice() {
                vb::charge_work(state_words.max(1),self.f.span)?;
                work=work.checked_sub(state_words.max(1)).ok_or_else(||error(self.f,"initialization edge-work limit"))?;
                let changed=match &mut incoming[next] {
                    None=>{incoming[next]=Some(out.clone());true}
                    Some(previous)=>{
                        let mut changed=false;
                        // Definite initialization is a must fact; live ownership
                        // is a may fact and therefore joins by union.
                        for (a,b) in previous.initialized.iter_mut().zip(&out.initialized){let v=*a&b;changed|=v!=*a;*a=v;}
                        for (a,b) in previous.owners.iter_mut().zip(&out.owners){let v=*a|b;changed|=v!=*a;*a=v;}
                        changed
                    }
                };
                if changed && !queued[next] {queued[next]=true;queue.push_back(next);}
            }
        }
        for (node,state) in self.nodes.iter().zip(&incoming) {
            if let Some(state)=state {vb::charge_work(state_words.max(1),self.f.span)?;out.clone_from(state);self.transfer(node,&mut out,&initial,true)?;}
        }
        Ok(())
    }
    fn transfer(&self,n:&Node<'_>,facts:&mut Facts,initial:&Facts,check:bool)->Result<(),Diagnostic> {
        match n.access {
            Some(Access::Define(b,n))=>{
                if check && (b..b+n).any(|bit|self.owner_words[bit]&&facts.owners[bit/64]&(1u64<<(bit%64))!=0){return Err(error(self.f,"resource lifetime: overwriting a live linear owner"));}
                set(&mut facts.initialized,b,n);
                for bit in b..b+n{if self.owner_words[bit]{set(&mut facts.owners,bit,1);}}
            }
            Some(Access::Write(b,n))=>set(&mut facts.initialized,b,n),
            Some(Access::Consume(b,n))=>{
                if check {
                    if let Some(bit)=first_bit(&facts.initialized,b,n,false){
                        let slot=self.offsets.partition_point(|&start|start<=bit).saturating_sub(1);
                        return Err(error(self.f,format!("resource lifetime: double consume or use after move/free of `{}` word {}",self.f.locals[slot].name,bit-self.offsets[slot])));
                    }
                }
                apply_bits(&mut facts.initialized,b,n,false);
                for bit in b..b+n{if self.owner_words[bit]{apply_bits(&mut facts.owners,bit,1,false);}}
            }
            Some(Access::Exit) if check&&self.lifetime=>{
                for (slot,local) in self.f.locals.iter().enumerate().filter(|(_,local)|local.qword_count!=0) {
                    let base=self.offsets[slot];let count=self.offsets[slot+1]-base;
                    if (base..base+count).any(|bit|self.owner_words[bit]&&facts.owners[bit/64]&(1u64<<(bit%64))!=0){return Err(error(self.f,format!("resource lifetime: live owner in `{}` not consumed at exit",local.name)));}
                }
            },
            Some(Access::Reset)=>{facts.initialized.copy_from_slice(&initial.initialized);facts.owners.copy_from_slice(&initial.owners);}
            Some(Access::Read(b,n)) if check=>for bit in b..b+n {
                if facts.initialized[bit/64]&(1u64<<(bit%64))==0 {
                    let slot=self.offsets.partition_point(|&start|start<=bit).saturating_sub(1);
                    // All array payload reads now use the shared direct/indirect
                    // object byte masks in lifetime replay. Scalar ownership and
                    // descriptor carrier initialization stay mandatory here.
                    if self.lifetime&&matches!(self.f.locals[slot].ty,Type::Array(..)){continue;}
                    if self.lifetime&&matches!(self.f.locals[slot].ty,Type::Struct(_))&&!self.owner_words[bit]{continue;}
                    let message=if self.owner_words[bit]{"resource lifetime: use before acquisition or after move/free"}else{"read before definite initialization"};
                    return Err(error(self.f,format!("{message} of `{}` ({} {})",self.f.locals[slot].name,if packed_array_bytes(&self.f.locals[slot].ty).is_some(){"byte"}else{"word"},bit-self.offsets[slot])));
                }
            },
            _=>{}
        }Ok(())
    }
}
// Only direct, packed scalar arrays change granularity. Scalars and qword
// arrays keep the hot-path bitmap size and the existing resource semantics.
fn packed_element_bytes(ty:&Type)->Option<usize> {
    match ty {
        Type::F32=>Some(4),
        Type::BitInt {bits,..} if *bits<33=>Some(usize::from(*bits).div_ceil(8).next_power_of_two()),
        _=>None,
    }
}
fn packed_array_bytes(ty:&Type)->Option<(usize,usize)> {
    if let Type::Array(elem,len)=ty {packed_element_bytes(elem).map(|size|(size,*len))}else{None}
}
// Apply an exact half-open bit range without a branch for every individual
// bit. The callers have already checked the extent against the local layout.
fn apply_bits(bits:&mut [u64],base:usize,count:usize,value:bool) {
    if count==0{return;}
    let end=base+count;
    let first=base/64;
    let last=(end-1)/64;
    for word in first..=last {
        let low=if word==first {base%64} else {0};
        let high=if word==last {(end-1)%64+1} else {64};
        let mask=(u64::MAX << low) & (u64::MAX >> (64-high));
        if value {bits[word]|=mask;}else{bits[word]&=!mask;}
    }
}
fn set(bits:&mut [u64],base:usize,count:usize){apply_bits(bits,base,count,true);}
fn first_bit(bits:&[u64],base:usize,count:usize,want_set:bool)->Option<usize> {
    if count==0{return None;}
    let end=base+count;let first=base/64;let last=(end-1)/64;
    for word in first..=last {
        let low=if word==first {base%64} else {0};
        let high=if word==last {(end-1)%64+1} else {64};
        let mask=(u64::MAX << low) & (u64::MAX >> (64-high));
        let candidates=(if want_set {bits[word]} else {!bits[word]}) & mask;
        if candidates!=0{return Some(word*64+candidates.trailing_zeros() as usize);}
    }
    None
}
pub(crate) fn verify<'a>(f:&'a SirFunc,funcs:&'a HashMap<&'a str,&'a SirFunc>,effects:&crate::sir_effects::Summaries<'a>,layouts:&'a crate::sir_layout::Layouts<'a>,strings:&'a [String])->Result<(),Diagnostic> {
    let mut words=0usize;let mut offsets=Vec::new();
    for l in &f.locals {
        let count=if l.qword_count==0 {0} else if let Some((size,len))=packed_array_bytes(&l.ty) {
            // Do not require frame padding to be initialized to read a logical
            // array. Empty arrays keep one sentinel fact, as other zero-sized
            // locals do. Payload reads use the common object byte facts in
            // lifetime replay; these facts still serve carrier/owner checks.
            size.checked_mul(len).ok_or_else(||error(f,"packed initialization extent overflow"))?.max(1)
        } else {l.qword_count};
        offsets.push(words);
        words=words.checked_add(count).ok_or_else(||error(f,"initialization fact size overflow"))?;
    }
    // A sentinel yields each fact extent without another per-local Vec.
    offsets.push(words);
    if words>1_000_000{return Err(error(f,"initialization fact limit"));}
    let lifetime=crate::sir_lifetime::needed(f);
    let mut owner_words=vec![false;words];
    for (slot,local) in f.locals.iter().enumerate(){
        if local.qword_count==0{continue;}
        let base=offsets[slot];let count=offsets[slot+1]-base;
        for offset in layouts.linear_offsets(&local.ty)?{
            if offset>=count{return Err(error(f,"linear owner field exceeds local storage"));}
            owner_words[base+offset]=true;
        }
    }
    let mut g=Graph {f,tasks:Vec::new(),nodes:Vec::new(),labels:Vec::new(),offsets,words,funcs,layouts,owner_words,lifetime};
    g.build()?;g.solve()?;
    if lifetime {
        vb::set_pass("lifetime");
        crate::sir_lifetime::verify(f,&g.nodes,effects,layouts,strings,funcs)?;
        vb::set_pass("initialization");
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::{apply_bits,first_bit,Successors};

    #[test]
    fn compact_successors_preserve_order_and_mutable_label_resolution() {
        for edges in [vec![],vec![7],vec![9,2],vec![7,3,7,10],(0..100).collect()] {
            let mut compact=Successors::from_slice(&edges);
            assert_eq!(compact.as_slice(),edges);
            for edge in compact.as_mut_slice() {*edge+=1;}
            assert_eq!(compact.as_slice(),edges.iter().map(|v|v+1).collect::<Vec<_>>());
        }
    }

    #[test]
    fn word_masks_match_independent_bit_by_bit_model() {
        let patterns=[0, u64::MAX, 0xaaaaaaaaaaaaaaaa, 0x5555555555555555, 0x8000000000000001];
        for pattern in patterns {
            for base in 0..=192 {for count in 0..=192-base {
                let original=[pattern,pattern.rotate_left(17),!pattern];
                for wanted in [false,true] {
                    let expected=(base..base+count).find(|bit|((original[bit/64]>>(bit%64))&1!=0)==wanted);
                    assert_eq!(first_bit(&original,base,count,wanted),expected,"base={base}, count={count}, wanted={wanted}");
                    let mut actual=original;let mut reference=original;
                    apply_bits(&mut actual,base,count,wanted);
                    for bit in base..base+count {if wanted {reference[bit/64]|=1u64<<(bit%64);}else{reference[bit/64]&=!(1u64<<(bit%64));}}
                    assert_eq!(actual,reference,"base={base}, count={count}, wanted={wanted}");
                }
            }}
        }
    }
}
