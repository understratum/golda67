//! Bounded abstract execution plans for straight-line memory and result-only
//! branches. Value IDs are snapshots,
//! not symbolic reads deferred until the end of a call. Unsupported forms have
//! no plan; the caller retains the conservative effects/loan fallback.
use crate::{ast::*,diag::Diagnostic,sir_verify::expr_children,stdlib::StdFn,verifier_budget as vb};
use std::collections::{HashMap,VecDeque};
const MAX_OPS:usize=512;
#[derive(Clone,Debug)]
pub(crate) enum Op {Input(usize),Clean,Join(usize,usize),Load(usize),Store(usize,usize),FieldLoad(usize,usize),FieldStore(usize,usize,usize),RawLen(usize),Erase(usize),Number(i64),WordLoad(usize,usize,u8),WordStore(usize,usize,usize,u8)}
#[derive(Clone,Debug)]
pub(crate) struct Contract {pub ops:Vec<Op>,pub result:usize,pub writes:bool}
fn error()->Diagnostic{Diagnostic::error("E0901","parameter-contract work budget exceeded",crate::span::Span::new(0,0),"unproved interprocedural parameter contract")}
fn charge(fuel:&mut usize,n:usize)->Result<(),Diagnostic>{vb::charge_work(n,crate::span::Span::new(0,0))?;*fuel=fuel.checked_sub(n).ok_or_else(error)?;Ok(())}
fn spend(fuel:&mut usize)->Result<(),Diagnostic>{vb::charge_nodes(1,crate::span::Span::new(0,0))?;charge(fuel,1)}
enum ExprTask<'a>{Enter(&'a SirExpr,bool),Exit(&'a SirExpr,usize,bool)}
struct Builder<'a,'b>{env:Vec<Option<usize>>,aggregates:HashMap<usize,Vec<usize>>,ops:Vec<Op>,writes:bool,known:&'b HashMap<&'a str,Contract>,fuel:&'b mut usize,expr_tasks:Vec<ExprTask<'a>>,expr_values:Vec<usize>,remap:Vec<usize>}
impl<'a,'b> Builder<'a,'b>{
    fn emit(&mut self,op:Op)->Option<usize>{if vb::charge_work(1,crate::span::Span::new(0,0)).is_err(){return None;}if self.ops.len()==MAX_OPS{return None;}let id=self.ops.len();self.ops.push(op);Some(id)}
    fn pack(&mut self,fields:Vec<usize>)->Option<usize>{
        let mut value=self.emit(Op::Clean)?;for &field in &fields{value=self.emit(Op::Join(value,field))?;}
        // A fresh ID even for zero/one-field values: never attach a mutable
        // aggregate shape to an Input or another value's identity.
        self.aggregates.insert(value,fields);Some(value)
    }
    fn join(&mut self,a:usize,b:usize)->Option<usize>{
        if a==b{return Some(a);}
        if let Some((x,y))=self.aggregates.get(&a).cloned().zip(self.aggregates.get(&b).cloned()){
            if x.len()==y.len(){let mut fields=Vec::with_capacity(x.len());for (a,b) in x.into_iter().zip(y){fields.push(self.join(a,b)?);}return self.pack(fields);}
        }
        self.emit(Op::Join(a,b))
    }
    fn expr(&mut self,e:&'a SirExpr,write_call:bool)->Result<Option<usize>,Diagnostic>{
        // The most common roots need no traversal stack; charge the same node
        // budget as Enter would, and still resolve the exact local snapshot.
        match e{
            SirExpr::Var(s)=>{spend(self.fuel)?;return Ok(self.env[*s]);}
            SirExpr::Int(n)=>{spend(self.fuel)?;return Ok(self.emit(Op::Number(*n)));}
            SirExpr::FloatBits(_)|SirExpr::Bool(_)=>{spend(self.fuel)?;return Ok(self.emit(Op::Clean));}
            _=>{},
        }
        // No recursive expr invocation occurs: retain bounded scratch capacity
        // across statements without allowing values or AST references to leak.
        let mut tasks=std::mem::take(&mut self.expr_tasks);tasks.clear();tasks.push(ExprTask::Enter(e,write_call));
        let mut values=std::mem::take(&mut self.expr_values);values.clear();
        while let Some(task)=tasks.pop(){match task{
            ExprTask::Enter(e,allow_write)=>{
                spend(self.fuel)?;
                use SirExpr::*;
                if !matches!(e,Int(_)|FloatBits(_)|Bool(_)|Var(_)|Unary {..}|Binary {..}|FloatBin {..}|Fma {..}|
                    Popcnt(_)|Tzcnt(_)|Lzcnt(_)|Bswap(_)|Rotl(..)|Rotr(..)|Abs(_)|Min(..)|Max(..)|Clamp(..)|AndNot(..)|Blsr(_)|Blsi(_)|Select {..}|FieldLoad {..}|StructLit {..}|Lea {..}|ClosedFormLinearSum {..}|ClosedFormSquareSum {..}|ClosedFormXorZeroToN {..}|StdCall {..}|Call {..}){return Ok(None);}
                if !allow_write&&matches!(e,StructLit {..}){return Ok(None);}
                let children=expr_children(e);
                if children.len()+tasks.len()+1>MAX_OPS{return Ok(None);}
                tasks.push(ExprTask::Exit(e,children.len(),allow_write));
                // Sibling writer calls are deliberately unsupported: backend
                // argument-evaluation orders differ. Pure reads can commute.
                for c in children.rev(){tasks.push(ExprTask::Enter(c,false));}
            }
            ExprTask::Exit(e,n,allow_write)=>{
                // Borrow the operand stack: split_off allocated a Vec for
                // every non-leaf expression despite no operand escaping here.
                let start=values.len()-n;let args=&values[start..];
                let out=match e{
                    SirExpr::Int(n)=>self.emit(Op::Number(*n)),
                    SirExpr::FloatBits(_)|SirExpr::Bool(_)=>self.emit(Op::Clean),
                    SirExpr::Var(s)=>self.env[*s],
                    SirExpr::FieldLoad {base_slot,offset_slots}=>self.env[*base_slot].and_then(|id|self.aggregates.get(&id)).and_then(|fields|fields.get(*offset_slots)).copied(),
                    SirExpr::StructLit {slot,..}=>{let value=self.pack(args.to_vec());self.env[*slot]=value;value},
                    SirExpr::Call {func_name,..}=>{
                        let Some(c)=self.known.get(func_name.as_str()) else{return Ok(None);};
                        if c.writes&&!allow_write{return Ok(None);}
                        // Inline the already checked plan with a fresh value-ID
                        // map. IDs from another function are never reused raw.
                        let mut remap=std::mem::take(&mut self.remap);remap.clear();remap.reserve(c.ops.len());
                        for op in &c.ops{
                            spend(self.fuel)?;
                            let id=match *op{
                                Op::Input(i)=>args.get(i).copied(),Op::Clean=>self.emit(Op::Clean),
                                Op::WordLoad(a,i,w)=>self.emit(Op::WordLoad(remap[a],remap[i],w)),Op::WordStore(a,i,b,w)=>self.emit(Op::WordStore(remap[a],remap[i],remap[b],w)),
                                Op::FieldLoad(a,i)=>{let source=remap[a];if let Some(fields)=self.aggregates.get(&source){fields.get(i).copied()}else{self.emit(Op::FieldLoad(source,i))}},
                                Op::FieldStore(a,i,b)=>self.emit(Op::FieldStore(remap[a],i,remap[b])),Op::RawLen(a)=>self.emit(Op::RawLen(remap[a])),Op::Erase(a)=>self.emit(Op::Erase(remap[a])),Op::Number(n)=>self.emit(Op::Number(n)),
                                Op::Join(a,b)=>self.join(remap[a],remap[b]),
                                Op::Load(a)=>self.emit(Op::Load(remap[a])),
                                Op::Store(a,b)=>self.emit(Op::Store(remap[a],remap[b])),
                            };
                            let Some(id)=id else{return Ok(None);};remap.push(id);
                        }
                        self.writes|=c.writes;let result=remap[c.result];self.remap=remap;Some(result)
                    }
                    SirExpr::StdCall {func,..}=>match func{
                        StdFn::SretStore {field} if allow_write=>{self.writes=true;self.emit(Op::FieldStore(args[0],*field,args[1]))},
                        StdFn::SharedRead {..}|StdFn::SliceSum {..}=>self.emit(Op::Load(args[0])),
                        StdFn::SliceGet {elem_size,..}=>self.emit(Op::WordLoad(args[0],args[1],*elem_size)),
                        StdFn::AtomicLoad=>self.emit(Op::WordLoad(args[0],args[1],8)),
                        StdFn::BufRead|StdFn::DmaRead=>{let Some(load)=self.emit(Op::WordLoad(args[0],args[1],8)) else{return Ok(None);};self.join(load,args[2])},
                        StdFn::SliceSet {..}|StdFn::BufWrite|StdFn::DmaWrite|StdFn::AtomicStore if allow_write=>{
                            self.writes=true;let width=if let StdFn::SliceSet {elem_size,..}=func{*elem_size}else{8};self.emit(Op::WordStore(args[0],args[1],args[2],width))
                        }
                        StdFn::BufFill if allow_write=>{self.writes=true;self.emit(Op::Store(args[0],args[3]))},
                        StdFn::FreeBuf|StdFn::DmaFree if allow_write=>{self.writes=true;self.emit(Op::Clean)},
                        StdFn::SliceFromBuf|StdFn::DmaSubmit|StdFn::DmaComplete=>Some(args[0]),
                        StdFn::FatPtrRawLen=>self.emit(Op::RawLen(args[0])),
                        StdFn::BlackBox|StdFn::FatPtrRawPtr=>Some(args[0]),
                        StdFn::FatPtrMake|
                        StdFn::SliceSubslice {..}|StdFn::SliceLen|StdFn::StrLen|StdFn::StrSlice|
                        StdFn::BufLen|StdFn::Len|StdFn::FloatToBits|StdFn::BitsToFloat|
                        StdFn::IntToFloat|StdFn::FloatToInt|StdFn::WrappingAdd|StdFn::WrappingMul|
                        StdFn::Abs|StdFn::Min|StdFn::Max|StdFn::Clamp=>{
                            let mut id=args[0];for &b in &args[1..]{let Some(join)=self.join(id,b) else{return Ok(None);};id=join;}Some(id)
                        }
                        _=>return Ok(None),
                    },
                    _=>{
                        let Some((&first,rest))=args.split_first() else{return Ok(None);};
                        let mut id=first;for &b in rest{let Some(join)=self.join(id,b) else{return Ok(None);};id=join;}self.emit(Op::Erase(id))
                    }
                };
                let Some(id)=out else{return Ok(None);};values.truncate(start);values.push(id);
            }
        }}
        let result=values.pop();self.expr_tasks=tasks;self.expr_values=values;Ok(result)
    }
}
fn extract<'a>(f:&'a SirFunc,known:&HashMap<&'a str,Contract>,fuel:&mut usize)->Result<Option<Contract>,Diagnostic>{
    if f.locals.len()>1024||f.body.len()>MAX_OPS{return Ok(None);}
    if f.params.len()>63||f.params.iter().any(|(_,t,_)|matches!(t,Type::Array(..)|Type::I64x4|Type::F64x4)){return Ok(None);}
    let mut b=Builder {env:vec![None;f.locals.len()],aggregates:HashMap::new(),ops:Vec::new(),writes:false,known,fuel,expr_tasks:Vec::new(),expr_values:Vec::new(),remap:Vec::new()};
    for (i,(_,ty,slot)) in f.params.iter().enumerate(){
        let Some(input)=b.emit(Op::Input(i))else{return Ok(None);};
        b.env[*slot]=if matches!(ty,Type::Struct(_)){
            if f.locals[*slot].qword_count>MAX_OPS{return Ok(None);}let mut fields=Vec::new();for index in 0..f.locals[*slot].qword_count{let Some(id)=b.emit(Op::FieldLoad(input,index))else{return Ok(None);};fields.push(id);}b.pack(fields)
        }else{Some(input)};
    }
    enum Task<'a>{Stmt(&'a SirStmt),ArmDone {remaining:VecDeque<&'a [SirStmt]>,incoming:Vec<Option<usize>>,merged:Option<Vec<Option<usize>>>}}
    let mut tasks:Vec<_>=f.body.iter().rev().map(Task::Stmt).collect();let mut active=true;let mut returns=Vec::new();let mut branches=false;
    while let Some(task)=tasks.pop(){match task{
        Task::Stmt(s)=>{
            spend(b.fuel)?;if !active{continue;}
            let arms:Option<Vec<&[SirStmt]>>=match s{
                SirStmt::Expr(e)=>{if b.expr(e,true)?.is_none(){return Ok(None);}None},
                SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>{
                    if matches!(f.locals[*slot].ty,Type::Array(..)|Type::I64x4|Type::F64x4){return Ok(None);}
                    let Some(value)=b.expr(init,true)? else{return Ok(None);};b.env[*slot]=Some(value);None
                }
                SirStmt::FieldAssign {base_slot,offset_slots,val}=>{
                    let Some(value)=b.expr(val,true)?else{return Ok(None);};
                    let Some(mut fields)=b.env[*base_slot].and_then(|id|b.aggregates.get(&id)).cloned()else{return Ok(None);};
                    if *offset_slots>=fields.len(){return Ok(None);}fields[*offset_slots]=value;
                    let Some(value)=b.pack(fields)else{return Ok(None);};b.env[*base_slot]=Some(value);None
                },
                SirStmt::Return(e)=>{
                    let value=if let Some(e)=e{b.expr(e,true)?}else{b.emit(Op::Clean)};
                    let Some(value)=value else{return Ok(None);};returns.push(value);active=false;None
                }
                SirStmt::If {cond,then_body,else_body}=>{
                    if b.expr(cond,false)?.is_none(){return Ok(None);}Some(vec![then_body,else_body])
                }
                SirStmt::Switch {scrut,cases,default_body}=>{
                    if b.expr(scrut,false)?.is_none(){return Ok(None);}
                    if cases.len()>=64{return Ok(None);}
                    let mut arms:Vec<&[SirStmt]>=cases.iter().map(|(_,body)|body.as_slice()).collect();arms.push(default_body);Some(arms)
                }
                _=>return Ok(None),
            };
            if let Some(arms)=arms{
                branches=true;
                let mut remaining:VecDeque<_>=arms.into();let first=remaining.pop_front().unwrap();
                if tasks.len()+first.len()+1>MAX_OPS{return Ok(None);}charge(b.fuel,b.env.len())?;
                tasks.push(Task::ArmDone {remaining,incoming:b.env.clone(),merged:None});tasks.extend(first.iter().rev().map(Task::Stmt));
            }
        }
        Task::ArmDone {mut remaining,incoming,mut merged}=>{
            charge(b.fuel,b.env.len().max(1))?;
            if active{
                if let Some(previous)=&mut merged{
                    for (i,a) in previous.iter_mut().enumerate(){
                        let value=b.env[i];
                        *a=match (*a,value){(Some(x),Some(y))=>{let Some(id)=b.join(x,y) else{return Ok(None);};Some(id)},_=>None};
                    }
                }else{merged=Some(b.env.clone());}
            }
            if let Some(next)=remaining.pop_front(){
                if tasks.len()+next.len()+1>MAX_OPS{return Ok(None);}
                b.env=incoming.clone();active=true;tasks.push(Task::ArmDone {remaining,incoming,merged});tasks.extend(next.iter().rev().map(Task::Stmt));
            }else{active=merged.is_some();b.env=merged.unwrap_or(incoming);}
        }
    }}
    // Every continuing path needs an explicit return; no fabricated empty result
    // for unsupported fallthrough, loops, CFG, or unresolved recursive callees.
    if active{return Ok(None);}
    let Some((&first,rest))=returns.split_first() else{return Ok(None);};let mut result=first;
    for &id in rest{let Some(join)=b.join(result,id) else{return Ok(None);};result=join;}

    // Do not speculate memory accesses from mutually exclusive branches (e.g.
    // an inactive ADT arm may contain a null pointer). Result-only branches can
    // join snapshots; conditional memory needs a guarded plan, not eager loads.
    if branches&&b.ops.iter().any(|op|matches!(op,Op::Load(_)|Op::Store(..)|Op::FieldStore(..)|Op::WordStore(..)|Op::WordLoad(..))){return Ok(None);}
    if b.ops.iter().filter(|op|matches!(op,Op::Store(..)|Op::FieldStore(..)|Op::WordStore(..))).count()>64{return Ok(None);}
    Ok(Some(Contract {ops:b.ops,result,writes:b.writes}))
}
/// Resolve acyclic composition in any function-directory order. Recursive SCCs
/// do not acquire a contract merely by assuming their own summary is empty.
pub(crate) fn analyze<'a>(p:&'a CompiledProgram,max_work:usize,callers:&[Vec<usize>])->Result<HashMap<&'a str,Contract>,Diagnostic>{
    // Reuse the exhaustive effect traversal's reverse-call graph. It includes
    // every dependency the old plan-only scan collected (and unsupported CFG
    // forms too). No body, mutation, or callee validation is omitted.
    let mut fuel=max_work;
    let mut known=HashMap::new();let mut queue:VecDeque<_>=(0..p.funcs.len()).collect();let mut queued=vec![true;p.funcs.len()];
    while let Some(fi)=queue.pop_front(){
        queued[fi]=false;if known.contains_key(p.funcs[fi].name.as_str()){continue;}
        spend(&mut fuel)?;
        if let Some(c)=extract(&p.funcs[fi],&known,&mut fuel)?{
            known.insert(p.funcs[fi].name.as_str(),c);
            for &caller in &callers[fi]{spend(&mut fuel)?;if !queued[caller]{queued[caller]=true;queue.push_back(caller);}}
        }
    }Ok(known)
}

