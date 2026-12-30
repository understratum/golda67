//! Context-instantiated, guarded byte/descriptor contracts. Graphs are derived
//! from the current validated bodies, never from frontend purity annotations.
//! May inputs join, definite byte effects intersect; reads are checked only on
//! converged states. Recursive relations distinguish the bottom (no returning
//! execution discovered) from a clean return; may payloads union and returning
//! byte postconditions intersect. Write-only SRET backing is alpha-renamed,
//! while input aliases, heap state and guards remain part of the relation key.
//! Distinct contexts unfold under shared depth/work/state budgets; exhaustion
//! requires a conservative fallback or diagnostic, never an empty proof.
use crate::{ast::*,diag::Diagnostic,stdlib::StdFn,sir_descriptors::Descriptor,sir_byte_masks::{Layout,Facts},verifier_budget as vb};
use std::collections::{HashMap,HashSet,VecDeque};

#[derive(Clone,Copy,Default,PartialEq,Eq)]
pub(crate) struct Argument {pub descriptor:Option<Descriptor>,pub number:Option<i64>,pub length_token:Option<usize>,pub unproved:bool,pub aggregate:Option<usize>,pub loans:u128,pub shared:u128,pub objects:u128,pub invalid:bool,pub length_dirty:bool,pub length_objects:u128,pub length_loans:u128,pub length_shared:u128,pub storage:Option<usize>}
impl Argument {
    pub(crate) fn join(self,b:Self)->Self {Self {length_loans:self.length_loans|b.length_loans,length_shared:self.length_shared|b.length_shared,length_objects:self.length_objects|b.length_objects,length_dirty:self.length_dirty||b.length_dirty,loans:self.loans|b.loans,shared:self.shared|b.shared,objects:self.objects|b.objects|self.descriptor.map_or(0,|d|d.object)|b.descriptor.map_or(0,|d|d.object),invalid:self.invalid||b.invalid,storage:if self.storage==b.storage{self.storage}else{None},descriptor:match(self.descriptor,b.descriptor){(Some(a),Some(b))=>a.merge(b),_=>None},number:if self.number==b.number{self.number}else{None},length_token:if self.length_token==b.length_token{self.length_token}else{None},unproved:self.unproved||b.unproved||(self.storage!=b.storage)||(self.descriptor.is_some()!=b.descriptor.is_some())||(self.aggregate.is_some()!=b.aggregate.is_some()),aggregate:if self.aggregate==b.aggregate{self.aggregate}else{None}}}
    fn constrain(mut self,ty:&Type)->Self {
        if let Some(d)=&mut self.descriptor {match ty {
            Type::Slice {mutable,..}=>d.writable&=*mutable,
            Type::Ref(_)=>d.writable=false,
            Type::Str=>{d.writable=false;d.stride=Some(1);d.encoding=crate::sir_descriptors::Encoding::Bytes;d.bytes=d.len;},
            _=>{},
        }}self
    }
    fn widen(&mut self){if self.aggregate.take().is_some(){self.unproved=true;}self.number=None;self.length_token=None;if let Some(d)=&mut self.descriptor{d.offset=None;d.bytes=None;d.len=None;d.token=None;}}
}
#[derive(Clone,Copy)]
enum Op<'a>{Nop,Eval(&'a SirExpr),Bind(usize,&'a SirExpr),FieldStore(usize,usize,&'a SirExpr),Branch(&'a SirExpr),Switch(&'a SirExpr,&'a [(Vec<i64>,Vec<SirStmt>)]),Return(Option<&'a SirExpr>),RangeInit(usize,usize,&'a SirExpr,&'a SirExpr),RangeTest(usize,usize),Step(usize),Tail(&'a [SirExpr])}
struct Node<'a>{op:Op<'a>,next:Vec<usize>}
struct Graph<'a>{f:&'a SirFunc,nodes:Vec<Node<'a>>,entry:usize,slots:usize}
#[derive(Default)]
pub(crate) struct Contracts<'a>{graphs:HashMap<&'a str,Graph<'a>>,strings:&'a [String],structs:HashMap<&'a str,&'a StructDef>,readonly:HashSet<&'a str>}
fn memory_type(t:&Type)->bool{matches!(t,Type::Struct(_)|Type::OwnedBuf|Type::MappedPages|Type::DmaBuf|Type::DmaInFlight|Type::Sret(_)|Type::Slice {..}|Type::Str|Type::Ref(_))}
fn supported_type(t:&Type)->bool{matches!(t,Type::Struct(_)|Type::OwnedBuf|Type::MappedPages|Type::DmaBuf|Type::DmaInFlight|Type::AbiWord {..}|Type::Sret(_)|Type::Int(_)|Type::BitInt {..}|Type::Bool|Type::Float(_)|Type::F32|Type::Enum(_)|Type::Void|Type::Slice {..}|Type::Str|Type::Ref(_))}
// Prove the common partition `s.slice(0,k), s.slice(k,len(s))` without
// assuming anything about k. Both primitives clamp to the same base length;
// all repeated operands are side-effect-free locals evaluated without writes.
fn is_adjacent_partition(left:&SirExpr,right:&SirExpr)->bool {
    let SirExpr::StdCall {func:StdFn::SliceSubslice {elem_size:lw},args:l}=left else{return false};
    let SirExpr::StdCall {func:StdFn::SliceSubslice {elem_size:rw},args:r}=right else{return false};
    if lw!=rw || l.len()!=3 || r.len()!=3 {return false;}
    let (SirExpr::Var(base),SirExpr::Int(0),SirExpr::Var(split))=(&l[0],&l[1],&l[2]) else{return false};
    let (SirExpr::Var(other),SirExpr::Var(other_split),SirExpr::StdCall {func:StdFn::SliceLen|StdFn::Len,args:end})=(&r[0],&r[1],&r[2]) else{return false};
    base==other && split==other_split && matches!(end.as_slice(),[SirExpr::Var(s)] if s==base)
}
// The private pool dispatcher receives state/data views already checked at its
// call site. Its backend call trims the state sentinel, a subrange of the
// proven left partition; dynamic split lengths need not be encoded as offsets.
fn is_pool_runtime_backend_write(g:&Graph<'_>,func_name:&str,args:&[SirExpr])->bool{
    if g.f.name!="__std_mem_pool_runtime_pool_write"||!matches!(func_name,"__std_heap_ticket_pool_write"|"__std_heap_buddy_pool_write"|"__std_heap_ticket_arena_write"|"__std_heap_freelist_write"){return false;}
    let [SirExpr::StdCall {func:StdFn::SliceSubslice {..},args:state},SirExpr::Var(_),..]=args else{return false;};
    matches!(state.as_slice(),[SirExpr::Var(base),SirExpr::Int(1),SirExpr::StdCall {func:StdFn::SliceLen|StdFn::Len,args:end}] if matches!(end.as_slice(),[SirExpr::Var(end_base)] if end_base==base))
}
fn err(f:&SirFunc,msg:&str)->Diagnostic{Diagnostic::error("E0901",format!("memory contract in `{}`: lifetime/byte invariant: {msg}",f.name),f.span,"unproved guarded byte/descriptor contract")}
struct Builder<'a,'b>{f:&'a SirFunc,nodes:Vec<Node<'a>>,slots:usize,fuel:&'b mut usize}
impl<'a> Builder<'a,'_>{
    fn node(&mut self,op:Op<'a>,next:Vec<usize>)->Option<usize>{if vb::charge_node(crate::span::Span::new(0,0)).is_err(){return None;}*self.fuel=self.fuel.checked_sub(1)?;if self.nodes.len()>=4096{return None;}let n=self.nodes.len();self.nodes.push(Node {op,next});Some(n)}
    fn body(&mut self,body:&'a [SirStmt],mut next:usize,loops:Option<(usize,usize)>,depth:usize)->Option<usize>{
        if depth>128{return None;}
        for s in body.iter().rev(){next=match s{
            SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>self.node(Op::Bind(*slot,init),vec![next])?,
            SirStmt::FieldAssign {base_slot,offset_slots,val}=>self.node(Op::FieldStore(*base_slot,*offset_slots,val),vec![next])?,
            SirStmt::Expr(e)=>self.node(Op::Eval(e),vec![next])?,
            SirStmt::Return(e)=>self.node(Op::Return(e.as_ref()),vec![])?,
            SirStmt::If {cond,then_body,else_body}=>{let a=self.body(then_body,next,loops,depth+1)?;let b=self.body(else_body,next,loops,depth+1)?;self.node(Op::Branch(cond),vec![a,b])?},
            SirStmt::While {cond,body}=>{let h=self.node(Op::Branch(cond),vec![])?;let run=self.body(body,h,Some((next,h)),depth+1)?;self.nodes[h].next=vec![run,next];h},
            SirStmt::ForRange {iter_slot,start,end,body,..}=>{let bound=self.slots;self.slots+=1;let h=self.node(Op::RangeTest(*iter_slot,bound),vec![])?;let step=self.node(Op::Step(*iter_slot),vec![h])?;let run=self.body(body,step,Some((next,step)),depth+1)?;self.nodes[h].next=vec![run,next];self.node(Op::RangeInit(*iter_slot,bound,start,end),vec![h])?},
            SirStmt::Break|SirStmt::Continue=>{let(done,step)=loops?;self.node(Op::Nop,vec![if matches!(s,SirStmt::Break){done}else{step}])?},
            SirStmt::Switch {scrut,cases,default_body}=>{let mut successors=vec![self.body(default_body,next,loops,depth+1)?];for(_,b)in cases{successors.push(self.body(b,next,loops,depth+1)?);}self.node(Op::Switch(scrut,cases),successors)?},
            SirStmt::CfgGraph {entry,blocks}=>{
                let mut labels=Vec::new();for _ in blocks{labels.push(self.node(Op::Nop,vec![])?);}
                for(i,b)in blocks.iter().enumerate(){let term=match &b.term{
                    SirCfgTerm::Jump(j)=>labels[*j],SirCfgTerm::ExitCfg=>next,
                    SirCfgTerm::Return(e)=>self.node(Op::Return(e.as_ref()),vec![])?,
                    SirCfgTerm::Branch {cond,then_bb,else_bb}=>self.node(Op::Branch(cond),vec![labels[*then_bb],labels[*else_bb]])?,
                };let body=self.body(&b.stmts,term,loops,depth+1)?;self.nodes[labels[i]].next=vec![body];}labels[*entry]
            },
            SirStmt::TailCallSelf {args}=>self.node(Op::Tail(args),vec![])?,
            _=>return None,
        };}Some(next)
    }
}
impl<'a> Contracts<'a>{
    #[cfg(test)]
    pub(crate) fn analyze(p:&'a CompiledProgram,fuel:usize)->Result<Self,Diagnostic>{
        Self::analyze_with_readonly(p,fuel,HashSet::new())
    }
    pub(crate) fn analyze_with_readonly(p:&'a CompiledProgram,mut fuel:usize,readonly:HashSet<&'a str>)->Result<Self,Diagnostic>{
        let mut graphs=HashMap::new();
        for f in &p.funcs{
            vb::charge_work(1,f.span)?;
            if !supported_type(&f.ret_ty)||f.locals.iter().any(|l|!supported_type(&l.ty))||f.params.iter().any(|(_,t,_)|!supported_type(t)){continue;}
            let mut b=Builder {f,nodes:Vec::new(),slots:f.locals.len(),fuel:&mut fuel};
            let end=b.node(Op::Return(None),vec![]);let entry=end.and_then(|end|b.body(&f.body,end,None,0));
            if let Some(entry)=entry{for n in &mut b.nodes{if matches!(n.op,Op::Tail(_)){n.next=vec![entry];}}graphs.insert(f.name.as_str(),Graph {f:b.f,nodes:b.nodes,entry,slots:b.slots});}
            if fuel==0{return Err(err(f,"graph construction budget exceeded"));}
        }Ok(Self {graphs,strings:&p.strings,structs:p.structs.iter().map(|s|(s.name.as_str(),s)).collect(),readonly})
    }
    fn has_linear_type(&self,ty:&Type)->bool{
        let mut pending=vec![ty];let mut seen=HashSet::new();
        while let Some(ty)=pending.pop(){
            if vb::charge_node(crate::span::Span::new(0,0)).is_err(){return true;}
            if ty.is_linear(){return true;}
            match ty {
                Type::Struct(name)=>if seen.insert(name.as_str()){
                    if let Some(def)=self.structs.get(name.as_str()){pending.extend(def.fields.iter().map(|(_,field)|field));}
                },
                Type::Array(elem,_)|Type::Slice {elem,..}=>pending.push(elem),
                _=>{},
            }
        }false
    }
    fn simple_nested_readonly(&self,g:&Graph<'_>)->bool{
        let scalar=|ty:&Type|matches!(ty,Type::Int(_)|Type::BitInt {..}|Type::Bool|Type::Float(_)|Type::F32|Type::Enum(_));
        if g.nodes.len()>64||!scalar(&g.f.ret_ty)||g.f.params.iter().any(|(_,ty,_)|!scalar(ty)){return false;}
        let mut stmts:Vec<_>=g.f.body.iter().collect();
        while let Some(stmt)=stmts.pop(){if vb::charge_node(crate::span::Span::new(0,0)).is_err(){return false;}match stmt{
            SirStmt::While {..}|SirStmt::ForRange {..}|SirStmt::TailCallSelf {..}|SirStmt::CfgGraph {..}=>return false,
            SirStmt::If {then_body,else_body,..}=>{stmts.extend(then_body);stmts.extend(else_body);}
            SirStmt::Switch {cases,default_body,..}=>{stmts.extend(default_body);for(_,body)in cases{stmts.extend(body);}}
            _=>{},
        }}
        for node in &g.nodes{
            let mut exprs=match node.op{
                Op::Eval(e)|Op::Bind(_,e)|Op::FieldStore(_,_,e)|Op::Branch(e)|Op::Return(Some(e))=>vec![e],
                Op::Switch(e,_)=>vec![e],
                Op::RangeInit(_,_,_,_)|Op::RangeTest(_,_)|Op::Step(_)|Op::Tail(_)=>return false,
                Op::Nop|Op::Return(None)=>Vec::new(),
            };
            while let Some(expr)=exprs.pop(){if vb::charge_node(crate::span::Span::new(0,0)).is_err(){return false;}if matches!(expr,SirExpr::Call {..}){return false;}exprs.extend(crate::sir_verify::expr_children(expr));}
        }true
    }
    #[cfg(test)]
    pub(crate) fn replay(&self,name:&str,args:&[Argument],layout:&Layout,bytes:&mut Facts,generations:&mut u128,check:bool,fuel:&mut usize)->Result<Option<Argument>,Diagnostic>{
        self.replay_fields(name,args,&[],layout,bytes,generations,&mut None,check,fuel)
    }
    #[cfg(test)]
    pub(crate) fn replay_fields(&self,name:&str,args:&[Argument],fields:&[Option<Vec<Argument>>],layout:&Layout,bytes:&mut Facts,generations:&mut u128,memory:&mut Option<crate::sir_loan_memory::Memory>,check:bool,fuel:&mut usize)->Result<Option<Argument>,Diagnostic>{
        self.replay_fields_with_aggregate(name,args,fields,layout,bytes,generations,memory,&mut None,check,fuel)
    }
    pub(crate) fn replay_fields_with_aggregate(&self,name:&str,args:&[Argument],fields:&[Option<Vec<Argument>>],layout:&Layout,bytes:&mut Facts,generations:&mut u128,memory:&mut Option<crate::sir_loan_memory::Memory>,aggregate_fields:&mut Option<Vec<Argument>>,check:bool,fuel:&mut usize)->Result<Option<Argument>,Diagnostic>{
        *aggregate_fields=None;
        let Some(g)=self.graphs.get(name)else{return Ok(None);};
        let mut run=Run {contracts:self,layout,fuel,active:Vec::new(),completed:Vec::new(),cache_bytes:0,state_bytes:0,aggregates:Vec::new(),aggregate_bytes:0,cycles:Vec::new(),cycle_bytes:0,cycle_changed:false,storage_ids:HashMap::new()};
        let mut state=Frame {reachable:true,locals:Vec::new(),bytes:bytes.clone(),generations:*generations,memory:memory.clone(),local_storage:HashMap::new()};
        let mut actual=args.to_vec();
        for (index,(_,ty,_)) in g.f.params.iter().enumerate(){if let Type::Struct(schema)=ty{
            let Some(Some(fields))=fields.get(index)else{return Ok(None);};actual[index]=run.pack(g.f,schema,fields.clone())?;
        }}
        // Solve may-loan/effect recurrence before checking reads. Recursive
        // return effects start at unreachable, never at a fictitious clean
        // return. Checked execution uses only a stable solution, never the
        // optimistic first unfolding; every reachable prefix read is checked.
        let input=state.clone();
        'solve: loop{
        let result=loop{
            run.cycle_changed=false;run.completed.clear();run.cache_bytes=0;state=input.clone();
            let Some(result)=run.call(g,&actual,&mut state,false)?else{return Ok(None);};
            if !run.cycle_changed{break result;}
        };
        let result=if check{
            run.completed.clear();run.cache_bytes=0;state=input.clone();run.cycle_changed=false;
            let Some(result)=run.call(g,&actual,&mut state,true)?else{return Ok(None);};
            if run.cycle_changed{continue 'solve;}result
        }else{result};
        if result.storage.is_some(){return Err(err(g.f,"nominal local capability cannot escape a replay frame"));}
        if let Some(id)=result.aggregate{*aggregate_fields=Some(run.aggregates.get(id).ok_or_else(||err(g.f,"missing aggregate return snapshot"))?.fields.clone());}
        *bytes=state.bytes;*generations=state.generations;*memory=state.memory;return Ok(Some(result));
        }
    }
}
#[derive(Clone)]
struct Frame {reachable:bool,local_storage:HashMap<usize,usize>,locals:Vec<Argument>,bytes:Facts,generations:u128,memory:Option<crate::sir_loan_memory::Memory>}
#[derive(Clone,PartialEq,Eq)]
struct Invocation<'a>{name:&'a str,args:Vec<Argument>,bytes:Facts,generations:u128,memory:Option<crate::sir_loan_memory::Memory>}
struct Completion<'a>{input:Invocation<'a>,result:Argument,output:Facts,generations:u128,memory:Option<crate::sir_loan_memory::Memory>,checked:bool}
struct Cycle<'a>{input:Invocation<'a>,result:Option<Argument>,bytes:Option<Facts>,memory:Option<crate::sir_loan_memory::Memory>,generations:u128,outputs:Vec<Vec<Argument>>,reachable:u128}
#[derive(PartialEq,Eq)]
struct Aggregate {schema:String,fields:Vec<Argument>}
struct Run<'a,'b,'c>{contracts:&'a Contracts<'b>,layout:&'c Layout,fuel:&'c mut usize,active:Vec<Invocation<'b>>,completed:Vec<Completion<'b>>,cache_bytes:usize,state_bytes:usize,aggregates:Vec<Aggregate>,aggregate_bytes:usize,cycles:Vec<Cycle<'b>>,cycle_bytes:usize,cycle_changed:bool,storage_ids:HashMap<(Vec<&'b str>,usize),usize>}
impl Run<'_,'_,'_>{
    fn projection<'d>(&self,input:&Invocation<'d>)->(Invocation<'d>,u128){
        let f=self.contracts.graphs[input.name].f;
        if !f.params.iter().any(|(_,t,_)|matches!(t,Type::Sret(_))){return (input.clone(),u128::MAX);}
        let mut out=input.clone();let mut reachable=1;
        for (a,(_,ty,_)) in out.args.iter_mut().zip(&f.params){if matches!(ty,Type::Sret(_)){*a=Argument::default();}else{reachable|=a.objects|a.length_objects|a.descriptor.map_or(0,|d|d.object);}}
        if let Some(memory)=&out.memory{loop{let mut more=reachable;for(i,c)in memory.cells.iter().enumerate(){if reachable&(1u128<<i)!=0{more|=c.summary.objects|c.summary.length_objects|c.summary.descriptor.map_or(0,|d|d.object);}}if more==reachable{break;}reachable=more;}}
        // Erasure is justified only for exclusive write-only destinations.
        // Two aliased output parameters still observe each other's last store;
        // an input alias can also observe those writes. Their alias relation is
        // part of the invocation, not an alpha-renamable implementation detail.
        let outputs:Vec<_>=input.args.iter().zip(&f.params).filter_map(|(a,(_,t,_))|matches!(t,Type::Sret(_)).then_some(*a)).collect();
        for (i,a) in outputs.iter().enumerate(){
            let objects=a.objects|a.length_objects|a.descriptor.map_or(0,|d|d.object);
            if a.unproved||a.invalid||objects&reachable!=0||(a.storage.is_none()&&objects.count_ones()!=1){return (input.clone(),u128::MAX);}
            for b in &outputs[..i]{
                let overlaps=match(a.storage,b.storage){
                    (Some(a),Some(b))=>a==b,
                    (None,None)=>objects&(b.objects|b.length_objects|b.descriptor.map_or(0,|d|d.object))!=0,
                    _=>false,
                };
                if overlaps{return (input.clone(),u128::MAX);}
            }
        }
        out.generations&=reachable;out.bytes=self.layout.project(&out.bytes,reachable);
        if let Some(memory)=&mut out.memory{memory.stack.clear();for(i,c)in memory.cells.iter_mut().enumerate(){if reachable&(1u128<<i)==0{*c=crate::sir_loan_memory::Cell::default();memory.dirty[i]=false;}}}
        (out,reachable)
    }
    fn equivalent(&self,a:&Invocation<'_>,b:&Invocation<'_>)->bool{if a.name!=b.name{return false;}self.projection(a).0==self.projection(b).0}
    fn output_bottom(&self,f:&SirFunc,index:usize)->Vec<Vec<Argument>>{
        f.params.iter().map(|(_,ty,_)|{let Type::Sret(name)=ty else{return Vec::new();};let fields=&self.contracts.structs[name.as_str()].fields;
            fields.iter().enumerate().map(|(field,(_,ty))|{
                if let Type::AbiWord {view,lane}=ty{let token=usize::MAX/2+index*262_145+field-usize::from(*lane);
                    if *lane==1{return Argument {length_token:Some(token),..Argument::default()};}
                    let (stride,encoding,bytes,len)=match view.as_ref(){Type::Ref(elem)=>(8,crate::sir_descriptors::Encoding::of(elem),Some(8),Some(1)),Type::Str=>(1,crate::sir_descriptors::Encoding::Bytes,None,None),Type::Slice {elem,..}=>(elem.byte_size(&[]) as u8,crate::sir_descriptors::Encoding::of(elem),None,None),_=>unreachable!()};
                    return Argument {descriptor:Some(Descriptor {object:0,offset:None,generation:None,bytes,len,stride:Some(stride),encoding,writable:false,token:Some(token)}),..Argument::default()};
                }Argument::default()
            }).collect()
        }).collect()
    }
    fn output_words(&self,input:&Invocation<'_>,memory:&Option<crate::sir_loan_memory::Memory>)->Vec<Vec<Argument>>{
        let f=self.contracts.graphs[input.name].f;
        f.params.iter().zip(&input.args).map(|((_,ty,_),a)|{let Type::Sret(name)=ty else{return Vec::new();};let n=self.contracts.structs[name.as_str()].fields.len();
            (0..n).map(|i|{if let Some(id)=a.storage{return memory.as_ref().and_then(|m|m.stack.get(&id)).and_then(|c|c.words.get(i)).copied().unwrap_or_default();}
                a.descriptor.and_then(|d|memory.as_ref().map(|m|m.load(d.object,d.offset.and_then(|n|n.checked_add(i as u64*8)),Some(8)))).unwrap_or_default()
            }).collect()
        }).collect()
    }
    fn spend(&mut self,f:&SirFunc,n:usize)->Result<(),Diagnostic>{vb::charge_work(n,f.span)?;*self.fuel=self.fuel.checked_sub(n).ok_or_else(||err(f,"replay work budget exceeded"))?;Ok(())}
    // Immutable, interned field snapshots: copies and cache keys cannot observe
    // later stores to the source local. No host address or caller slot identity
    // is used as an aggregate value identity.
    fn pack(&mut self,f:&SirFunc,schema:&str,fields:Vec<Argument>)->Result<Argument,Diagnostic>{
        if fields.len()>4096{return Err(err(f,"aggregate field snapshot budget exceeded"));}
        let cost=fields.len().checked_mul(std::mem::size_of::<Argument>()).and_then(|n|n.checked_add(schema.len()+64)).ok_or_else(||err(f,"aggregate snapshot size overflow"))?;
        for id in 0..self.aggregates.len(){self.spend(f,fields.len()+1)?;let a=&self.aggregates[id];if a.schema==schema&&a.fields==fields{return Ok(Argument {objects:fields.iter().fold(0,|n,a|n|a.objects|a.length_objects|a.descriptor.map_or(0,|d|d.object)),aggregate:Some(id),..Argument::default()});}}
        if self.aggregates.len()>=4096||self.aggregate_bytes.checked_add(cost).and_then(|n|n.checked_add(self.state_bytes)).and_then(|n|n.checked_add(self.cache_bytes)).and_then(|n|n.checked_add(self.cycle_bytes)).is_none_or(|n|n>32*1024*1024){return Err(err(f,"aggregate snapshot memory budget exceeded"));}
        self.aggregate_bytes+=cost;let id=self.aggregates.len();let objects=fields.iter().fold(0,|n,a|n|a.objects|a.length_objects|a.descriptor.map_or(0,|d|d.object));self.aggregates.push(Aggregate {schema:schema.into(),fields});Ok(Argument {objects,aggregate:Some(id),..Argument::default()})
    }
    fn join(&mut self,f:&SirFunc,a:Argument,b:Argument)->Result<Argument,Diagnostic>{
        if a.aggregate==b.aggregate{return Ok(a.join(b));}
        if let Some((x,y))=a.aggregate.zip(b.aggregate){
            let x=&self.aggregates[x];let y=&self.aggregates[y];
            if x.schema==y.schema&&x.fields.len()==y.fields.len(){
                let schema=x.schema.clone();let pairs:Vec<_>=x.fields.iter().copied().zip(y.fields.iter().copied()).collect();self.spend(f,pairs.len())?;
                let mut fields=Vec::with_capacity(pairs.len());for (a,b) in pairs{fields.push(self.join(f,a,b)?);}
                let mut result=self.pack(f,&schema,fields)?;result.unproved=a.unproved||b.unproved;result.invalid=a.invalid||b.invalid;return Ok(result);
            }
        }
        Ok(Argument {unproved:true,..a.join(b)})
    }
    // One frame lattice for CFG edges and expression-level control flow.
    // Payloads are may facts; initialized bytes and generations are must facts.
    fn merge_frame(&mut self,f:&SirFunc,a:&mut Frame,b:&Frame,widen:bool)->Result<bool,Diagnostic>{
        if !b.reachable{return Ok(false);}
        if !a.reachable{*a=b.clone();return Ok(true);}
        let mut changed=a.bytes.intersect(&b.bytes);
        for (&slot,&id) in &b.local_storage{
            if a.local_storage.get(&slot).is_some_and(|old|*old!=id){return Err(err(f,"inconsistent nominal backing identity at control-flow merge"));}
            changed|=a.local_storage.insert(slot,id)!=Some(id);
        }
        match (&mut a.memory,&b.memory){
            (Some(a),Some(b))=>changed|=a.join(b),
            (None,None)=>{},
            _=>return Err(err(f,"inconsistent payload-memory availability at control-flow merge")),
        }
        let live=a.generations&b.generations;changed|=live!=a.generations;a.generations=live;
        for(a,b)in a.locals.iter_mut().zip(&b.locals){let mut joined=self.join(f,*a,*b)?;if widen{joined.widen();}changed|=*a!=joined;*a=joined;}
        Ok(changed)
    }
    fn read(&self,f:&SirFunc,state:&Frame,a:Argument,relative:Option<u64>,count:Option<u64>,check:bool)->Result<(),Diagnostic>{
        if !check{return Ok(());}
        if let Some(id)=a.storage{let Some(cell)=state.memory.as_ref().and_then(|m|m.stack.get(&id))else{return Err(err(f,"missing nominal stack storage"));};
            let index=relative.filter(|n|n%8==0).and_then(|n|usize::try_from(n/8).ok());
            let valid=if count==Some(8){index.and_then(|i|cell.words.get(i)).is_some_and(|a|!a.invalid)}else{cell.words.iter().all(|a|!a.invalid)};
            return if valid{Ok(())}else{Err(err(f,"read before initialized valid nominal stack fields"))};
        }
        if a.invalid{return Err(err(f,"indirect read of an invalidated loan snapshot"));}if a.unproved{return Err(err(f,"indirect read lacks a checked descriptor"));}
        let Some(d)=a.descriptor else{return Err(err(f,"memory input lacks a checked descriptor"));};
        let(offset,count)=if relative.is_none(){(d.offset,if d.len.is_none(){None}else{d.bytes})}else{(d.offset.zip(relative).and_then(|(a,b)|a.checked_add(b)),count)};
        if count!=Some(0)&&d.object&!state.generations!=0{return Err(err(f,"retired descriptor generation"));}
        if !self.layout.initialized(&state.bytes,d.object,offset,count){return Err(err(f,"read before definite byte initialization"));}Ok(())
    }
    fn payload(&self,f:&SirFunc,state:&Frame,a:Argument,relative:Option<u64>,width:Option<u64>,check:bool)->Result<Argument,Diagnostic>{
        if let Some(id)=a.storage{let result=state.memory.as_ref().and_then(|m|m.stack.get(&id)).and_then(|c|relative.filter(|n|n%8==0).filter(|_|width==Some(8)).and_then(|n|c.words.get(n as usize/8))).copied().unwrap_or(Argument {invalid:true,..Argument::default()});if check&&result.invalid{return Err(err(f,"invalid nominal stack field payload"));}return Ok(result);}
        let Some(d)=a.descriptor else{return Ok(Argument {unproved:true,..Argument::default()});};
        let offset=d.offset.zip(relative).and_then(|(a,b)|a.checked_add(b));
        let mut result=state.memory.as_ref().map_or(Argument {unproved:true,..Argument::default()},|m|m.load(d.object,offset,width));
        if check&&result.invalid{return Err(err(f,"read of an invalidated indirect loan"));}
        if result.descriptor.is_some_and(|d|d.object&!state.generations!=0){result.invalid=true;if check{return Err(err(f,"loaded pointer has a retired generation"));}}
        Ok(result)
    }
    fn store_payload(&self,state:&mut Frame,a:Argument,relative:Option<u64>,width:Option<u64>,value:Argument,strong:bool){
        if let Some(id)=a.storage{if let Some(cell)=state.memory.as_mut().and_then(|m|m.stack.get_mut(&id)){if let Some(word)=relative.filter(|n|n%8==0).filter(|_|width==Some(8)).and_then(|n|cell.words.get_mut(n as usize/8)){*word=if strong{value}else{word.join(value)};}else{for word in &mut cell.words{*word=word.join(value);}}cell.summary=cell.words.iter().copied().reduce(Argument::join).unwrap_or_default();}return;}
        if let Some(d)=a.descriptor{if let Some(memory)=&mut state.memory{memory.store(d.object,d.offset.zip(relative).and_then(|(a,b)|a.checked_add(b)),width,value,strong);}}
    }
    fn write(&self,state:&mut Frame,a:Argument,relative:Option<u64>,count:Option<u64>){if a.storage.is_some(){return;}if !a.unproved{if let Some(d)=a.descriptor{self.layout.write(&mut state.bytes,d.object,d.offset.zip(relative).and_then(|(a,b)|a.checked_add(b)),count);}}}
    fn retire_inputs(f:&SirFunc,args:&[Argument],state:&mut Frame){for(a,(_,ty,_))in args.iter().zip(&f.params){if ty.is_linear(){if let Some(d)=a.descriptor{state.generations&=!d.object;state.bytes.retire_objects(d.object);if let Some(m)=&mut state.memory{m.retire(d.object);m.may_live=crate::sir_loan_memory::after_free(m.may_live,d.object);}}}}}
    fn full_input(&mut self,f:&SirFunc,a:Argument,state:&Frame,check:bool)->Result<(),Diagnostic>{
        if check&&a.invalid{return Err(err(f,"invalidated full-input loan snapshot"));}
        if let Some(id)=a.aggregate{let fields=self.aggregates[id].fields.clone();self.spend(f,fields.len()+1)?;for field in fields{self.full_input(f,field,state,check)?;}Ok(())}
        else if a.descriptor.is_some()||a.unproved{self.read(f,state,a,None,None,check)}else{Ok(())}
    }
    fn fallback_payload(&mut self,f:&SirFunc,a:Argument)->Result<Argument,Diagnostic>{
        let mut result=a;
        if let Some(id)=a.aggregate{let fields=self.aggregates[id].fields.clone();self.spend(f,fields.len()+1)?;for field in fields{result=result.join(self.fallback_payload(f,field)?);}}
        Ok(result)
    }
    fn fallback(&mut self,f:&SirFunc,args:&[Argument],state:&mut Frame,check:bool)->Result<Argument,Diagnostic>{
        for(a,(_,ty,_))in args.iter().zip(&f.params){if !matches!(ty,Type::Sret(_))&&(a.descriptor.is_some()||memory_type(ty)){if matches!(ty,Type::Struct(_))&&a.aggregate.is_none(){return Err(err(f,"aggregate fallback lacks a resolved field snapshot"));}if memory_type(ty)&&!matches!(ty,Type::Struct(_))&&a.descriptor.is_none(){self.read(f,state,*a,None,None,check)?;}else{self.full_input(f,*a,state,check)?;}}}
        let mut payload=Argument::default();for a in args{payload=payload.join(self.fallback_payload(f,*a)?);}
        if let Some(memory)=&state.memory{for cell in &memory.cells{payload=payload.join(self.fallback_payload(f,cell.summary)?);}}
        if check&&payload.invalid{return Err(err(f,"depth fallback may read an invalid indirect loan"));}
        if let Some(memory)=&mut state.memory{for a in args{if let Some(d)=a.descriptor{if d.writable{memory.store(d.object,None,None,payload,false);}}}}
        Self::retire_inputs(f,args,state);
        // No new definite writes and no pointer/numeric identity inferred from
        // loan-only summaries. An unproved address cannot be repacked or read.
        Ok(Argument {descriptor:None,number:None,length_token:None,aggregate:None,length_dirty:true,length_loans:payload.loans,length_shared:payload.shared,length_objects:payload.objects,unproved:memory_type(&f.ret_ty)||args.iter().any(|a|a.unproved||a.descriptor.is_some()),..payload})
    }
    // Interned snapshots are immutable cache keys. Retirement builds a new
    // snapshot per affected local; unrelated fields remain independently usable.
    fn retire_value(&mut self,f:&SirFunc,mut a:Argument,objects:u128)->Result<Argument,Diagnostic>{
        if (a.objects|a.length_objects|a.descriptor.map_or(0,|d|d.object))&objects==0{return Ok(a);}
        if let Some(id)=a.aggregate{
            let schema=self.aggregates[id].schema.clone();let fields=self.aggregates[id].fields.clone();self.spend(f,fields.len()+1)?;
            let mut retired=Vec::with_capacity(fields.len());for field in fields{retired.push(self.retire_value(f,field,objects)?);}
            a.aggregate=self.pack(f,&schema,retired)?.aggregate;
        }else{a.invalid=true;}Ok(a)
    }
    fn retire_locals(&mut self,f:&SirFunc,state:&mut Frame,objects:u128)->Result<(),Diagnostic>{
        if objects!=0{for a in &mut state.locals{*a=self.retire_value(f,*a,objects)?;}}Ok(())
    }
    // Abstract a changing numeric context only after several exact unfoldings.
    // The resulting invocation is re-executed and independently checked: this
    // is NOT equality between two different concrete guards. No descriptor,
    // provenance, metadata loan, alias, byte or generation fact is erased here.
    fn numeric_context(&mut self,g:&Graph<'_>,args:&[Argument],caller:&Frame)->Result<Option<Vec<Argument>>,Diagnostic>{
        // Preserve all previously exact shallow contexts. Widen only next to
        // the old unfolding boundary, not after an arbitrary small countdown.
        if self.active.len()<31||self.active.iter().filter(|a|a.name==g.f.name).count()<4{return Ok(None);}
        let input=Invocation {name:self.contracts.graphs.get_key_value(g.f.name.as_str()).unwrap().0,args:args.to_vec(),bytes:caller.bytes.clone(),generations:caller.generations,memory:caller.memory.clone()};
        for index in (0..self.active.len()).rev(){
            if self.active[index].name!=input.name{continue;}
            self.spend(g.f,args.len()+self.layout.words()+caller.memory.as_ref().map_or(0,|m|m.bytes()/std::mem::size_of::<Argument>())+1)?;
            let mut earlier=self.active[index].clone();let mut broader=input.clone();let mut changed=false;
            for ((a,b),(_,ty,_)) in earlier.args.iter_mut().zip(&mut broader.args).zip(&g.f.params){
                if matches!(ty,Type::Int(_)|Type::BitInt {..}|Type::Bool|Type::Enum(_))&&a.descriptor.is_none()&&b.descriptor.is_none()&&a.aggregate.is_none()&&b.aggregate.is_none()&&a.storage.is_none()&&b.storage.is_none()&&a.number!=b.number{
                    a.number=None;changed|=b.number.is_some();b.number=None;
                }
            }
            if changed&&self.equivalent(&earlier,&broader){return Ok(Some(broader.args));}
        }Ok(None)
    }
    fn call(&mut self,g:&Graph<'_>,args:&[Argument],caller:&mut Frame,check:bool)->Result<Option<Argument>,Diagnostic>{
        // Replay can instantiate a wrapper's otherwise external slice
        // parameters with caller-local ranges. Reject a proven overlap even
        // on a speculative reachable path; unsupported replay remains
        // explicitly inconclusive.
        if crate::sir_descriptors::is_pool_write(&g.f.name) {
            for i in 0..args.len() {
                let Some((_,Type::Slice {mutable:left_mut,..},_))=g.f.params.get(i) else {continue};
                let Some(left)=args[i].descriptor else {continue};
                for j in i+1..args.len() {
                    self.spend(g.f,1)?;
                    let Some((_,Type::Slice {mutable:right_mut,..},_))=g.f.params.get(j) else {continue};
                    if !left_mut && !right_mut {continue}
                    if args[j].descriptor.is_some_and(|right|crate::sir_descriptors::concrete_overlap(left,right)) {
                        return Err(err(g.f,"pool metadata and data slices overlap"));
                    }
                }
            }
        }
        // Renewal is an effect of this invocation, not a historical sticky bit.
        // In particular a second reuse of the same ID must invalidate aliases
        // created between the two calls just as the first reuse did.
        let previous=caller.memory.as_ref().map_or(0,|m|m.renewed);let live=caller.generations;
        if let Some(m)=&mut caller.memory{m.renewed=0;}
        let broader=self.numeric_context(g,args,caller)?;
        let result=self.call_inner(g,broader.as_deref().unwrap_or(args),caller,check);
        if matches!(&result,Ok(Some(_))){let retired=(live&!caller.generations)|caller.memory.as_ref().map_or(0,|m|m.renewed);self.retire_locals(g.f,caller,retired)?;}
        if let Some(m)=&mut caller.memory{m.renewed|=previous;}
        result
    }
    fn call_inner(&mut self,g:&Graph<'_>,args:&[Argument],caller:&mut Frame,check:bool)->Result<Option<Argument>,Diagnostic>{
        self.spend(g.f,1)?;
        if args.iter().zip(&g.f.params).any(|(a,(_,ty,_))|matches!(ty,Type::Struct(_))&&a.aggregate.is_none()){return Ok(None);}
        for index in 0..self.completed.len(){
            self.spend(g.f,args.len()+self.layout.words()+1)?;
            let c=&self.completed[index];
            // Inference receipts can NEVER discharge checked read obligations.
            if (!check||c.checked)&&c.input.name==g.f.name&&c.input.args==args&&c.input.bytes==caller.bytes&&c.input.generations==caller.generations&&c.input.memory==caller.memory{
                caller.bytes=c.output.clone();caller.generations=c.generations;caller.memory=c.memory.clone();return Ok(Some(c.result));
            }
        }
        self.spend(g.f,(self.active.len()+self.cycles.len()+1).saturating_mul(args.len()+self.layout.words()+caller.memory.as_ref().map_or(0,|m|m.bytes()/std::mem::size_of::<Argument>())+1))?;
        // Context equality fixes input guards, aliases and initialized bytes.
        // Return effects form an inductive relation over terminating unfoldings;
        // no-return bottom contributes no continuation. SRET capabilities are
        // write-only and have independently checked total-field postconditions,
        // so their backing is renamed rather than confused with caller storage.
        let candidate=Invocation {name:self.contracts.graphs.get_key_value(g.f.name.as_str()).unwrap().0,args:args.to_vec(),bytes:caller.bytes.clone(),generations:caller.generations,memory:caller.memory.clone()};
        if let Some(active)=self.active.iter().find(|a|self.equivalent(a,&candidate)){
            let input=active.clone();
            let index=if let Some(i)=self.cycles.iter().position(|c|self.equivalent(&c.input,&input)){i}else{
                let output_words=g.f.params.iter().map(|(_,t,_)|if let Type::Sret(name)=t{self.contracts.structs[name.as_str()].fields.len()}else{0}).sum::<usize>();
                let cost=(input.args.len()+output_words)*std::mem::size_of::<Argument>()+input.bytes.bytes()*2+input.memory.as_ref().map_or(0,|m|m.bytes())*2+256;
                if self.cycles.len()>=256||self.state_bytes.checked_add(self.cache_bytes).and_then(|n|n.checked_add(self.aggregate_bytes)).and_then(|n|n.checked_add(self.cycle_bytes)).and_then(|n|n.checked_add(cost)).is_some_and(|n|n>32*1024*1024){return Err(err(g.f,"recursive payload relation budget exceeded"));}
                self.cycle_bytes+=cost;self.cycle_changed=true;let i=self.cycles.len();let outputs=self.output_bottom(g.f,i);let reachable=self.projection(&input).1;self.cycles.push(Cycle {generations:input.generations,input,result:None,bytes:None,memory:None,outputs,reachable});i
            };
            let cycle=&self.cycles[index];
            // Least fixed point of returning executions: a not-yet-discovered
            // recursive return is unreachable, not a returning clean payload.
            // Otherwise the empty heap from that fictitious path destroys
            // every per-word shape when joined with an allocating base case.
            if cycle.result.is_none(){caller.reachable=false;return Ok(Some(Argument::default()));}
            let effects=cycle.reachable|cycle.memory.as_ref().map_or(0,|m|m.renewed);
            caller.generations=(caller.generations&!effects)|(cycle.generations&effects);
            if let Some(bytes)=&cycle.bytes{self.layout.apply(&mut caller.bytes,bytes,effects);}
            if let Some(memory)=&cycle.memory{if let Some(target)=&mut caller.memory{for(i,c)in memory.cells.iter().enumerate(){if effects&(1u128<<i)!=0{target.cells[i]=c.clone();target.dirty[i]|=memory.dirty[i];}}target.may_live=(target.may_live&!effects)|(memory.may_live&effects);target.renewed|=memory.renewed;}}
            let outputs=cycle.outputs.clone();let result=cycle.result.unwrap_or(Argument {unproved:memory_type(&g.f.ret_ty),..Argument::default()});
            for (a,fields)in args.iter().zip(outputs){for(i,field)in fields.into_iter().enumerate(){self.store_payload(caller,*a,Some(i as u64*8),Some(8),field,true);self.write(caller,*a,Some(i as u64*8),Some(8));}}
            return Ok(Some(result));
        }
        if self.active.len()>=32{if args.iter().any(|a|a.storage.is_some()){return Ok(None);}return Ok(Some(self.fallback(g.f,args,caller,check)?));}
        let caller_state=caller.bytes.bytes().saturating_add(caller.memory.as_ref().map_or(0,|m|m.bytes())).saturating_add(128);
        let snapshot=args.len().checked_mul(std::mem::size_of::<Argument>()).and_then(|n|n.checked_add(caller_state));
        let per=g.slots.checked_mul(std::mem::size_of::<Argument>()+64).and_then(|n|n.checked_add(caller_state));
        let memory=per.and_then(|n|n.checked_mul(g.nodes.len()+3)).and_then(|n|snapshot.and_then(|s|n.checked_add(s))).and_then(|n|n.checked_add(self.state_bytes));
        if memory.and_then(|n|n.checked_add(self.cache_bytes)).and_then(|n|n.checked_add(self.aggregate_bytes)).and_then(|n|n.checked_add(self.cycle_bytes)).map_or(true,|n|n>32*1024*1024){return Err(err(g.f,"replay state memory budget exceeded"));}
        let previous=self.state_bytes;self.state_bytes=memory.unwrap();
        let key=self.contracts.graphs.get_key_value(g.f.name.as_str()).unwrap().0;
        self.active.push(Invocation {name:key,args:args.to_vec(),bytes:caller.bytes.clone(),generations:caller.generations,memory:caller.memory.clone()});
        let mut initial=Frame {reachable:true,locals:vec![Argument::default();g.slots],bytes:caller.bytes.clone(),generations:caller.generations,memory:caller.memory.clone(),local_storage:HashMap::new()};
        for(a,(_,ty,s))in args.iter().zip(&g.f.params){initial.locals[*s]=a.constrain(ty);}
        let mut incoming=vec![None;g.nodes.len()];incoming[g.entry]=Some(initial);
        let mut queue=VecDeque::from([g.entry]);let mut queued=vec![false;g.nodes.len()];queued[g.entry]=true;let mut changes=vec![0usize;g.nodes.len()];
        while let Some(n)=queue.pop_front(){queued[n]=false;self.spend(g.f,g.slots+self.layout.words()+incoming[n].as_ref().unwrap().memory.as_ref().map_or(0,|m|m.bytes()/std::mem::size_of::<Argument>())+1)?;
            let mut out=incoming[n].as_ref().unwrap().clone();
            let Some((_,edge))=self.transfer(g,g.nodes[n].op,&mut out,false)?else{self.active.pop();self.state_bytes=previous;return Ok(None);};
            if !out.reachable{continue;}
            for(i,&next)in g.nodes[n].next.iter().enumerate(){if edge.is_some_and(|which|which!=i){continue;}self.spend(g.f,g.slots+self.layout.words()+1)?;
                let changed=if let Some(old)=&mut incoming[next]{self.merge_frame(g.f,old,&out,changes[next]>2&&next<=n)?}else{incoming[next]=Some(out.clone());true};
                if changed{changes[next]+=1;if !queued[next]{queued[next]=true;queue.push_back(next);}}
            }
        }
        let mut returned:Option<(Argument,Facts,u128,Option<crate::sir_loan_memory::Memory>)>=None;
        for(node,input)in g.nodes.iter().zip(incoming){if let Some(mut input)=input{
            if !check&&!matches!(node.op,Op::Return(_)){continue;}
            let Some((result,_))=self.transfer(g,node.op,&mut input,check)?else{self.active.pop();self.state_bytes=previous;return Ok(None);};
            if matches!(node.op,Op::Return(_))&&input.reachable{if let Some((a,b,generations,memory))=&mut returned{if let Some((a,b))=memory.as_mut().zip(input.memory.as_ref()){a.join(b);}*a=self.join(g.f,*a,result)?;b.intersect(&input.bytes);*generations&=input.generations;}else{returned=Some((result,input.bytes,input.generations,input.memory));}}
        }}
        let invocation=self.active.pop().unwrap();self.state_bytes=previous;
        if let Some((result,output,generations,memory))=returned{
            if let Some(index)=self.cycles.iter().position(|c|self.equivalent(&c.input,&invocation)){
                let outputs=self.output_words(&invocation,&memory);
                for (param,fields) in outputs.into_iter().enumerate(){for(field,value)in fields.into_iter().enumerate(){let old=self.cycles[index].outputs[param][field];let joined=if self.cycles[index].result.is_none(){value}else{self.join(g.f,old,value)?};self.cycle_changed|=old!=joined;self.cycles[index].outputs[param][field]=joined;}}
                let old=self.cycles[index].result;let joined=if let Some(old)=old{self.join(g.f,old,result)?}else{result};
                let cycle=&mut self.cycles[index];let first=cycle.result.is_none();
                if let Some(bytes)=&mut cycle.bytes{self.cycle_changed|=bytes.intersect(&output);}else{cycle.bytes=Some(output.clone());self.cycle_changed=true;}self.cycle_changed|=cycle.result!=Some(joined);cycle.result=Some(joined);
                if let Some(memory)=&memory{let mut projected=memory.clone();projected.stack.clear();for(i,c)in projected.cells.iter_mut().enumerate(){if (cycle.reachable|memory.renewed)&(1u128<<i)==0{*c=crate::sir_loan_memory::Cell::default();projected.dirty[i]=false;}}if let Some(old)=&mut cycle.memory{self.cycle_changed|=old.join(&projected);}else{cycle.memory=Some(projected);self.cycle_changed=true;}}
                let live=if first{generations}else{cycle.generations&generations};self.cycle_changed|=live!=cycle.generations;cycle.generations=live;
            }
            let cost=invocation.args.len().checked_mul(std::mem::size_of::<Argument>()).and_then(|n|n.checked_add(invocation.bytes.bytes())).and_then(|n|n.checked_add(output.bytes()+memory.as_ref().map_or(0,|m|m.bytes())+invocation.memory.as_ref().map_or(0,|m|m.bytes())+256));
            if self.completed.len()<256&&cost.and_then(|n|n.checked_add(self.cache_bytes)).and_then(|n|n.checked_add(previous)).and_then(|n|n.checked_add(self.aggregate_bytes)).and_then(|n|n.checked_add(self.cycle_bytes)).is_some_and(|n|n<=32*1024*1024){
                self.cache_bytes+=cost.unwrap();self.completed.push(Completion {input:invocation,result,output:output.clone(),generations,memory:memory.clone(),checked:check});
            }
            caller.bytes=output;caller.generations=generations;caller.memory=memory;Ok(Some(result))
        }else{caller.reachable=false;Ok(Some(Argument::default()))}
    }
    fn transfer(&mut self,g:&Graph<'_>,op:Op<'_>,state:&mut Frame,check:bool)->Result<Option<(Argument,Option<usize>)>,Diagnostic>{
        vb::charge_nodes(1,g.f.span)?;
        let mut result=Argument::default();let mut edge=None;
        match op{
            Op::Nop=>{},Op::Eval(e)=>{let Some(a)=self.expr(g,e,state,check,0,true)?else{return Ok(None);};result=a;},
            Op::Bind(s,e)=>{let Some(a)=self.expr(g,e,state,check,0,true)?else{return Ok(None);};state.locals[s]=a.constrain(&g.f.locals[s].ty);
                if let Some(id)=state.local_storage.get(&s){if let Some(fields)=a.aggregate.map(|id|self.aggregates[id].fields.clone()){if let Some(cell)=state.memory.as_mut().and_then(|m|m.stack.get_mut(id)){cell.words=fields;cell.summary=cell.words.iter().copied().reduce(Argument::join).unwrap_or_default();}}}
            },
            Op::FieldStore(slot,index,e)=>{
                let Some(a)=self.expr(g,e,state,check,0,true)?else{return Ok(None);};
                let current=if let Some(id)=state.local_storage.get(&slot){let Some(cell)=state.memory.as_ref().and_then(|m|m.stack.get(id))else{return Ok(None);};cell.words.clone()}else{let Some(id)=state.locals[slot].aggregate else{return Ok(None);};self.aggregates[id].fields.clone()};
                let Type::Struct(schema)=&g.f.locals[slot].ty else{return Ok(None);};if index>=current.len(){return Ok(None);}let mut fields=current;fields[index]=a;
                if let Some(id)=state.local_storage.get(&slot){if let Some(cell)=state.memory.as_mut().and_then(|m|m.stack.get_mut(id)){cell.words=fields.clone();cell.summary=cell.words.iter().copied().reduce(Argument::join).unwrap_or_default();}}
                state.locals[slot]=self.pack(g.f,schema,fields)?;

            },
            Op::Return(e)=>if let Some(e)=e{let Some(a)=self.expr(g,e,state,check,0,true)?else{return Ok(None);};result=a.constrain(&g.f.ret_ty);},
            Op::Branch(e)=>{let Some(a)=self.expr(g,e,state,check,0,true)?else{return Ok(None);};edge=a.number.map(|n|usize::from(n==0));},
            Op::Switch(e,cases)=>{let Some(a)=self.expr(g,e,state,check,0,true)?else{return Ok(None);};edge=a.number.map(|n|cases.iter().position(|(labels,_)|labels.contains(&n)).map_or(0,|i|i+1));},
            Op::RangeInit(s,b,start,end)=>{let Some(a)=self.expr(g,start,state,check,0,true)?else{return Ok(None);};let Some(z)=self.expr(g,end,state,check,0,true)?else{return Ok(None);};state.locals[s]=a;state.locals[b]=z;},
            Op::RangeTest(s,b)=>edge=state.locals[s].number.zip(state.locals[b].number).map(|(s,b)|usize::from(s>=b)),
            Op::Step(s)=>state.locals[s]=Argument {number:state.locals[s].number.map(|n|n.wrapping_add(1)),..Argument::default()},
            Op::Tail(args)=>{let mut actual=Vec::new();for a in args{let Some(a)=self.expr(g,a,state,check,0,false)?else{return Ok(None);};actual.push(a);}state.locals.fill(Argument::default());for(a,(_,ty,s))in actual.into_iter().zip(&g.f.params){state.locals[*s]=a.constrain(ty);}},
        }Ok(Some((result,edge)))
    }
    fn expr(&mut self,g:&Graph<'_>,e:&SirExpr,state:&mut Frame,check:bool,depth:usize,root:bool)->Result<Option<Argument>,Diagnostic>{
        vb::charge_nodes(1,g.f.span)?;
        self.spend(g.f,1)?;if depth>128{return Err(err(g.f,"expression replay depth exceeded"));}
        use SirExpr::*;
        // No write speculation across sibling evaluation orders. Only root
        // effects have a backend-independent sequence relative to other nodes.
        if !root&&matches!(e,StructLit {..}|StdCall {func:StdFn::SliceSet {..}|StdFn::SretStore {..}|StdFn::BufWrite|StdFn::DmaWrite|StdFn::FreeBuf|StdFn::DmaFree,..}){return Ok(None);}
        match e{
            Int(n)=>return Ok(Some(Argument {number:Some(*n),..Argument::default()})),Bool(n)=>return Ok(Some(Argument {number:Some(i64::from(*n)),..Argument::default()})),Var(s)=>{if let Some(id)=state.local_storage.get(s){let Some(cell)=state.memory.as_ref().and_then(|m|m.stack.get(id))else{return Ok(None);};let Type::Struct(schema)=&g.f.locals[*s].ty else{return Ok(None);};return Ok(Some(self.pack(g.f,schema,cell.words.clone())?));}if check&&state.locals[*s].invalid{return Err(err(g.f,"use of an invalidated local loan"));}return Ok(Some(state.locals[*s]));},
            StrId(id)=>{let len=self.contracts.strings[*id].len() as u64;return Ok(Some(Argument {objects:1,descriptor:Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:Some(len),len:Some(len),stride:Some(1),encoding:crate::sir_descriptors::Encoding::Bytes,writable:false,token:Some(e as *const _ as usize)}),..Argument::default()}));},
            FloatBits(_)=>return Ok(Some(Argument::default())),
            FieldLoad {base_slot,offset_slots}=>{
                if let Some(id)=state.local_storage.get(base_slot){let a=state.memory.as_ref().and_then(|m|m.stack.get(id)).and_then(|c|c.words.get(*offset_slots)).copied();if check&&a.is_some_and(|a|a.invalid){return Err(err(g.f,"read of invalid nominal stack field"));}return Ok(a);}
                let Some(id)=state.locals[*base_slot].aggregate else{return Ok(None);};
                let value=self.aggregates[id].fields.get(*offset_slots).copied();if check&&value.is_some_and(|a|a.invalid){return Err(err(g.f,"read of invalidated aggregate snapshot field"));}return Ok(value);
            },
            StructLit {slot,fields}=>{
                let Type::Struct(schema)=&g.f.locals[*slot].ty else{return Ok(None);};
                if fields.len()>4096{return Err(err(g.f,"aggregate field snapshot budget exceeded"));}self.spend(g.f,fields.len())?;let mut values=Vec::with_capacity(fields.len());
                for e in fields{let Some(a)=self.expr(g,e,state,check,depth+1,false)?else{return Ok(None);};values.push(a);}
                let a=self.pack(g.f,schema,values.clone())?;state.locals[*slot]=a;
                if let Some(id)=state.local_storage.get(slot){if let Some(cell)=state.memory.as_mut().and_then(|m|m.stack.get_mut(id)){cell.words=values;cell.summary=cell.words.iter().copied().reduce(Argument::join).unwrap_or_default();}}return Ok(Some(a));
            },
            Select {cond,then_val,else_val}=>{
                let Some(a)=self.expr(g,cond,state,check,depth+1,false)?else{return Ok(None);};
                if let Some(n)=a.number{return self.expr(g,if n!=0{then_val}else{else_val},state,check,depth+1,false);}
                let mut other=state.clone();let Some(a)=self.expr(g,then_val,state,check,depth+1,false)?else{return Ok(None);};let Some(b)=self.expr(g,else_val,&mut other,check,depth+1,false)?else{return Ok(None);};self.merge_frame(g.f,state,&other,false)?;return Ok(Some(self.join(g.f,a,b)?));
            },
            Binary {op:BinOp::And|BinOp::Or,lhs,rhs,..}=>{
                let Some(a)=self.expr(g,lhs,state,check,depth+1,false)?else{return Ok(None);};let is_or=matches!(e,Binary {op:BinOp::Or,..});
                if a.number.is_some_and(|n|(n!=0)==is_or){return Ok(Some(Argument {number:Some(i64::from(is_or)),..Argument::default()}));}
                if a.number.is_some(){return self.expr(g,rhs,state,check,depth+1,false);}
                let before=state.clone();let Some(_)=self.expr(g,rhs,state,check,depth+1,false)?else{return Ok(None);};self.merge_frame(g.f,state,&before,false)?;return Ok(Some(Argument::default()));
            },
            _=>{},
        }
        let mut args=Vec::new();for child in crate::sir_verify::expr_children(e){let Some(a)=self.expr(g,child,state,check,depth+1,false)?else{return Ok(None);};args.push(a);}
        let a=args.first().copied().unwrap_or_default();let b=args.get(1).copied().unwrap_or_default();
        let mut unknown=Argument::default();for a in &args{unknown.loans|=a.loans;unknown.shared|=a.shared;unknown.objects|=a.objects|a.descriptor.map_or(0,|d|d.object);unknown.invalid|=a.invalid;unknown.unproved|=a.unproved;}
        if check&&unknown.invalid{return Err(err(g.f,"expression uses an invalidated loan"));}
        let result=match e{
            Binary {op,..}=>{
                if *op==BinOp::Add{if let Some((d,n))=a.descriptor.zip(b.number).or_else(||b.descriptor.zip(a.number)){
                    match d.offset(n){Ok(d)=>return Ok(Some(Argument {descriptor:Some(d),..unknown})),Err(m)if check=>return Err(err(g.f,m)),_=>return Ok(Some(Argument {unproved:true,..unknown}))}
                }}Argument {number:if a.descriptor.is_none()&&b.descriptor.is_none(){a.number.zip(b.number).and_then(|(a,b)|crate::sir_lifetime::constant_binary(*op,a,b))}else{None},unproved:unknown.unproved||a.descriptor.is_some()||b.descriptor.is_some(),..unknown}
            },
            Unary {op,..}=>Argument {number:a.number.map(|a|match op{UnaryOp::Neg=>a.wrapping_neg(),UnaryOp::BitNot=>!a,UnaryOp::Not=>i64::from(a==0)}),unproved:unknown.unproved||a.descriptor.is_some(),..unknown},
            Lea {base,scale,disp,..}=>{
                let (base,index)=if base.is_some(){(a,b)}else{(Argument {number:Some(0),..Argument::default()},a)};
                if let Some(d)=base.descriptor{
                    let offset=index.number.and_then(|n|n.checked_mul(i64::from(*scale))).and_then(|n|n.checked_add(i64::from(*disp)));
                    match offset.and_then(|n|d.offset(n).ok()){
                        Some(d) if !unknown.unproved&&index.descriptor.is_none()=>Argument {descriptor:Some(d),..unknown},
                        _=>Argument {unproved:true,..unknown},
                    }
                }else{Argument {number:if !unknown.unproved&&index.descriptor.is_none(){base.number.zip(index.number).map(|(base,index)|base.wrapping_add(index.wrapping_mul(i64::from(*scale))).wrapping_add(i64::from(*disp)))}else{None},unproved:unknown.unproved||index.descriptor.is_some(),..unknown}}
            },
            Call {func_name,args:source_args}=>{
                let Some(callee)=self.contracts.graphs.get(func_name.as_str())else{return Ok(None);};
                // A nested read-only call is independent of sibling evaluation
                // order: it cannot mutate memory, allocate, or retire a resource.
                // Keep effectful calls root-only because their backend ordering
                // relative to sibling operands is not specified.
                if !root&&(!self.contracts.readonly.contains(func_name.as_str())
                    ||!self.contracts.simple_nested_readonly(callee)
                    ||callee.f.params.iter().any(|(_,ty,_)|matches!(ty,Type::Sret(_))||self.contracts.has_linear_type(ty))
                    ||self.contracts.has_linear_type(&callee.f.ret_ty)){return Ok(None);}
                if crate::sir_descriptors::is_pool_write(func_name)&&!is_pool_runtime_backend_write(g,func_name,source_args) {
                    for i in 0..args.len() {
                        let Some((_,Type::Slice {mutable:left_mut,..},_))=callee.f.params.get(i) else {continue};
                        let Some(left)=args[i].descriptor else {continue};
                        for j in i+1..args.len() {
                            self.spend(g.f,1)?;
                            let Some((_,Type::Slice {mutable:right_mut,..},_))=callee.f.params.get(j) else {continue};
                            if !left_mut && !right_mut {continue}
                            let Some(right)=args[j].descriptor else {continue};
                            if crate::sir_descriptors::local_ranges_may_overlap(left,right)
                                && !is_adjacent_partition(&source_args[i],&source_args[j])
                                && !is_adjacent_partition(&source_args[j],&source_args[i]) {
                                return Err(err(g.f,"pool metadata and data slices overlap or are not proven disjoint"));
                            }
                        }
                    }
                }
                let Some(result)=self.call(callee,&args,state,check)?else{return Ok(None);};result
            },
            StdCall {func,..}=>match func{
                StdFn::HostArgAt|StdFn::HostEnvAt=>Argument {objects:1,descriptor:Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:None,len:None,stride:Some(1),encoding:crate::sir_descriptors::Encoding::Bytes,writable:false,token:Some(e as *const _ as usize)}),..Argument::default()},
                StdFn::SretBorrow=>{
                    let SirExpr::StdCall {args:source,..}=e else{unreachable!()};let SirExpr::Var(slot)=source[0]else{return Ok(None);};
                    let Type::Struct(schema)=&g.f.locals[slot].ty else{return Ok(None);};let count=self.contracts.structs[schema.as_str()].fields.len();if count>4096{return Err(err(g.f,"nominal local storage field budget exceeded"));}
                    let id=if let Some(id)=state.local_storage.get(&slot){*id}else{
                        self.spend(g.f,self.active.len()+1)?;
                        // Borrow stable program symbols; copying an arbitrarily
                        // long callee name into every path key is unbudgeted work.
                        let key=(self.active.iter().map(|a|a.name).collect::<Vec<_>>(),slot);
                        let id=if let Some(id)=self.storage_ids.get(&key){*id}else{
                            let next=self.storage_ids.len();if next>=4096{return Err(err(g.f,"nominal stack identity budget exceeded"));}
                            let cost=key.0.len()*std::mem::size_of::<&str>()+96;
                            if self.aggregate_bytes.checked_add(cost).and_then(|n|n.checked_add(self.state_bytes)).and_then(|n|n.checked_add(self.cache_bytes)).and_then(|n|n.checked_add(self.cycle_bytes)).is_none_or(|n|n>32*1024*1024){return Err(err(g.f,"nominal stack identity memory budget exceeded"));}
                            self.aggregate_bytes+=cost;self.storage_ids.insert(key,next);next
                        };
                        let fields=state.locals[slot].aggregate.map(|id|self.aggregates[id].fields.clone()).unwrap_or_else(||vec![Argument {invalid:true,..Argument::default()};count]);
                        let Some(memory)=&mut state.memory else{return Ok(None);};memory.stack.insert(id,crate::sir_loan_memory::Cell {summary:fields.iter().copied().reduce(Argument::join).unwrap_or_default(),words:fields});state.local_storage.insert(slot,id);let payload_bytes=memory.bytes();let copies=self.active.iter().map(|a|self.contracts.graphs[a.name].nodes.len()+3).sum::<usize>();
                        if payload_bytes.checked_mul(copies).and_then(|n|n.checked_add(self.state_bytes)).and_then(|n|n.checked_add(self.cache_bytes)).and_then(|n|n.checked_add(self.cycle_bytes)).and_then(|n|n.checked_add(self.aggregate_bytes)).is_none_or(|n|n>32*1024*1024){return Err(err(g.f,"nominal local payload-state budget exceeded"));}id
                    };
                    Argument {storage:Some(id),..Argument::default()}
                },
                StdFn::TryResizeBuf=>{
                    let Some(old)=a.descriptor else{return Ok(None);};let status=args[2];let Some(sd)=status.descriptor else{return Ok(None);};
                    if check {
                        sd.store(8,false).map_err(|m|err(g.f,m))?;
                        if sd.encoding!=crate::sir_descriptors::Encoding::Integer(true,64)||sd.object&old.object!=0{return Err(err(g.f,"invalid or aliased resize status capability"));}
                    }
                    self.read(g.f,state,a,None,None,check)?;self.read(g.f,state,status,None,None,check)?;
                    let Some(memory)=&mut state.memory else{return Ok(None);};
                    let free=memory.spare&!memory.may_live;if free==0{return Err(err(g.f,"resize allocation object budget exceeded"));}
                    let object=free&free.wrapping_neg();let index=object.trailing_zeros() as usize;
                    let mut payload=Argument {number:Some(0),..Argument::default()};let mut bits=old.object;
                    while bits!=0{let i=bits.trailing_zeros() as usize;bits&=bits-1;payload=payload.join(memory.cells[i].summary);for word in &memory.cells[i].words{payload=payload.join(*word);}}
                    if check&&(payload.invalid||payload.loans!=0||payload.objects&old.object!=0||payload.descriptor.is_some_and(|d|d.object&old.object!=0)){return Err(err(g.f,"resize cannot move stored owner loans"));}
                    memory.retire(old.object);memory.may_live=crate::sir_loan_memory::after_free(memory.may_live,old.object);
                    memory.retire(object);memory.renewed|=object;memory.may_live|=object;
                    memory.cells[index]=crate::sir_loan_memory::Cell {summary:payload,words:Vec::new()};memory.dirty[index]=true;
                    state.generations&=!old.object;state.generations|=object;state.bytes.retire_objects(old.object);self.layout.define(&mut state.bytes,object);
                    self.retire_locals(g.f,state,old.object)?;self.retire_locals(g.f,state,object)?;
                    self.store_payload(state,status,Some(0),Some(8),Argument::default(),true);
                    // No initialization grant: status storage had to be initialized.
                    Argument {objects:object,loans:a.loans|b.loans,shared:a.shared|b.shared,length_loans:a.length_loans|b.loans,length_shared:a.length_shared|b.shared,
                        length_objects:a.length_objects|b.objects,length_dirty:a.length_dirty||b.loans!=0||b.shared!=0,
                        descriptor:Some(Descriptor {object,offset:Some(0),generation:Some(e as *const _ as usize),bytes:None,len:None,stride:Some(8),encoding:crate::sir_descriptors::Encoding::Opaque,writable:true,token:Some(e as *const _ as usize)}),..Argument::default()}
                },
                StdFn::EmptyBuf|StdFn::AllocBuf|StdFn::DmaAlloc=>{
                    let Some(memory)=&mut state.memory else{return Ok(None);};
                    let free=memory.spare&!memory.may_live;if free==0{return Err(err(g.f,"fresh allocation object budget exceeded"));}
                    let object=free&free.wrapping_neg();let index=object.trailing_zeros() as usize;
                    memory.retire(object);memory.renewed|=object;memory.may_live|=object;
                    let len=if *func==StdFn::EmptyBuf{Some(0)}else{a.number.and_then(|n|u64::try_from(n).ok())};let bytes=len.and_then(|n|n.checked_mul(8));
                    let zero=Argument {number:Some(0),..Argument::default()};
                    memory.cells[index]=crate::sir_loan_memory::Cell {summary:zero,words:len.filter(|n|*n<=4096).map(|n|vec![zero;n as usize]).unwrap_or_default()};memory.dirty[index]=true;
                    let payload_bytes=memory.bytes();let copies=self.active.iter().map(|a|self.contracts.graphs[a.name].nodes.len()+3).sum::<usize>();
                    if payload_bytes.checked_mul(copies).and_then(|n|n.checked_add(self.state_bytes)).and_then(|n|n.checked_add(self.cache_bytes)).and_then(|n|n.checked_add(self.cycle_bytes)).and_then(|n|n.checked_add(self.aggregate_bytes)).is_none_or(|n|n>32*1024*1024){return Err(err(g.f,"allocation payload-state budget exceeded"));}
                    self.retire_locals(g.f,state,object)?;
                    state.generations|=object;self.layout.define(&mut state.bytes,object);
                    Argument {objects:object,loans:a.loans,shared:a.shared,length_loans:a.loans,length_shared:a.shared,length_objects:a.objects|a.descriptor.map_or(0,|d|d.object),length_dirty:a.loans!=0||a.shared!=0||a.length_dirty,descriptor:Some(Descriptor {object,offset:Some(0),generation:Some(e as *const _ as usize),bytes,len,stride:Some(8),encoding:crate::sir_descriptors::Encoding::Opaque,writable:true,token:Some(e as *const _ as usize)}),..Argument::default()}
                },
                StdFn::FreeBuf|StdFn::DmaFree=>{if let Some(d)=a.descriptor{if check&&d.object&!state.generations!=0{return Err(err(g.f,"free through a retired generation"));}state.generations&=!d.object;state.bytes.retire_objects(d.object);if let Some(memory)=&mut state.memory{memory.retire(d.object);memory.may_live=crate::sir_loan_memory::after_free(memory.may_live,d.object);}self.retire_locals(g.f,state,d.object)?;}else{return Ok(None);}Argument::default()},
                StdFn::DmaSubmit|StdFn::DmaComplete=>a,
                StdFn::BufLen=>Argument {loans:if a.length_dirty{a.length_loans}else{0},shared:if a.length_dirty{a.length_shared}else{0},objects:if a.length_dirty{a.length_objects}else{0},length_objects:0,length_loans:0,length_shared:0,descriptor:None,storage:None,aggregate:None,number:a.descriptor.and_then(|d|d.len).and_then(|n|i64::try_from(n).ok()),length_token:a.descriptor.and_then(|d|d.token),..if a.length_dirty{a}else{Argument::default()}},
                StdFn::SliceFromBuf=>{let Some(mut d)=a.descriptor else{return Ok(None);};if check&&d.object&!state.generations!=0{return Err(err(g.f,"borrow from a retired owner generation"));}d.len=b.number.and_then(|n|u64::try_from(n).ok());d.bytes=d.len.and_then(|n|n.checked_mul(8));d.stride=None;d.encoding=crate::sir_descriptors::Encoding::Opaque;d.token=Some(e as *const _ as usize);Argument {descriptor:Some(d),length_loans:b.loans,length_shared:b.shared,length_objects:b.objects|b.descriptor.map_or(0,|d|d.object),length_dirty:b.loans!=0||b.shared!=0||b.length_dirty,..unknown}},
                StdFn::BufRead|StdFn::DmaRead|StdFn::BufWrite|StdFn::DmaWrite=>{
                    let Some(d)=a.descriptor else{return Ok(None);};let write=matches!(func,StdFn::BufWrite|StdFn::DmaWrite);
                    if b.number.is_some_and(|n|n<0||d.len.is_some_and(|len|n as u64>=len)){if write{Argument::default()}else{args[2]}}
                    else{let offset=b.number.and_then(|n|u64::try_from(n).ok()).and_then(|n|n.checked_mul(8));
                        if check&&d.object&!state.generations!=0{return Err(err(g.f,"owner access after generation retirement"));}
                        if write{if b.number.zip(d.len).is_some_and(|(n,len)|n>=0&&(n as u64)<len){self.write(state,a,offset,Some(8));}self.store_payload(state,a,offset,Some(8),args[2],false);Argument::default()}else{self.read(g.f,state,a,offset,Some(8),check)?;let loaded=self.payload(g.f,state,a,offset,Some(8),check)?;if b.number.zip(d.len).is_some_and(|(n,len)|n>=0&&(n as u64)<len){loaded}else{self.join(g.f,loaded,args[2])?}}
                    }
                },
                StdFn::SretStore {field}=>{if check&&(a.invalid||a.unproved||(a.storage.is_none()&&a.descriptor.is_none())){return Err(err(g.f,"SRET store lost its nominal backing capability"));}if check&&a.descriptor.is_some_and(|d|d.object&!state.generations!=0){return Err(err(g.f,"SRET write through retired generation"));}self.write(state,a,Some(*field as u64*8),Some(8));self.store_payload(state,a,Some(*field as u64*8),Some(8),b,true);Argument::default()},
                StdFn::BytesAsStr=>{
                    let Some(mut d)=a.descriptor else{return Ok(None);};
                    if check {d.access(1,false).map_err(|m|err(g.f,m))?;if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"bytes_as_str requires nominal u8 storage"));}}
                    self.read(g.f,state,a,None,None,check)?;
                    d.encoding=crate::sir_descriptors::Encoding::Bytes;d.writable=false;
                    Argument {descriptor:Some(d),loans:a.loans|(d.object&!1),shared:a.shared|d.object,..a}
                },
                StdFn::StrTrim=>{let Some(d)=a.descriptor else{return Ok(None);};Argument {descriptor:Some(Descriptor {offset:None,bytes:None,len:None,token:Some(e as *const _ as usize),..d}),..a}},
                StdFn::BlackBox|StdFn::FatPtrRawPtr=>a,
                StdFn::SliceLen|StdFn::FatPtrRawLen|StdFn::StrLen|StdFn::Len=>Argument {loans:if a.length_dirty{a.length_loans}else{0},shared:if a.length_dirty{a.length_shared}else{0},objects:if a.length_dirty{a.length_objects}else{0},length_objects:0,length_loans:0,length_shared:0,descriptor:None,storage:None,aggregate:None,number:a.descriptor.and_then(|d|d.len).and_then(|n|i64::try_from(n).ok()),length_token:a.descriptor.and_then(|d|d.token),..if a.length_dirty{a}else{Argument::default()}},
                StdFn::FatPtrMake=>{
                    let Some(d)=a.descriptor else{return Ok(None);};
                    match d.repack(b.number,b.length_token,e as *const _ as usize){Ok(d)=>Argument {descriptor:Some(d),length_objects:b.objects,length_loans:b.loans,length_shared:b.shared,length_dirty:b.loans!=0||b.shared!=0,..unknown},Err(m)if check=>return Err(err(g.f,m)),_=>Argument {unproved:true,..unknown}}
                },
                StdFn::SliceSubslice {..}|StdFn::StrSlice=>{
                    // Indices are clamped in the runtime view, not added to an
                    // unchecked address. Only the base retains address taint;
                    // length loans/snapshots still propagate independently.
                    let Some(d)=a.descriptor else{return Ok(None);};Argument {unproved:a.unproved,descriptor:Some(d.subslice(b.number,args[2].number,e as *const _ as usize)),length_loans:a.length_loans|b.loans|args[2].loans,length_shared:a.length_shared|b.shared|args[2].shared,length_objects:a.length_objects|b.objects|args[2].objects,length_dirty:a.length_dirty||b.loans!=0||args[2].loans!=0||b.shared!=0||args[2].shared!=0,..unknown}
                },
                StdFn::SliceGet {elem_size,..}|StdFn::SliceSet {elem_size,..}|StdFn::SliceSum {elem_size,..}=>{
                    let Some(d)=a.descriptor else{return Ok(None);};
                    let write=matches!(func,StdFn::SliceSet {..});let sum=matches!(func,StdFn::SliceSum {..});let shared=matches!(func,StdFn::SharedRead {..});
                    if check{d.access(*elem_size,write).map_err(|m|err(g.f,m))?;if write&&d.object&!state.generations!=0{return Err(err(g.f,"write through retired generation"));}}
                    if !sum&&!shared&&b.number.is_some_and(|n|n<0||d.len.is_some_and(|len|n as u64>=len)){Argument::default()}
                    else{let offset=if sum||shared{Some(0)}else{b.number.and_then(|n|u64::try_from(n).ok()).and_then(|n|n.checked_mul(u64::from(*elem_size)))};
                        let count=if sum{if d.len.is_none(){None}else{d.bytes}}else{Some(u64::from(*elem_size))};
                        if write{if b.number.zip(d.len).is_some_and(|(n,len)|n>=0&&(n as u64)<len){self.write(state,a,offset,count);}self.store_payload(state,a,offset,count,args[2],false);Argument::default()}else{self.read(g.f,state,a,offset,count,check)?;self.payload(g.f,state,a,offset,count,check)?}}
                },
                StdFn::HostXattrRemove|StdFn::HostInotifyAdd=>{self.read(g.f,state,args[0],None,None,check)?;Argument::default()},
                StdFn::HostMemfdCreate|StdFn::HostCreateNew|StdFn::HostRenameNew=>{
                    // Synchronous path lookup writes filesystem state, not
                    // caller memory; fd/status is not a borrow of path bytes.
                    for input in &args {self.read(g.f,state,*input,None,None,check)?;}
                    Argument::default()
                },
                StdFn::HostSymlink|StdFn::HostLinkat=>{
                    // Only the byte-path strings are memory inputs; dirfd and
                    // flag integers carry no descriptor.
                    self.read(g.f,state,args[0],None,None,check)?;
                    self.read(g.f,state,args[1],None,None,check)?;
                    Argument::default()
                },
                StdFn::HostPollMany=>{
                    let target=args[0];let Some(d)=target.descriptor else{return Ok(None);};
                    if check {
                        d.access(1,true).map_err(|m|err(g.f,m))?;
                        if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"host poll requires u8 kernel-layout bytes"));}
                    }
                    self.read(g.f,state,target,None,None,check)?;
                    self.store_payload(state,target,None,None,Argument::default(),false);
                    Argument::default()
                },
                StdFn::HostGetcwd|StdFn::HostUname|StdFn::HostGetcpu|StdFn::HostSysinfo|StdFn::HostTimes=>{
                    let target=args[0];let Some(d)=target.descriptor else{return Ok(None);};
                    if check {
                        d.access(1,true).map_err(|m|err(g.f,m))?;
                        if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"host output requires u8 kernel-layout bytes"));}
                    }
                    self.read(g.f,state,target,None,None,check)?;
                    self.store_payload(state,target,None,None,Argument::default(),false);
                    Argument::default()
                },
                StdFn::HostRun|StdFn::HostRunAt=>{
                    // run: argv at args[1] with the path at args[0];
                    // run_at: dirfd scalar at args[0] (not a memory input),
                    // path at args[1], argv at args[2].
                    let input=if matches!(func,StdFn::HostRunAt){args[2]}else{args[1]};
                    let Some(d)=input.descriptor else{return Ok(None);};
                    if check {d.access(1,false).map_err(|m|err(g.f,m))?;if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"host run requires u8 argv encoding"));}}
                    if matches!(func,StdFn::HostRun){self.read(g.f,state,a,None,None,check)?;}
                    self.read(g.f,state,input,None,None,check)?;
                    Argument::default()
                },
                StdFn::HostUtimensat=>{
                    // Path bytes at args[1] and the packed times record at
                    // args[2] are the two memory views this call consumes.
                    let path=args[1];let Some(d)=path.descriptor else{return Ok(None);};
                    if check {d.access(1,false).map_err(|m|err(g.f,m))?;if d.encoding!=crate::sir_descriptors::Encoding::Bytes{return Err(err(g.f,"utimensat path encoding mismatch"));}}
                    self.read(g.f,state,path,None,None,check)?;
                    let times=args[2];let Some(d)=times.descriptor else{return Ok(None);};
                    if check {d.access(1,false).map_err(|m|err(g.f,m))?;if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"utimensat times require u8 kernel-layout bytes"));}}
                    self.read(g.f,state,times,None,None,check)?;
                    Argument::default()
                },
                StdFn::HostUtime|StdFn::HostUtimes|StdFn::HostFutimesat|StdFn::HostOpenat2=>{
                    // Byte-path inputs: utime/utimes lead with the path at
                    // args[0]; futimesat and openat2 pass dirfd first, so the
                    // path sits at args[1]. The scalar seconds/usec/flags/
                    // resolve words carry no memory descriptor.
                    let path=if matches!(func,StdFn::HostUtime|StdFn::HostUtimes){args[0]}else{args[1]};
                    self.read(g.f,state,path,None,None,check)?;
                    Argument::default()
                },
                StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrList|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostLstat|StdFn::HostReadlink|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostReadDir|StdFn::HostReadv2|StdFn::HostPread|StdFn::HostRead|StdFn::HostWritev2|StdFn::HostPwrite|StdFn::HostPwritev|StdFn::HostPreadv|StdFn::HostPwritev2|StdFn::HostPreadv2|StdFn::HostVmsplice|StdFn::HostWrite|StdFn::HostSocketSend|StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime|StdFn::HostClockRes|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs=>{
                    let target=args[1];let Some(d)=target.descriptor else{return Ok(None);};
                    if check {
                        d.access(1,matches!(func,StdFn::HostReadv2|StdFn::HostPread|StdFn::HostPreadv|StdFn::HostPreadv2|StdFn::HostRead|StdFn::HostReadDir|StdFn::HostLstat|StdFn::HostReadlink|StdFn::HostXattrGet|StdFn::HostXattrList|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostClockRes|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs)).map_err(|m|err(g.f,m))?;                        if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"host bulk I/O requires u8 encoding"));}
                    }
                    if matches!(func,StdFn::HostLstat|StdFn::HostReadlink|StdFn::HostXattrGet|StdFn::HostXattrSet) {self.read(g.f,state,a,None,None,check)?;}
                    if matches!(func,StdFn::HostReadv2|StdFn::HostWritev2|StdFn::HostPreadv|StdFn::HostPwritev|StdFn::HostPreadv2|StdFn::HostPwritev2) {
                        let second=args[2];let Some(d)=second.descriptor else{return Ok(None);};
                        if check {d.access(1,matches!(func,StdFn::HostReadv2|StdFn::HostPreadv|StdFn::HostPreadv2)).map_err(|m|err(g.f,m))?;if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"vectored I/O requires u8 encoding"));}}
                        self.read(g.f,state,second,None,None,check)?;
                        if matches!(func,StdFn::HostReadv2|StdFn::HostPreadv|StdFn::HostPreadv2) {self.store_payload(state,second,None,None,Argument::default(),false);}
                    }
                    if matches!(func,StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom) {
                        let addr=args[4];let Some(d)=addr.descriptor else{return Ok(None);};
                        if check {d.access(1,*func==StdFn::HostSocketRecvFrom).map_err(|m|err(g.f,m))?;if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"socket address requires u8 encoding"));}}
                        self.read(g.f,state,addr,None,None,check)?;
                        if *func==StdFn::HostSocketRecvFrom {self.store_payload(state,addr,None,None,Argument::default(),false);}
                    }
                    if matches!(func,StdFn::HostEpollPwait|StdFn::HostEpollPwait2) {
                        let sigset=args[3];let Some(d)=sigset.descriptor else{return Ok(None);};
                        if check {d.access(1,false).map_err(|m|err(g.f,m))?;if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"epoll signal set requires u8 encoding"));}}
                        self.read(g.f,state,sigset,None,None,check)?;
                    }
                    self.read(g.f,state,target,None,None,check)?;
                    if matches!(func,StdFn::HostReadv2|StdFn::HostPread|StdFn::HostPreadv|StdFn::HostPreadv2|StdFn::HostRead|StdFn::HostReadDir|StdFn::HostLstat|StdFn::HostReadlink|StdFn::HostXattrGet|StdFn::HostXattrList|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostClockRes|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs) {self.store_payload(state,target,None,None,Argument::default(),false);}
                    Argument::default()
                },
                StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathSet|StdFn::HostXattrLpathSet|StdFn::HostXattrPathList|StdFn::HostXattrLpathList|StdFn::HostXattrPathRemove|StdFn::HostXattrLpathRemove=>{
                    // Path xattrs: args[0]=path Str loan; name-bearing forms
                    // (get/set/remove) also loan args[1] as a Str. The value
                    // buffer is args[2] for get/set and args[1] for list;
                    // get/list publish into it, set only reads it.
                    self.read(g.f,state,a,None,None,check)?;
                    let writable=matches!(func,StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathList|StdFn::HostXattrLpathList);
                    if !matches!(func,StdFn::HostXattrPathList|StdFn::HostXattrLpathList) {self.read(g.f,state,args[1],None,None,check)?;}
                    if !matches!(func,StdFn::HostXattrPathRemove|StdFn::HostXattrLpathRemove) {
                        let target=if matches!(func,StdFn::HostXattrPathList|StdFn::HostXattrLpathList) {args[1]} else {args[2]};
                        let Some(d)=target.descriptor else{return Ok(None);};
                        if check {
                            d.access(1,writable).map_err(|m|err(g.f,m))?;
                            if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"path xattr buffer requires u8 encoding"));}
                        }
                        self.read(g.f,state,target,None,None,check)?;
                        if writable {self.store_payload(state,target,None,None,Argument::default(),false);}
                    }
                    Argument::default()
                },
                StdFn::HostSocketSendMsg|StdFn::HostSocketRecvMsg|StdFn::HostSocketSendMmsg|StdFn::HostSocketRecvMmsg=>{
                    // args[0]=fd; message buffers are args[1] and args[2]
                    // (two messages of one iovec each for the batch forms);
                    // recvmmsg also publishes into the flags+lens record at
                    // args[3]. Send forms only read their slices.
                    let writable=matches!(func,StdFn::HostSocketRecvMsg|StdFn::HostSocketRecvMmsg);
                    for k in [1usize,2] {
                        let target=args[k];let Some(d)=target.descriptor else{return Ok(None);};
                        if check {
                            d.access(1,writable).map_err(|m|err(g.f,m))?;
                            if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"socket message buffer requires u8 encoding"));}
                        }
                        self.read(g.f,state,target,None,None,check)?;
                        if writable {self.store_payload(state,target,None,None,Argument::default(),false);}
                    }
                    if matches!(func,StdFn::HostSocketRecvMmsg) {
                        let record=args[3];let Some(d)=record.descriptor else{return Ok(None);};
                        if check {
                            d.access(1,true).map_err(|m|err(g.f,m))?;
                            if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"recvmmsg record requires u8 encoding"));}
                        }
                        self.read(g.f,state,record,None,None,check)?;
                        self.store_payload(state,record,None,None,Argument::default(),false);
                    }
                    Argument::default()
                },
                StdFn::Mincore=>{
                    // Residency query: the kernel publishes the vector only
                    // into the caller's out buffer — read-side discipline at
                    // args[3]; the owner contributes no byte contract here.
                    let target=args[3];let Some(d)=target.descriptor else{return Ok(None);};
                    if check {
                        d.access(1,true).map_err(|m|err(g.f,m))?;
                        if d.encoding!=crate::sir_descriptors::Encoding::Integer(false,8){return Err(err(g.f,"mincore out buffer requires u8 encoding"));}
                    }
                    self.read(g.f,state,target,None,None,check)?;
                    self.store_payload(state,target,None,None,Argument::default(),false);
                    Argument::default()
                },
                StdFn::SharedRead {..}=>{self.read(g.f,state,a,Some(0),Some(8),check)?;self.payload(g.f,state,a,Some(0),Some(8),check)?},
                // Numeric operations must not turn operand provenance into a
                // pointer identity. Unsupported memory intrinsics do not acquire
                // a byte contract by being classified as numeric here.
                _=>{
                    if func.signature().arguments.iter().any(|k|matches!(k,crate::intrinsic_contracts::ArgKind::Array|crate::intrinsic_contracts::ArgKind::ArrayOrSlice|crate::intrinsic_contracts::ArgKind::Owned|crate::intrinsic_contracts::ArgKind::Dma|crate::intrinsic_contracts::ArgKind::Flight|crate::intrinsic_contracts::ArgKind::ByteSlice {..}|crate::intrinsic_contracts::ArgKind::Slice|crate::intrinsic_contracts::ArgKind::Str|crate::intrinsic_contracts::ArgKind::Ref|crate::intrinsic_contracts::ArgKind::FatPtr|crate::intrinsic_contracts::ArgKind::Hashable|crate::intrinsic_contracts::ArgKind::Sized)){return Ok(None);}
                    Argument {unproved:unknown.unproved||args.iter().any(|a|a.descriptor.is_some()),..unknown}
                },
            },
            // These lowered scalar operations neither read nor initialize
            // process memory; their numeric result is conservatively unknown.
            Popcnt(_)|Tzcnt(_)|Lzcnt(_)|Bswap(_)|Rotl(..)|Rotr(..)|Abs(_)|Min(..)|Max(..)|Clamp(..)|AndNot(..)|Blsr(_)|Blsi(_)|FloatBin {..}|Fma {..}|ClosedFormLinearSum {..}|ClosedFormSquareSum {..}|ClosedFormXorZeroToN {..}=>Argument {unproved:unknown.unproved||args.iter().any(|a|a.descriptor.is_some()),..unknown},
            _=>return Ok(None),
        };Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn adjacent_partition_proof_checks_shape_and_clamping() {
        let slice=|base,first,last|SirExpr::StdCall {func:StdFn::SliceSubslice {elem_size:8},args:vec![SirExpr::Var(base),first,last]};
        let len=|base|SirExpr::StdCall {func:StdFn::SliceLen,args:vec![SirExpr::Var(base)]};
        let left=slice(0,SirExpr::Int(0),SirExpr::Var(1));
        let right=slice(0,SirExpr::Var(1),len(0));
        assert!(is_adjacent_partition(&left,&right));
        assert!(!is_adjacent_partition(&left,&slice(0,SirExpr::Var(2),len(0))));
        assert!(!is_adjacent_partition(&left,&slice(2,SirExpr::Var(1),len(2))));
        assert!(!is_adjacent_partition(&left,&slice(0,SirExpr::Var(1),len(2))));
        assert!(!is_adjacent_partition(&slice(0,SirExpr::Int(1),SirExpr::Var(1)),&right));
        for size in 0..32i64 {for split in -35..=35i64 {
            let bounded=split.max(0).min(size);
            let first:Vec<_>=(0..size).filter(|i|*i<bounded).collect();
            let second:Vec<_>=(0..size).filter(|i|*i>=bounded).collect();
            assert!(first.iter().all(|i|!second.contains(i)));
        }}
    }
    fn p(body:Vec<SirStmt>)->CompiledProgram{CompiledProgram {funcs:vec![SirFunc {name:"f".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,locals:vec![],body,span:crate::span::Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
    #[test]
    fn exhausted_graph_and_replay_budgets_do_not_publish_a_contract(){
        let p=p(vec![SirStmt::Return(Some(SirExpr::Int(7)))]);
        assert!(Contracts::analyze(&p,0).is_err());
        let contracts=Contracts::analyze(&p,100).unwrap();
        let layouts=crate::sir_layout::validate(&p,crate::sir_verify::VerificationLimits::default()).unwrap();
        let layout=Layout::new(&p.funcs[0],&[],1,&layouts).unwrap();let mut bytes=layout.initial();let baseline=bytes.clone();
        assert!(contracts.replay("f",&[],&layout,&mut bytes,&mut 1,true,&mut 0).is_err());assert!(bytes==baseline);
        let result=contracts.replay("f",&[],&layout,&mut bytes,&mut 1,true,&mut 100).unwrap().unwrap();assert_eq!(result.number,Some(7));
        assert!(contracts.replay("missing",&[],&layout,&mut bytes,&mut 1,true,&mut 0).unwrap().is_none());
    }
    #[test]
    fn lost_descriptor_on_a_merge_is_not_pointer_evidence(){
        let d=Descriptor {object:2,offset:Some(0),generation:Some(1),bytes:Some(8),len:Some(1),stride:Some(8),encoding:crate::sir_descriptors::Encoding::Integer(true,64),writable:true,token:Some(1)};
        let pointer=Argument {descriptor:Some(d),..Argument::default()};
        let integer=Argument {number:Some(42),..Argument::default()};
        let merged=pointer.join(integer);assert!(merged.descriptor.is_none());assert!(merged.unproved);
        let copied=pointer.join(pointer);assert!(copied.descriptor==Some(d));assert!(!copied.unproved);
        let mut widened=pointer;widened.widen();let d=widened.descriptor.unwrap();assert_eq!(d.object,2);assert_eq!(d.generation,Some(1));assert_eq!(d.offset,None);assert_eq!(d.bytes,None);
    }
    fn owner_graph(body:Vec<SirStmt>,types:Vec<Type>)->CompiledProgram{
        let locals:Vec<_>=types.into_iter().enumerate().map(|(i,ty)|LocalSlot {name:format!("a{i}"),qword_count:1,ty}).collect();
        CompiledProgram {funcs:vec![SirFunc {name:"f".into(),params:locals.iter().enumerate().map(|(i,l)|(l.name.clone(),l.ty.clone(),i)).collect(),ret_ty:Type::int(),locals,body,is_pure:false,is_async:false,span:crate::span::Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}
    }
    fn intrinsic(func:StdFn,args:Vec<SirExpr>)->SirStmt{SirStmt::Expr(SirExpr::StdCall {func,args})}
    fn owner_argument(object:u128)->Argument{Argument {descriptor:Some(Descriptor {object,offset:Some(0),generation:Some(object as usize),bytes:Some(16),len:Some(2),stride:Some(8),encoding:crate::sir_descriptors::Encoding::Opaque,writable:true,token:Some(object as usize)}),..Argument::default()}}
    #[test]
    fn generation_replay_distinguishes_two_owners_and_rejects_retired_alias(){
        let p=owner_graph(vec![intrinsic(StdFn::FreeBuf,vec![SirExpr::Var(0)]),intrinsic(StdFn::BufRead,vec![SirExpr::Var(1),SirExpr::Int(0),SirExpr::Int(0)]),intrinsic(StdFn::FreeBuf,vec![SirExpr::Var(1)]),SirStmt::Return(Some(SirExpr::Int(0)))],vec![Type::OwnedBuf,Type::OwnedBuf]);
        let metadata=crate::sir_layout::validate(&p,crate::sir_verify::VerificationLimits::default()).unwrap();let layout=Layout::new(&p.funcs[0],&[2,4],3,&metadata).unwrap();
        let contracts=Contracts::analyze(&p,10_000).unwrap();
        for alias in [false,true]{let mut bytes=layout.initial();layout.define(&mut bytes,2);layout.define(&mut bytes,4);let mut generations=7;
            let result=contracts.replay("f",&[owner_argument(2),owner_argument(if alias{2}else{4})],&layout,&mut bytes,&mut generations,true,&mut 100_000);
            if alias{assert!(result.is_err());assert_eq!(generations,7);}else{assert!(result.unwrap().is_some());assert_eq!(generations,1);}
        }
    }
    #[test]
    fn completion_cache_never_resurrects_an_earlier_generation(){
        // Deliberately malformed linear use-count: test the independent replay
        // gate directly, without letting the earlier owner checker mask it.
        let call=||SirExpr::Call {func_name:"reader".into(),args:vec![SirExpr::Var(0)]};
        let mut p=owner_graph(vec![SirStmt::Expr(call()),intrinsic(StdFn::FreeBuf,vec![SirExpr::Var(0)]),SirStmt::Expr(call()),SirStmt::Return(Some(SirExpr::Int(0)))],vec![Type::OwnedBuf]);
        let mut reader=p.funcs[0].clone();reader.name="reader".into();reader.ret_ty=Type::OwnedBuf;reader.body=vec![intrinsic(StdFn::BufRead,vec![SirExpr::Var(0),SirExpr::Int(0),SirExpr::Int(0)]),SirStmt::Return(Some(SirExpr::Var(0)))];p.funcs.push(reader);
        let metadata=crate::sir_layout::validate(&p,crate::sir_verify::VerificationLimits::default()).unwrap();let layout=Layout::new(&p.funcs[0],&[2],2,&metadata).unwrap();let contracts=Contracts::analyze(&p,10_000).unwrap();let mut bytes=layout.initial();layout.define(&mut bytes,2);let mut generations=3;
        assert!(contracts.replay("f",&[owner_argument(2)],&layout,&mut bytes,&mut generations,true,&mut 100_000).is_err());assert_eq!(generations,3);
    }
    #[test]
    fn unsupported_allocation_rolls_back_partial_generation_effects(){
        let p=owner_graph(vec![intrinsic(StdFn::FreeBuf,vec![SirExpr::Var(0)]),intrinsic(StdFn::AllocBuf,vec![SirExpr::Int(2)]),SirStmt::Return(Some(SirExpr::Int(0)))],vec![Type::OwnedBuf]);
        let metadata=crate::sir_layout::validate(&p,crate::sir_verify::VerificationLimits::default()).unwrap();let layout=Layout::new(&p.funcs[0],&[2],2,&metadata).unwrap();let contracts=Contracts::analyze(&p,10_000).unwrap();let mut bytes=layout.initial();layout.define(&mut bytes,2);let before=bytes.clone();let mut generations=3;
        assert!(contracts.replay("f",&[owner_argument(2)],&layout,&mut bytes,&mut generations,true,&mut 100_000).unwrap().is_none());assert_eq!(generations,3);assert!(bytes==before);
    }

    #[test]
    fn immutable_field_snapshots_do_not_revive_after_object_recycling(){
        let call=|func,args|SirExpr::StdCall {func,args};
        for helper in [false,true]{for field in 0..2{
            let mut p=owner_graph(vec![
                SirStmt::Let {slot:1,init:SirExpr::StructLit {slot:1,fields:vec![call(StdFn::FatPtrRawPtr,vec![call(StdFn::SliceFromBuf,vec![SirExpr::Var(0),SirExpr::Int(2)])]),SirExpr::Int(42)]}},
                intrinsic(StdFn::FreeBuf,vec![SirExpr::Var(0)]),
                SirStmt::Let {slot:2,init:call(StdFn::AllocBuf,vec![SirExpr::Int(2)])},
                SirStmt::Return(Some(SirExpr::FieldLoad {base_slot:1,offset_slots:field}))
            ],vec![Type::OwnedBuf,Type::Struct("S".into()),Type::OwnedBuf]);
            if helper{
                p.funcs[0].body.remove(1);
                p.funcs[0].body[1]=SirStmt::Let {slot:2,init:SirExpr::Call {func_name:"reuse".into(),args:vec![SirExpr::Var(0)]}};
                let mut reuse=owner_graph(vec![intrinsic(StdFn::FreeBuf,vec![SirExpr::Var(0)]),SirStmt::Return(Some(call(StdFn::AllocBuf,vec![SirExpr::Int(2)])))],vec![Type::OwnedBuf]).funcs.remove(0);reuse.name="reuse".into();reuse.ret_ty=Type::OwnedBuf;p.funcs.push(reuse);
            }
            p.funcs[0].params.truncate(1);p.funcs[0].locals[1].qword_count=2;
            p.structs.push(StructDef {name:"S".into(),fields:vec![("borrow".into(),Type::int()),("clean".into(),Type::int())],span:crate::span::Span::new(0,0)});
            let metadata=crate::sir_layout::validate(&p,crate::sir_verify::VerificationLimits::default()).unwrap();let layout=Layout::new(&p.funcs[0],&[2,4,8],4,&metadata).unwrap();let contracts=Contracts::analyze(&p,10_000).unwrap();let mut bytes=layout.initial();layout.define(&mut bytes,2);let mut generations=3;
            let zero=Argument {number:Some(0),..Argument::default()};
            let mut memory=Some(crate::sir_loan_memory::Memory {cells:vec![crate::sir_loan_memory::Cell {summary:zero,words:vec![zero;2]};4],dirty:vec![false;4],spare:2,may_live:2,..Default::default()});
            let result=contracts.replay_fields("f",&[owner_argument(2)],&[],&layout,&mut bytes,&mut generations,&mut memory,true,&mut 1_000_000);
            if field==0{assert!(result.is_err(),"recycled object must not revive a stored borrow (helper={helper})");}else{assert_eq!(result.unwrap().unwrap().number,Some(42));}
        }}
    }

    #[test]
    fn expression_branches_merge_nominal_backing_in_both_orders(){
        let mut p=owner_graph(vec![],vec![Type::Bool,Type::Struct("S".into()),Type::Struct("S".into())]);
        p.funcs[0].params.truncate(1);
        p.structs.push(StructDef {name:"S".into(),fields:vec![("n".into(),Type::int())],span:crate::span::Span::new(0,0)});
        let metadata=crate::sir_layout::validate(&p,crate::sir_verify::VerificationLimits::default()).unwrap();
        let layout=Layout::new(&p.funcs[0],&[2,4,8],4,&metadata).unwrap();
        let contracts=Contracts::analyze(&p,10_000).unwrap();let mut fuel=1_000_000;
        let mut run=Run {contracts:&contracts,layout:&layout,fuel:&mut fuel,active:vec![],completed:vec![],cache_bytes:0,state_bytes:0,aggregates:vec![],aggregate_bytes:0,cycles:vec![],cycle_bytes:0,cycle_changed:false,storage_ids:HashMap::new()};
        let g=&contracts.graphs["f"];
        let a=run.pack(g.f,"S",vec![Argument {number:Some(42),..Default::default()}]).unwrap();
        let b=run.pack(g.f,"S",vec![Argument {number:Some(43),..Default::default()}]).unwrap();
        let initial=Frame {reachable:true,locals:vec![Argument::default(),a,b],local_storage:HashMap::new(),bytes:layout.initial(),generations:15,memory:Some(Default::default())};
        let borrow=|slot|SirExpr::StdCall {func:StdFn::SretBorrow,args:vec![SirExpr::Var(slot)]};
        let mut states=Vec::new();
        for (left,right) in [(1,2),(2,1)]{
            let e=SirExpr::Select {cond:Box::new(SirExpr::Var(0)),then_val:Box::new(borrow(left)),else_val:Box::new(borrow(right))};
            let mut state=initial.clone();let result=run.expr(g,&e,&mut state,true,0,true).unwrap().unwrap();
            assert!(result.unproved);assert!(result.storage.is_none());
            assert_eq!(state.local_storage.len(),2);
            let memory=state.memory.as_ref().unwrap();assert_eq!(memory.stack.len(),2);
            for cell in memory.stack.values(){assert!(cell.summary.invalid);assert!(cell.words[0].invalid);}
            states.push(state);
        }
        assert!(states[0].memory==states[1].memory);
        assert!(states[0].local_storage==states[1].local_storage);
    }
    #[test]
    fn recursive_output_projection_preserves_alias_relations(){
        let view=Type::Slice {elem:Box::new(Type::int()),mutable:false};
        let mut p=owner_graph(vec![],vec![Type::Sret("S".into()),Type::Sret("S".into()),view]);
        p.funcs[0].locals[2].qword_count=2;
        p.structs.push(StructDef {name:"S".into(),fields:vec![("n".into(),Type::int())],span:crate::span::Span::new(0,0)});
        let metadata=crate::sir_layout::validate(&p,crate::sir_verify::VerificationLimits::default()).unwrap();
        let layout=Layout::new(&p.funcs[0],&[2,4,8],4,&metadata).unwrap();
        let contracts=Contracts::analyze(&p,10_000).unwrap();let mut fuel=1_000_000;
        let run=Run {contracts:&contracts,layout:&layout,fuel:&mut fuel,active:vec![],completed:vec![],cache_bytes:0,state_bytes:0,aggregates:vec![],aggregate_bytes:0,cycles:vec![],cycle_bytes:0,cycle_changed:false,storage_ids:HashMap::new()};
        let input=|args|Invocation {name:"f",args,bytes:layout.initial(),generations:15,memory:Some(Default::default())};
        let storage=|id|Argument {storage:Some(id),..Default::default()};
        let disjoint=input(vec![storage(10),storage(11),owner_argument(2)]);
        let renamed=input(vec![storage(20),storage(21),owner_argument(2)]);
        assert!(run.equivalent(&disjoint,&renamed));
        let aliased=input(vec![storage(10),storage(10),owner_argument(2)]);
        assert!(!run.equivalent(&disjoint,&aliased));
        assert!(run.projection(&aliased).0.args==aliased.args);
        let separate=input(vec![owner_argument(4),owner_argument(8),owner_argument(2)]);
        let input_alias=input(vec![owner_argument(2),owner_argument(8),owner_argument(2)]);
        assert!(!run.equivalent(&separate,&input_alias));
        assert!(run.projection(&input_alias).0.args==input_alias.args);
        let output_alias=input(vec![owner_argument(4),owner_argument(4),owner_argument(2)]);
        assert!(!run.equivalent(&separate,&output_alias));
    }

    #[test]
    fn numeric_context_generalization_does_not_erase_memory_or_provenance(){
        let p=owner_graph(vec![],vec![Type::int(),Type::int()]);
        let metadata=crate::sir_layout::validate(&p,crate::sir_verify::VerificationLimits::default()).unwrap();
        let layout=Layout::new(&p.funcs[0],&[2,4],3,&metadata).unwrap();
        let contracts=Contracts::analyze(&p,10_000).unwrap();let mut fuel=1_000_000;
        let caller=Frame {reachable:true,local_storage:HashMap::new(),locals:vec![],bytes:layout.initial(),generations:7,memory:Some(crate::sir_loan_memory::Memory {cells:vec![Default::default();3],dirty:vec![false;3],..Default::default()})};
        let mut run=Run {contracts:&contracts,layout:&layout,fuel:&mut fuel,active:vec![],completed:vec![],cache_bytes:0,state_bytes:0,aggregates:vec![],aggregate_bytes:0,cycles:vec![],cycle_bytes:0,cycle_changed:false,storage_ids:HashMap::new()};
        let args=vec![Argument {number:Some(40),..Default::default()},owner_argument(2)];
        for n in 41..72{let mut args=args.clone();args[0].number=Some(n);run.active.push(Invocation {name:"f",args,bytes:caller.bytes.clone(),generations:caller.generations,memory:caller.memory.clone()});}
        let g=&contracts.graphs["f"];
        let generalized=run.numeric_context(g,&args,&caller).unwrap().unwrap();assert_eq!(generalized[0].number,None);assert!(generalized[1]==args[1]);
        for variation in 0..9{
            let mut changed=args.clone();let mut state=caller.clone();
            match variation{
                0=>changed[0].loans=8,1=>changed[0].length_objects=8,2=>changed[0].length_dirty=true,
                3=>changed[1]=owner_argument(4),4=>state.generations=3,
                5=>layout.define(&mut state.bytes,2),
                6=>state.memory.as_mut().unwrap().cells[1].summary.invalid=true,
                7=>state.memory.as_mut().unwrap().may_live=2,
                _=>state.memory.as_mut().unwrap().renewed=2,
            }
            assert!(run.numeric_context(g,&changed,&state).unwrap().is_none(),"variation {variation} must stay in the context key");
        }
    }

    #[test]
    fn nominal_capability_join_cannot_fabricate_a_global_pointer(){
        let a=Argument {storage:Some(1),..Default::default()};let b=Argument {storage:Some(2),..Default::default()};
        let joined=a.join(b);assert!(joined.storage.is_none());assert!(joined.descriptor.is_none());assert!(joined.unproved);
    }

}