#[cfg(test)]
fn analyze_standalone(p:&CompiledProgram,max_work:usize)->Result<HashMap<&str,Contract>,Diagnostic>{
    let directory:HashMap<_,_>=p.funcs.iter().enumerate().map(|(i,f)|(f.name.as_str(),i)).collect();
    let mut callers=vec![Vec::new();p.funcs.len()];let mut fuel=max_work;
    // Test-only independent dependency builder, retained to exercise plan
    // resolution without reusing the production effects scanner.
    for (fi,f) in p.funcs.iter().enumerate(){
        let mut statements:Vec<_>=f.body.iter().collect();let mut expressions=Vec::new();
        while let Some(s)=statements.pop(){spend(&mut fuel)?;match s{
            SirStmt::Expr(e)|SirStmt::Let {init:e,..}|SirStmt::Assign {val:e,..}|SirStmt::Return(Some(e))=>expressions.push(e),
            SirStmt::If {cond,then_body,else_body}=>{expressions.push(cond);statements.extend(then_body);statements.extend(else_body);}
            SirStmt::Switch {scrut,cases,default_body}=>{expressions.push(scrut);for (_,body) in cases{statements.extend(body);}statements.extend(default_body);}
            // These forms have no contract in this stage, hence no extraction
            // retry is needed even if their nested callees become available.
            _=>{},
        }}
        while let Some(e)=expressions.pop(){spend(&mut fuel)?;if let SirExpr::Call {func_name,..}=e{callers[directory[func_name.as_str()]].push(fi);}expressions.extend(expr_children(e));}
    }
    analyze(p,fuel,&callers)
}

#[cfg(test)]
mod tests{
    use super::*;
    fn f(body:Vec<SirStmt>)->SirFunc{SirFunc {name:"f".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,locals:vec![],body,span:crate::span::Span::new(0,0)}}
    #[test]
    fn extraction_exhaustion_and_unknown_syntax_are_not_empty_certificates(){
        let q=f(vec![SirStmt::Return(Some(SirExpr::Int(7)))]);assert!(extract(&q,&HashMap::new(),&mut 0).is_err());
        let c=extract(&q,&HashMap::new(),&mut 10).unwrap().unwrap();assert!(matches!(c.ops[c.result],Op::Number(7)));
        assert!(extract(&f(vec![SirStmt::Return(Some(SirExpr::StrId(0)))]),&HashMap::new(),&mut 10).unwrap().is_none());
    }
    #[test]
    fn store_limit_never_returns_a_truncated_plan(){
        let slice=Type::Slice {elem:Box::new(Type::int()),mutable:true};
        let store=SirStmt::Expr(SirExpr::StdCall {func:StdFn::SliceSet {elem_size:8,is_f32:false},args:vec![SirExpr::Var(0),SirExpr::Int(0),SirExpr::Int(7)]});
        let mut q=f(vec![store;64]);q.ret_ty=Type::Void;q.params=vec![("p".into(),slice.clone(),0)];q.locals=vec![LocalSlot {name:"p".into(),ty:slice,qword_count:2}];q.body.push(SirStmt::Return(None));
        assert_eq!(extract(&q,&HashMap::new(),&mut 1000).unwrap().unwrap().ops.iter().filter(|op|matches!(op,Op::Store(..)|Op::FieldStore(..)|Op::WordStore(..))).count(),64);
        q.body.insert(0,q.body[0].clone());assert!(extract(&q,&HashMap::new(),&mut 1000).unwrap().is_none());
    }
    #[test]
    fn recursion_and_exponential_composition_do_not_fabricate_certificates(){
        fn wrapper(name:String,callee:String)->SirFunc{
            let call=||SirExpr::Call {func_name:callee.clone(),args:vec![SirExpr::Var(0)]};
            SirFunc {name,params:vec![("a".into(),Type::int(),0)],ret_ty:Type::int(),is_pure:false,is_async:false,
                locals:vec![LocalSlot {name:"a".into(),ty:Type::int(),qword_count:1}],
                body:vec![SirStmt::Return(Some(SirExpr::Binary {op:BinOp::Add,lhs:Box::new(call()),rhs:Box::new(call()),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()}))],span:crate::span::Span::new(0,0)}
        }
        let mut leaf=wrapper("leaf".into(),"leaf".into());
        leaf.body=vec![SirStmt::Return(Some(SirExpr::Binary {op:BinOp::Add,lhs:Box::new(SirExpr::Var(0)),rhs:Box::new(SirExpr::Int(1)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()}))];
        let mut p=CompiledProgram {funcs:vec![leaf],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()};
        for n in 1..12{p.funcs.push(wrapper(format!("w{n}"),if n==1{"leaf".into()}else{format!("w{}",n-1)}));}
        p.funcs.reverse();p.funcs.push(wrapper("recursive".into(),"recursive".into()));
        let plans=analyze_standalone(&p,100_000).unwrap();assert!(plans.contains_key("leaf"));assert!(!plans.contains_key("w11"));assert!(!plans.contains_key("recursive"));
        for c in plans.values(){assert!(c.ops.len()<=MAX_OPS);for (i,op) in c.ops.iter().enumerate(){match op{Op::Join(a,b)|Op::Store(a,b)=>assert!(*a<i&&*b<i),Op::Load(a)=>assert!(*a<i),_=>{}}}}
    }
    #[test]
    fn environment_and_pending_work_limits_retain_fallback(){
        let mut q=f(vec![SirStmt::Return(Some(SirExpr::Int(7)))]);
        q.locals=vec![LocalSlot {name:"unused".into(),ty:Type::int(),qword_count:1};1025];
        assert!(extract(&q,&HashMap::new(),&mut 100_000).unwrap().is_none());q.locals.clear();
        q.body=vec![SirStmt::Expr(SirExpr::Int(0));MAX_OPS];q.body.push(SirStmt::Return(Some(SirExpr::Int(0))));
        assert!(extract(&q,&HashMap::new(),&mut 100_000).unwrap().is_none());
    }

}
