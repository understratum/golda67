//! Flow-sensitive local/indirect owner-loan invalidation, over the same control-flow
//! graph as definite initialization. A borrow is a value snapshot, not a bit
//! attached to an allocation site: a fresh borrow cannot revive an old alias.
//! This is deliberately conservative across owner moves and unknown calls.
use crate::{ast::*,diag::Diagnostic,sir_init::Node,sir_verify::expr_children,stdlib::StdFn,verifier_budget as vb};
use std::collections::{HashMap,HashSet,VecDeque};
use crate::sir_descriptors::{Descriptor,Encoding};
#[derive(Clone,Copy)]
pub(crate) enum Event<'a> {
    Eval(&'a SirExpr), Bind(usize,&'a SirExpr), Store(usize,&'a SirExpr), Consume(usize,&'a SirExpr), ConsumeField(usize,usize,&'a SirExpr),
    Vector {dst:usize,a:usize,b:Option<usize>,read_dst:bool,len:Option<usize>,count:usize,reduction:bool}, Select(&'a SirExpr,&'a SirExpr,&'a SirExpr), Return(&'a SirExpr), Tail(&'a [SirExpr]), Reenter, Exit,
}
#[derive(Clone,Copy,PartialEq,Eq)]
struct Value { shared:u128,loans:u128, invalid:bool, places:u128, reads:u128, moves:u128, length_clean:bool, length_places:u128, length_loans:u128, length_shared:u128, descriptor:Option<Descriptor>, number:Option<i64>, length_token:Option<usize>, unproved_address:bool, ticket_origin:u16 }
impl Default for Value {
    fn default()->Self {Self {shared:0,loans:0,invalid:false,places:0,reads:0,moves:0,length_clean:true,length_places:0,length_loans:0,length_shared:0,descriptor:None,number:None,length_token:None,unproved_address:false,ticket_origin:0}}
}
impl Value {
    // All address/content facts are may facts. Clean metadata is the opposite:
    // it must hold on every predecessor before length extraction drops a loan.
    fn join(self,b:Self)->Self {Self {shared:self.shared|b.shared,loans:self.loans|b.loans,invalid:self.invalid|b.invalid,places:self.places|b.places,reads:self.reads|b.reads,moves:self.moves|b.moves,length_clean:self.length_clean&&b.length_clean,length_places:self.length_places|b.length_places,length_loans:self.length_loans|b.length_loans,length_shared:self.length_shared|b.length_shared,descriptor:match (self.descriptor,b.descriptor) {(Some(a),Some(b))=>a.merge(b),_=>None},number:if self.number==b.number {self.number}else{None},length_token:if self.length_token==b.length_token {self.length_token}else{None},unproved_address:self.unproved_address||b.unproved_address,ticket_origin:if self.ticket_origin==b.ticket_origin{self.ticket_origin}else{0}}}
    fn stored(self)->Self {Self {reads:0,moves:0,..self}}
    fn argument(self)->crate::sir_memory_contracts::Argument{crate::sir_memory_contracts::Argument {descriptor:self.descriptor,number:self.number,length_token:self.length_token,unproved:self.unproved_address,aggregate:None,loans:self.loans,shared:self.shared,objects:self.places,invalid:self.invalid,length_dirty:!self.length_clean,length_objects:self.length_places,length_loans:self.length_loans,length_shared:self.length_shared,storage:None}}
    fn from_argument(a:crate::sir_memory_contracts::Argument)->Self{Self {descriptor:a.descriptor,number:a.number,length_token:a.length_token,unproved_address:a.unproved,loans:a.loans,shared:a.shared,places:a.descriptor.map_or(a.objects,|d|d.object),invalid:a.invalid,length_clean:!a.length_dirty,length_places:a.length_objects,length_loans:a.length_loans,length_shared:a.length_shared,..Self::default()}}

}
#[derive(Clone)]
struct State {values:Vec<Value>,memory:Vec<Value>,fields:Vec<Value>,pairs:Vec<bool>,local_pairs:Vec<bool>,pending_aggregate:Option<(usize,Vec<Value>)>,returned:bool,heap:HashMap<usize,Vec<Value>>,heap_live:u128,live:u128,generations:u128,bytes:crate::sir_byte_masks::Facts}
fn error(f:&SirFunc,msg:&str)->Diagnostic {Diagnostic::error("E0901",format!("resource lifetime in `{}`: {msg}",f.name),f.span,"invalid linear owner or borrowed-alias lifetime")}
// Recover an exact incoming parameter from a variable or from an immutable
// reconstructed aggregate field. The caller validates every prologue binding
// before using this helper. Walk backwards in case a slot is rebound.
fn forwarded_parameter(f:&SirFunc,prologue:&[SirStmt],expr:&SirExpr)->Option<usize> {
    let slot=match expr {
        SirExpr::Var(slot)=>*slot,
        SirExpr::FieldLoad {base_slot,offset_slots}=>{
            let fields=prologue.iter().rev().find_map(|stmt|match stmt {
                SirStmt::Let {slot,init:SirExpr::StructLit {slot:struct_slot,fields}} if slot==base_slot && slot==struct_slot=>Some(fields),
                _=>None,
            })?;
            let SirExpr::Var(slot)=fields.get(*offset_slots)? else{return None};
            *slot
        }
        _=>return None,
    };
    f.params.iter().position(|(_,_,param)|*param==slot)
}
// Only recognize side-effect-free forwarding wrappers whose body consists of
// parameter aggregate reconstruction and a single tail call. No statement or
// expression that can branch, mutate, project a slice or compute a ticket is
// treated as proof. Depth bounds both recursion and cycles. Unknown wrappers
// keep the existing conservative best-effort behavior.
fn forwarded_region_pair(funcs:&HashMap<&str,&SirFunc>,name:&str,depth:usize)->Option<(usize,usize)> {
    if depth>12 {return None;}
    let f=*funcs.get(name)?;
    if crate::sir_descriptors::region_ticket_call(name) {
        let index=f.params.iter().position(|(_,ty,_)|matches!(ty,Type::Slice {..}))?;
        return (index+1<f.params.len()).then_some((index,index+1));
    }
    let (last,prologue)=f.body.split_last()?;
    let SirStmt::Return(Some(SirExpr::Call {func_name,args}))=last else{return None};
    for stmt in prologue {
        let SirStmt::Let {slot,init:SirExpr::StructLit {slot:struct_slot,fields}}=stmt else{return None};
        if slot!=struct_slot || f.params.iter().any(|(_,_,p)|p==slot) || !fields.iter().all(|e|matches!(e,SirExpr::Var(s) if f.params.iter().any(|(_,_,p)|p==s))) {return None;}
    }
    if !args.iter().all(|arg|matches!(arg,SirExpr::Var(_)|SirExpr::Int(_)|SirExpr::FieldLoad {..})) {return None;}
    let (region,ticket)=forwarded_region_pair(funcs,func_name,depth+1)?;
    let region=forwarded_parameter(f,prologue,args.get(region)?)?;
    let ticket=forwarded_parameter(f,prologue,args.get(ticket)?)?;
    Some((region,ticket))
}
// Complementary direct forwarding proof for a wrapper's returned allocation.
// This cannot establish validity, uniqueness, or what happens in unsupported
// wrappers; it only carries an exact known backing identity for diagnostics.
fn forwarded_region_result(funcs:&HashMap<&str,&SirFunc>,name:&str,depth:usize)->Option<usize> {
    if depth>12 {return None;}
    let f=*funcs.get(name)?;
    if matches!(name,"__std_mem_pool_runtime_region_alloc"|"__std_mem_pool_runtime_region_alloc_zeroed"|"__std_mem_pool_runtime_region_resize") {
        return f.params.iter().position(|(_,ty,_)|matches!(ty,Type::Slice {..}));
    }
    let (last,prologue)=f.body.split_last()?;
    let SirStmt::Return(Some(SirExpr::Call {func_name,args}))=last else{return None};
    for stmt in prologue {
        let SirStmt::Let {slot,init:SirExpr::StructLit {slot:struct_slot,fields}}=stmt else{return None};
        if slot!=struct_slot || f.params.iter().any(|(_,_,p)|p==slot) || !fields.iter().all(|e|matches!(e,SirExpr::Var(s) if f.params.iter().any(|(_,_,p)|p==s))) {return None;}
    }
    if !args.iter().all(|arg|matches!(arg,SirExpr::Var(_)|SirExpr::Int(_)|SirExpr::FieldLoad {..})) {return None;}
    let index=forwarded_region_result(funcs,func_name,depth+1)?;
    forwarded_parameter(f,prologue,args.get(index)?)
}
struct Model<'a,'e> {
    allocation_pool:u128,heap_budget:usize,
    effects:&'e crate::sir_effects::Summaries<'a>,
    layouts:&'a crate::sir_layout::Layouts<'a>, strings:&'a [String], funcs:&'a HashMap<&'a str,&'a SirFunc>,
    f:&'a SirFunc,ids:HashMap<*const SirExpr,usize>,owners:Vec<u128>,owner_fields:Vec<Vec<(usize,u128)>>,places:Vec<u128>,temps:HashMap<*const SirExpr,u128>,cells:usize,size:usize,
    byte_layout:crate::sir_byte_masks::Layout,
    address_operands:HashSet<*const SirExpr>,
    precise_calls:HashSet<*const SirExpr>,
    parts:Vec<Option<(usize,usize)>>,field_count:usize,field_types:Vec<Option<&'a Type>>,
    stores:HashMap<*const SirExpr,(usize,Option<&'a SirExpr>,Option<usize>)>,
}
impl Model<'_,'_> {
    fn id(&self,e:&SirExpr)->usize {self.ids[&std::ptr::from_ref(e)]}
    fn owner_mask(&self,slot:usize,base:usize,count:usize)->u128 {
        self.owner_fields.get(slot).into_iter().flatten().filter(|(offset,_)|*offset>=base&&offset.saturating_sub(base)<count).fold(0,|mask,(_,owner)|mask|*owner)
    }
    fn local_value(&self,state:&State,slot:usize)->Value{
        let mut value=state.values[slot];
        if let Type::AbiWord {view,lane}=&self.f.locals[slot].ty{if let Some(pair)=slot.checked_sub(usize::from(*lane)){if state.local_pairs.get(pair)==Some(&true){
            let token=self.size+self.field_count+pair;
            if *lane==0{if value.descriptor.is_none(){let mut d=self.parameter_descriptor(view,token).unwrap();d.object=if value.places==0{1}else{value.places};d.offset=None;if !matches!(view.as_ref(),Type::Ref(_)){d.bytes=None;d.len=None;}d.token=Some(token);value.descriptor=Some(d);value.places=d.object;}else{value.descriptor.as_mut().unwrap().token=Some(token);}}
            else if value.number.is_none(){value.length_token=Some(token);}
        }}}value
    }
    fn update_local_pair(&self,state:&mut State,slot:usize){
        if let Type::AbiWord {view,lane}=&self.f.locals[slot].ty{if let Some(pair)=slot.checked_sub(usize::from(*lane)){if matches!(self.f.locals.get(pair+1).map(|l|&l.ty),Some(Type::AbiWord {view:v,lane:1}) if v==view)&&matches!(&self.f.locals[pair].ty,Type::AbiWord {view:v,lane:0} if v==view){
            let p=state.values[pair];let n=state.values[pair+1];state.local_pairs[pair]=!p.invalid&&!n.invalid&&((p.number==Some(0)&&n.number==Some(0))||p.descriptor.is_some_and(|d|d.repack(n.number,n.length_token,self.size+self.field_count+pair).is_ok()));
        }}}
    }

    fn check_pair(&self,p:Value,n:Value,pe:&SirExpr,ne:&SirExpr,state:&State)->Result<(),Diagnostic>{
        if p.invalid||n.invalid||p.unproved_address{return Err(error(self.f,"invalid typed pointer/length storage pair"));}
        if p.number==Some(0)&&n.number==Some(0){return Ok(());}
        let d=p.descriptor.ok_or_else(||error(self.f,"typed pointer storage lacks resolved provenance"))?;
        if let Err(m)=d.repack(n.number,n.length_token,self.size){if self.guarded_pack(pe,ne,state,self.size,&mut 128).is_none(){return Err(error(self.f,m));}}
        Ok(())
    }
    fn outputs(&self,state:&State)->Result<(),Diagnostic>{
        for(_,ty,slot)in &self.f.params{if let Type::Sret(name)=ty{
            let target=state.values[*slot];self.require_bytes(state,target,None,None)?;
            for field in 0..self.layouts.sret_bytes(name)?/8{if let Some(Type::AbiWord {view,lane:0})=self.layouts.field(&Type::Struct(name.clone()),field){
                let p=self.field(state,target.places,field);let n=self.field(state,target.places,field+1);
                self.expect_descriptor(p,&Type::AbiWord {view:view.clone(),lane:0},true)?;
                if p.number==Some(0)&&n.number==Some(0){continue;}
                let d=p.descriptor.ok_or_else(||error(self.f,"output pointer lacks descriptor"))?;
                d.repack(n.number,n.length_token,self.size+field).map_err(|m|error(self.f,m))?;
                if p.invalid||n.invalid||p.loans!=0||d.object&!1!=0{return Err(error(self.f,"invalidated or local-frame loan in aggregate output"));}
            }}
        }}Ok(())
    }

    fn expect_descriptor(&self,mut value:Value,ty:&Type,check:bool)->Result<Value,Diagnostic> {
        if check&&value.unproved_address&&matches!(ty,Type::Slice {..}|Type::Str) {return Err(error(self.f,"address arithmetic lacks a checked byte descriptor"));}
        if let Type::AbiWord {view,lane:0}=ty{
            if value.descriptor.is_none()&&value.number==Some(0){return Ok(value);}
            if check&&value.descriptor.is_none()&&value.number!=Some(0){return Err(error(self.f,"typed ABI pointer lane lacks checked provenance"));}
            return self.expect_descriptor(value,view,check);
        }
        if matches!(ty,Type::Sret(_))&&check&&(value.descriptor.is_none()||value.unproved_address){return Err(error(self.f,"SRET capability lacks resolved storage provenance"));}
        let Some(mut d)=value.descriptor else{if check&&matches!(ty,Type::Slice {..}|Type::Str|Type::Ref(_)){return Err(error(self.f,"typed view boundary lacks a checked byte descriptor"));}return Ok(value);};
        let (elem,mutable)=match ty {
            Type::Sret(name)=>{
                let bytes=self.layouts.sret_bytes(name)? as u64;
                if check&&(d.offset.is_none()||d.bytes!=Some(bytes)||!d.writable){return Err(error(self.f,"SRET descriptor extent or mutability disagrees with schema"));}
                value.descriptor=Some(d);return Ok(value);
            },
            Type::Ref(elem)=>{if check {d.access(8,false).map_err(|m|error(self.f,m))?;if d.len!=Some(1)||d.bytes.is_none_or(|n|n<8){return Err(error(self.f,"shared reference lacks one complete scalar referent"));}if d.encoding!=Encoding::of(elem){return Err(error(self.f,"shared reference referent encoding changed by erased packing"));}}d.writable=false;value.shared|=d.object;value.descriptor=Some(d);return Ok(value);},
            Type::Slice {elem,mutable}=>(elem.as_ref(),*mutable),
            Type::Str=>{
                if check {d.access(1,false).map_err(|m|error(self.f,m))?;}
                d.writable=false;d.stride=Some(1);d.encoding=Encoding::Bytes;
                if let Some(len)=d.len {d.bytes=Some(len);}
                value.descriptor=Some(d);return Ok(value);
            }
            _=>return Ok(value),
        };
        let width=u8::try_from(self.layouts.bytes(elem)?).map_err(|_|error(self.f,"descriptor element exceeds supported byte width"))?;
        // Erased heap constructors reserve only one qword per element,
        // including when the runtime count is unknown to this analysis.
        if check&&d.stride.is_none()&&d.encoding==Encoding::Opaque&&width>8 {return Err(error(self.f,"heap descriptor element exceeds its qword reservation"));}
        if check {d.access(width,mutable).map_err(|m|error(self.f,m))?;
            if d.offset.is_some_and(|offset|offset%u64::from(width)!=0){return Err(error(self.f,"descriptor offset violates target alignment"));}
        }
        let encoding=Encoding::of(elem);
        if check&&d.encoding!=Encoding::Opaque&&d.encoding!=encoding {return Err(error(self.f,"descriptor element encoding changed by erased packing"));}
        d.stride=Some(width);d.encoding=encoding;d.writable&=mutable;
        if let Some(len)=d.len {d.bytes=len.checked_mul(u64::from(width));}
        value.descriptor=Some(d);Ok(value)
    }
    fn parameter_descriptor(&self,ty:&Type,slot:usize)->Option<Descriptor> {
        match ty {
            Type::OwnedBuf|Type::MappedPages|Type::DmaBuf|Type::DmaInFlight=>Some(Descriptor {object:self.places.get(slot).copied().unwrap_or(1),offset:Some(0),generation:Some(slot),bytes:None,len:None,stride:Some(8),encoding:Encoding::Opaque,writable:true,token:Some(slot)}),
            Type::AbiWord {view,lane:0}=>self.parameter_descriptor(view,slot),
            Type::Sret(name)=>Some(Descriptor {object:self.places[slot],offset:Some(0),generation:Some(slot),bytes:Some(self.layouts.sret_bytes(name).ok()? as u64),len:Some((self.layouts.sret_bytes(name).ok()?/8) as u64),stride:Some(8),encoding:Encoding::Opaque,writable:true,token:Some(slot)}),
            Type::Slice {elem,mutable}=>Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:None,len:None,stride:u8::try_from(self.layouts.bytes(elem).ok()?).ok(),encoding:Encoding::of(elem),writable:*mutable,token:Some(slot)}),
            Type::Ref(elem)=>Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:Some(8),len:Some(1),stride:Some(8),encoding:Encoding::of(elem),writable:false,token:Some(slot)}),
            Type::Str=>Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:None,len:None,stride:Some(1),encoding:Encoding::Bytes,writable:false,token:Some(slot)}),
            _=>None,
        }
    }
    // A lowered fat pair may be two Selects with the SAME side-effect-free
    // tag condition. Prove each pointer/length arm together, not the unsound
    // Cartesian product of their independent CFG merges. This is bounded and
    // never speculates a memory load from an inactive ADT arm.
    fn guarded_pack(&self,p:&SirExpr,n:&SirExpr,state:&State,fresh:usize,work:&mut usize)->Option<Descriptor> {
        if *work==0 {return None;}*work-=1;
        fn same_guard(a:&SirExpr,b:&SirExpr,work:&mut usize)->bool {
            if *work==0 {return false;}*work-=1;
            match (a,b) {
                (SirExpr::Var(a),SirExpr::Var(b))=>a==b,
                (SirExpr::FieldLoad {base_slot:a,offset_slots:i},SirExpr::FieldLoad {base_slot:b,offset_slots:j})=>a==b&&i==j,
                (SirExpr::Int(a),SirExpr::Int(b))=>a==b,
                (SirExpr::Bool(a),SirExpr::Bool(b))=>a==b,
                (SirExpr::Unary {op:UnaryOp::Not,expr:a},SirExpr::Unary {op:UnaryOp::Not,expr:b})=>same_guard(a,b,work),
                (SirExpr::Binary {op:a,lhs:al,rhs:ar,..},SirExpr::Binary {op:b,lhs:bl,rhs:br,..}) if a==b&&matches!(a,BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge|BinOp::And|BinOp::Or)=>same_guard(al,bl,work)&&same_guard(ar,br,work),
                _=>false,
            }
        }
        if let (SirExpr::Select {cond:a,then_val:ap,else_val:bp},SirExpr::Select {cond:b,then_val:an,else_val:bn})=(p,n) {
            if !same_guard(a,b,work){return None;}
            let a=self.guarded_pack(ap,an,state,fresh,work)?;let b=self.guarded_pack(bp,bn,state,fresh,work)?;
            let mut out=a.merge(b)?;out.token=Some(fresh);return Some(out);
        }
        let value=|e:&SirExpr|match e {SirExpr::Int(n)=>Some(Value {number:Some(*n),..Value::default()}),SirExpr::Bool(b)=>Some(Value {number:Some(i64::from(*b)),..Value::default()}),SirExpr::Var(s)=>Some(self.local_value(state,*s)),SirExpr::FieldLoad {base_slot,offset_slots}=>Some(self.field(state,self.places[*base_slot],*offset_slots)),_=>self.ids.get(&std::ptr::from_ref(e)).and_then(|i|state.values.get(*i)).copied()};
        let mut pointer=value(p)?.descriptor;
        if let SirExpr::StdCall {func:StdFn::FatPtrRawPtr,args}=p{if let SirExpr::Var(s)=args[0]{pointer=state.values[s].descriptor;}}

        if let SirExpr::StdCall {func:StdFn::FatPtrRawPtr,args}=p {
            if let SirExpr::StrId(i)=args[0] {let len=self.strings[i].len() as u64;pointer=Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:Some(len),len:Some(len),stride:Some(1),encoding:Encoding::Bytes,writable:false,token:Some(self.id(p))});}
        }
        let mut length=value(n)?;
        if let SirExpr::StdCall {func:StdFn::FatPtrRawLen,args}=n{if let SirExpr::Var(s)=args[0]{if let Some(d)=state.values[s].descriptor{length.number=d.len.and_then(|n|i64::try_from(n).ok());length.length_token=d.token;}}}

        if let SirExpr::StdCall {func:StdFn::FatPtrRawLen,args}=n {if let SirExpr::StrId(i)=args[0] {length.number=i64::try_from(self.strings[i].len()).ok();}}
        if pointer.is_none()&&value(p)?.number==Some(0)&&length.number==Some(0){pointer=Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:Some(0),len:Some(0),stride:None,encoding:Encoding::Opaque,writable:true,token:Some(fresh)});}
        pointer?.repack(length.number,length.length_token,fresh).ok()
    }
    // Backward value liveness over the *same* execution graph. Dead reference
    // snapshots do not freeze objects forever. Unknown branch outcomes union.
    fn reference_liveness(&self,nodes:&[Node<'_>],fuel:&mut usize,state_bytes:usize)->Result<Vec<Vec<u64>>,Diagnostic>{
        let words=self.size.div_ceil(64);
        let bytes=nodes.len().checked_mul(words).and_then(|n|n.checked_mul(8));
        if bytes.map_or(true,|n|n>16*1024*1024||n.checked_add(state_bytes).map_or(true,|total|total>64*1024*1024)){return Err(error(self.f,"shared-reference liveness state limit"));}
        let mut live=vec![vec![0u64;words];nodes.len()];
        let mut predecessors=vec![Vec::new();nodes.len()];
        for (n,node) in nodes.iter().enumerate(){for &s in node.next.as_slice(){vb::charge_nodes(1,self.f.span)?;predecessors[s].push(n);}}
        let mut queue:VecDeque<_>=(0..nodes.len()).rev().collect();let mut queued=vec![true;nodes.len()];
        while let Some(n)=queue.pop_front(){queued[n]=false;vb::charge_node(self.f.span)?;
            let work=words+nodes[n].next.as_slice().len()*words+1;
            vb::charge_work(work,self.f.span)?;
            *fuel=fuel.checked_sub(work).ok_or_else(||error(self.f,"shared-reference liveness work limit"))?;
            let mut bits=vec![0u64;words];for &s in nodes[n].next.as_slice(){for (a,b) in bits.iter_mut().zip(&live[s]){*a|=*b;}}
            let mut use_ids=Vec::new();let mut def=None;
            match nodes[n].event {
                Some(Event::Eval(e))=>{
                    def=Some(self.id(e));
                    match e {SirExpr::Var(s)=>use_ids.push(*s),SirExpr::FieldLoad {base_slot,..}|SirExpr::Index {base_slot,..}|SirExpr::SafeGetOr {base_slot,..}=>use_ids.push(*base_slot),SirExpr::StdCall {args,..}=>use_ids.extend(args.iter().map(|a|self.id(a))),SirExpr::Call {args,..}=>use_ids.extend(args.iter().map(|a|self.id(a))),_=>{}}
                }
                Some(Event::Bind(s,e))=>{def=Some(s);use_ids.push(self.id(e));}
                Some(Event::Store(s,e)|Event::Consume(s,e))=>{use_ids.push(s);use_ids.push(self.id(e));}
                Some(Event::ConsumeField(s,_,e))=>{use_ids.push(s);use_ids.push(self.id(e));}
                Some(Event::Select(out,arm,cond))=>{def=Some(self.id(out));use_ids.extend([self.id(arm),self.id(cond)]);}
                Some(Event::Return(e))=>use_ids.push(self.id(e)),
                Some(Event::Tail(args))=>use_ids.extend(args.iter().map(|e|self.id(e))),
                Some(Event::Vector {dst,a,b,len,..})=>{use_ids.extend([dst,a]);use_ids.extend(b);use_ids.extend(len);},
                Some(Event::Reenter)=>bits.fill(0),
                _=>{},
            }
            if let Some(id)=def {bits[id/64]&=!(1u64<<(id%64));}
            for id in use_ids {bits[id/64]|=1u64<<(id%64);}
            if bits!=live[n]{live[n]=bits;for &p in &predecessors[n]{if !queued[p]{queued[p]=true;queue.push_back(p);}}}
        }
        Ok(live)
    }
    // D4: two view slots of one object that are live at the same program point,
    // with at least one declared `&mut [T]` and ranges not proven disjoint, are
    // rejected. Mutability comes from the slot's declared type, not from the
    // descriptor (SliceFromBuf always sets writable). Owners and temporaries are
    // not views and are skipped. Unknown bounds stay overlapping (fail-closed).
    // Copies of one loan share a token and count once. Shared+shared coexist.
    fn check_exclusive_loans(&self,state:&State,bits:&[u64],derived:Option<usize>)->Result<(),Diagnostic>{
        let mut live=Vec::new();
        for (id,v) in state.values.iter().enumerate().take(self.f.locals.len()){
            if derived==Some(id)||!bits.get(id/64).is_some_and(|w|(w>>(id%64))&1!=0)||v.invalid{continue}
            let Some(d)=v.descriptor else {continue};
            // Frontend operand snapshots sequence call arguments (ordinary calls may
            // intentionally alias slice arguments; see slice_call_alias_tests). They
            // are not user bindings, so they are not D4 loans. Call-argument aliasing
            // stays N/A for D4 (source-level, A3).
            // Inlined callee parameters/locals (`__inl_*`) are call-argument bindings: they
            // are live only inside the inlined body, which finishes before the caller
            // continues, and the callee cannot reach caller storage except through
            // arguments (call-argument aliasing, N/A for D4, A3).
            if self.f.locals[id].name=="__operand_snapshot"||self.f.locals[id].name.starts_with("__inl_"){continue}
            let Type::Slice {mutable,..}=&self.f.locals[id].ty else {continue};
            live.push((d,*mutable));
        }
        for i in 0..live.len(){for j in i+1..live.len(){
            let ((a,ma),(b,mb))=(live[i],live[j]);
            if a.token.is_some()&&a.token==b.token{continue}
            if !(ma||mb){continue}
            if crate::sir_descriptors::local_ranges_may_overlap(a,b){return Err(error(self.f,"mutable and shared views of one object are live together or not proven disjoint"));}
        }}
        Ok(())
    }
    fn frozen(&self,state:&State,live:Option<&[u64]>)->u128 {
        let Some(live)=live else{return 0;};let mut frozen=0;let mut places=0;
        for (word,&bits) in live.iter().enumerate(){let mut bits=bits;while bits!=0{let bit=bits.trailing_zeros() as usize;bits&=bits-1;let v=state.values[word*64+bit];frozen|=v.shared;places|=v.places;}}
        frozen|self.load(state,self.reachable(state,places)).shared
    }
    fn invalidate(&self,state:&mut State,owner:u128){
        for value in state.values.iter_mut().chain(&mut state.memory).chain(&mut state.fields).chain(state.heap.values_mut().flatten()) {if value.loans&owner!=0{value.invalid=true;}}
    }
    fn load(&self,state:&State,mut places:u128)->Value {
        let mut result=Value::default();
        while places!=0 {let i=places.trailing_zeros() as usize;places&=places-1;result=result.join(state.memory[i]);}
        result.stored()
    }
    fn field(&self,state:&State,mut places:u128,index:usize)->Value {
        let mut result=None;
        while places!=0{let cell=places.trailing_zeros() as usize;places&=places-1;
            let value=if let Some(words)=state.heap.get(&cell){words.get(index).copied().unwrap_or(state.memory[cell])}else if let Some((base,n))=self.parts[cell]{if index<n{
                let mut v=state.fields[base+index];
                if let Some(Type::AbiWord {view,lane})=self.field_types[base+index]{let pair=base+index-usize::from(*lane);if state.pairs[pair]{
                    let token=self.size+pair;
                    if *lane==0&&v.descriptor.is_none(){let mut d=self.parameter_descriptor(view,token).unwrap();d.object=if v.places==0{1}else{v.places};d.offset=None;if !matches!(view.as_ref(),Type::Ref(_)){d.bytes=None;d.len=None;}d.token=Some(token);v.descriptor=Some(d);v.places=d.object;}
                    if *lane==1&&v.number.is_none(){v.length_token=Some(token);}
                    // If pointer precision survived a join but its paired
                    // numeric length did not, retain their checked relational
                    // certificate with the pair's common snapshot token.
                    if *lane==0{if let Some(d)=&mut v.descriptor{d.token=Some(token);}}
                }}v
            }else{state.memory[cell]}}else{state.memory[cell]};
            result=Some(result.map_or(value,|a:Value|a.join(value)));
        }result.unwrap_or_default().stored()
    }
    // A scalar tag/count observed through SRET is not an address of its
    // backing frame. Keep real descriptors (including erased pointer words),
    // and aggregate referents, rather than granting numeric payloads identity.
    fn input_origins(&self,state:&State,value:Value,ty:&Type)->u128 {
        if matches!(ty,Type::Sret(_)){return 0;}
        if matches!(ty,Type::Struct(_)) {let data=self.load(state,self.reachable(state,value.places));return data.descriptor.map_or(data.places,|d|d.object);}
        value.descriptor.map_or_else(||if value.unproved_address||matches!(ty,Type::Str|Type::Slice {..}|Type::Ref(_)|Type::OwnedBuf|Type::MappedPages|Type::DmaBuf|Type::DmaInFlight|Type::AbiWord {lane:0,..}){value.places}else{0},|d|d.object)
    }
    fn memory_places(value:Value)->u128{value.descriptor.map_or(value.places,|d|d.object)}
    fn word_index(value:Value,index:Option<i64>,width:u8)->Option<usize>{
        if width!=8{return None;}let offset=value.descriptor.map_or(Some(0),|d|d.offset)?;let index=u64::try_from(index?).ok()?;
        let byte=offset.checked_add(index.checked_mul(8)?)?;if byte%8!=0{return None;}usize::try_from(byte/8).ok()
    }
    fn read_word(&self,state:&State,target:Value,index:Option<i64>,width:u8)->Value{
        let places=Self::memory_places(target);if let Some(index)=Self::word_index(target,index,width){self.field(state,places,index)}else{self.load(state,self.reachable(state,places))}
    }
    fn write_word(&self,state:&mut State,target:Value,index:Option<i64>,width:u8,value:Value,check:bool)->Result<(),Diagnostic>{
        let places=Self::memory_places(target);
        if places.count_ones()==1{let cell=places.trailing_zeros() as usize;if let Some(words)=state.heap.get_mut(&cell){
            if let Some(index)=Self::word_index(target,index,width){if let Some(word)=words.get_mut(index){*word=word.join(value.stored());state.memory[cell]=words.iter().copied().reduce(Value::join).unwrap_or_default();return Ok(());}}
            for word in words{*word=word.join(value.stored());}state.memory[cell]=state.memory[cell].join(value.stored());return Ok(());
        }}
        if let Some(index)=Self::word_index(target,index,width){
            if places.count_ones()==1{let cell=places.trailing_zeros() as usize;if let Some((base,n))=self.parts[cell]{if index<n{
                // Ordinary owner/array stores retain may-loans on overwrite.
                // Unlike typed aggregate fields, a raw word has no exclusive
                // pointer-erasure contract.
                let joined=state.fields[base+index].join(value.stored());return self.write_field(state,places,index,joined,check);
            }}}
        }self.write(state,places,value,check)
    }
    fn write_field(&self,state:&mut State,places:u128,index:usize,value:Value,check:bool)->Result<(),Diagnostic>{
        if check&&(places==0||value.invalid){return Err(error(self.f,"invalid typed field store"));}
        let mut targets=places;
        while targets!=0{let cell=targets.trailing_zeros() as usize;targets&=targets-1;
            if let Some((base,n))=self.parts[cell]{if index<n{
                let value=if let Some(ty)=self.field_types[base+index]{self.expect_descriptor(value,ty,check)?}else{value};
                let dest=&mut state.fields[base+index];*dest=if places.count_ones()==1{value.stored()}else{dest.join(value.stored())};
                let pair=match self.field_types[base+index]{Some(Type::AbiWord {lane,..})=>Some(base+index-usize::from(*lane)),_=>None};
                if let Some(pair)=pair{let p=state.fields[pair];let l=state.fields[pair+1];state.pairs[pair]=!p.invalid&&!l.invalid&&((p.number==Some(0)&&l.number==Some(0))||p.descriptor.is_some_and(|d|d.repack(l.number,l.length_token,self.size+pair).is_ok()));}
                state.memory[cell]=state.fields[base..base+n].iter().copied().reduce(Value::join).unwrap_or_default();continue;
            }}self.write(state,1u128<<cell,value,check)?;
        }Ok(())
    }
    fn write(&self,state:&mut State,mut places:u128,value:Value,check:bool)->Result<(),Diagnostic>{
        if check&&places==0{return Err(error(self.f,"indirect store without a resolved memory place"));}
        if check&&value.invalid{return Err(error(self.f,"indirect store of an invalidated loan"));}
        // Cell zero represents caller/global/unknown external memory. No local
        // resource loan may escape into that lifetime domain.
        if check&&places&1!=0&&value.loans!=0{return Err(error(self.f,"indirect loan escapes to external memory"));}
        while places!=0 {let i=places.trailing_zeros() as usize;places&=places-1;state.memory[i]=state.memory[i].join(value.stored());if let Some(words)=state.heap.get_mut(&i){for word in words{*word=word.join(value.stored());}}if let Some((base,n))=self.parts[i]{for field in &mut state.fields[base..base+n]{*field=field.join(value.stored());}state.pairs[base..base+n].fill(false);}}
        Ok(())
    }
    fn reachable(&self,state:&State,places:u128)->u128 {
        let mut all=places;
        loop {let next=all|self.load(state,all).places;if next==all{return all;}all=next;}
    }
    fn require_bytes(&self,state:&State,value:Value,relative:Option<u64>,count:Option<u64>)->Result<(),Diagnostic>{
        let (objects,offset,count)=if let Some(d)=value.descriptor{
            let objects=if d.object!=0{d.object}else{value.places};
            if relative.is_none(){(objects,d.offset,if d.len.is_none(){None}else{d.bytes})}else{(objects,d.offset.zip(relative).and_then(|(a,b)|a.checked_add(b)),count)}
        }else{(value.places,relative,count)};
        if count!=Some(0)&&objects&!state.generations!=0{return Err(error(self.f,"descriptor generation is retired or invalidated"));}
        if !self.byte_layout.initialized(&state.bytes,objects,offset,count){return Err(crate::sir_byte_masks::Layout::error(self.f,"read before definite initialization of indirect object bytes"));}Ok(())
    }
    fn write_bytes(&self,state:&mut State,value:Value,relative:Option<u64>,count:Option<u64>){
        let (objects,offset)=if let Some(d)=value.descriptor{(if d.object!=0{d.object}else{value.places},d.offset.zip(relative).and_then(|(a,b)|a.checked_add(b)))}else{(value.places,relative)};
        self.byte_layout.write(&mut state.bytes,objects,offset,count);
    }
    fn byte_event(&self,e:&SirExpr,state:&mut State,check:bool)->Result<(),Diagnostic>{
        let val=|s:&State,e:&SirExpr|s.values[self.id(e)];
        match e {
            SirExpr::Var(slot) if matches!(self.f.locals[*slot].ty,Type::Array(..)|Type::Struct(_))&&!self.address_operands.contains(&std::ptr::from_ref(e))=>{
                if check{self.require_bytes(state,Value {places:self.places[*slot],..Value::default()},Some(0),self.byte_layout.extent(self.places[*slot]))?;}
            }
            SirExpr::FieldLoad {base_slot,offset_slots}=>{if check{self.require_bytes(state,Value {places:self.places[*base_slot],..Value::default()},Some(*offset_slots as u64*8),Some(8))?;}},
            SirExpr::StdCall {func:StdFn::SretStore {field},args}=>{
                let target=val(state,&args[0]);
                if check&&target.descriptor.is_none(){return Err(error(self.f,"SRET write lacks physical descriptor"));}
                self.write_bytes(state,target,Some(*field as u64*8),Some(8));
            },
            SirExpr::Index {base_slot,idx,elem_size}=>{
                let number=if let SirExpr::Int(n)=idx.as_ref(){Some(*n)}else{None};
                let Type::Array(_,len)=self.f.locals[*base_slot].ty else{unreachable!()};
                if check&&number.is_some_and(|n|n<0||n as u64>=len as u64){return Err(crate::sir_byte_masks::Layout::error(self.f,"direct index outside object extent"));}
                let offset=number.and_then(|n|u64::try_from(n).ok()).and_then(|n|n.checked_mul(*elem_size as u64));
                if check{self.require_bytes(state,Value {places:self.places[*base_slot],..Value::default()},offset,Some(*elem_size as u64))?;}
            }
            SirExpr::SafeGetOr {base_slot,idx,..}=>{
                let Type::Array(ref elem,len)=self.f.locals[*base_slot].ty else{unreachable!()};let width=self.layouts.bytes(elem)? as u64;
                let number=if let SirExpr::Int(n)=idx.as_ref(){Some(*n)}else{None};
                if number.is_some_and(|n|n<0||n as u64>=len as u64){return Ok(());}
                if check{self.require_bytes(state,Value {places:self.places[*base_slot],..Value::default()},number.and_then(|n|u64::try_from(n).ok()).and_then(|n|n.checked_mul(width)),Some(width))?;}
            }

            SirExpr::StdCall {func,args}=>{
                let read=matches!(func,StdFn::SliceGet {..}|StdFn::SliceSum {..}|StdFn::BufRead|StdFn::DmaRead|StdFn::AtomicLoad|StdFn::AtomicFetchAdd|StdFn::AtomicCas|StdFn::SharedRead {..});
                let write=matches!(func,StdFn::SliceSet {..}|StdFn::BufWrite|StdFn::DmaWrite|StdFn::AtomicStore|StdFn::AtomicFetchAdd|StdFn::AtomicCas);
                if read||write{
                    let target=val(state,&args[0]);
                    if check&&write&&target.descriptor.is_some_and(|d|d.object&!state.generations!=0){return Err(error(self.f,"write through a retired descriptor generation"));}
                    let width=match func{StdFn::SliceGet {elem_size,..}|StdFn::SliceSet {elem_size,..}|StdFn::SliceSum {elem_size,..}=>u64::from(*elem_size),_=>8};
                    let (offset,count)=if matches!(func,StdFn::SliceSum {..}){(Some(0),target.descriptor.and_then(|d|if d.len.is_some(){d.bytes}else{None}))}
                    else if matches!(func,StdFn::SharedRead {..}){(Some(0),Some(8))}
                    else{
                        let index=val(state,&args[1]).number;
                        if index.is_some_and(|n|n<0||target.descriptor.and_then(|d|d.len).is_some_and(|len|n as u64>=len)){return Ok(());}
                        (index.and_then(|n|u64::try_from(n).ok()).and_then(|n|n.checked_mul(width)),Some(width))
                    };
                    if read&&check{self.require_bytes(state,target,offset,count)?;}
                    // Runtime stores skip out-of-bounds indices. A checked
                    // physical capacity is not a must-write when the view's
                    // semantic length is unknown after a merge.
                    let definite=write&&target.descriptor.and_then(|d|d.len).zip(val(state,&args[1]).number).is_some_and(|(len,n)|n>=0&&(n as u64)<len);
                    if write&&definite{self.write_bytes(state,target,offset,count);}
                    return Ok(());
                }
                match func {
                    StdFn::FreeBuf|StdFn::DmaFree=>{
                        let source=val(state,&args[0]);let objects=source.descriptor.map_or(source.places,|d|d.object);
                        state.generations&=!objects;state.heap_live=crate::sir_loan_memory::after_free(state.heap_live,objects);
                    }
                    StdFn::BufFill|StdFn::BufCopy=>{
                        let target=val(state,&args[0]);let offset=val(state,&args[1]).number;
                        let count=val(state,&args[if *func==StdFn::BufCopy{4}else{2}]).number;
                        if offset.is_some_and(|n|n<0)||count.is_some_and(|n|n<=0){return Ok(());}
                        let mut n=offset.zip(count).and_then(|(o,n)|u64::try_from(o).ok().zip(u64::try_from(n).ok())).zip(target.descriptor.and_then(|d|d.len)).map(|((o,n),len)|n.min(len.saturating_sub(o)));
                        if *func==StdFn::BufCopy{
                            let source=val(state,&args[2]);let source_offset=val(state,&args[3]).number.and_then(|n|u64::try_from(n).ok());
                            if val(state,&args[3]).number.is_some_and(|n|n<0){return Ok(());}
                            n=n.zip(source_offset).zip(source.descriptor.and_then(|d|d.len)).map(|((n,o),len)|n.min(len.saturating_sub(o)));
                            if check{self.require_bytes(state,source,source_offset.and_then(|o|o.checked_mul(8)),n.and_then(|n|n.checked_mul(8)))?;}
                        }
                        self.write_bytes(state,target,offset.and_then(|o|u64::try_from(o).ok()).and_then(|o|o.checked_mul(8)),n.and_then(|n|n.checked_mul(8)));
                    }
                    // The full initialized byte view is required even for read:
                    // EOF/error/short read must NOT initialize the untouched tail.
                    StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrList|StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathSet|StdFn::HostXattrLpathSet|StdFn::HostXattrPathList|StdFn::HostXattrLpathList|StdFn::HostXattrPathRemove|StdFn::HostXattrLpathRemove|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostLstat|StdFn::HostReadDir|StdFn::HostReadlink|StdFn::HostReadv2|StdFn::HostPread|StdFn::HostRead|StdFn::HostWritev2|StdFn::HostPwrite|StdFn::HostWrite|StdFn::HostSocketSend|StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostSocketSendMsg|StdFn::HostSocketRecvMsg|StdFn::HostSocketSendMmsg|StdFn::HostSocketRecvMmsg|StdFn::HostGetrandom|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs=>{if check{self.require_bytes(state,val(state,&args[1]),None,None)?;if matches!(func,StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom) {self.require_bytes(state,val(state,&args[4]),None,None)?;}if matches!(func,StdFn::HostReadv2|StdFn::HostWritev2|StdFn::HostSocketSendMsg|StdFn::HostSocketRecvMsg|StdFn::HostSocketSendMmsg|StdFn::HostSocketRecvMmsg|StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathSet|StdFn::HostXattrLpathSet) {self.require_bytes(state,val(state,&args[2]),None,None)?;}if matches!(func,StdFn::HostSocketRecvMmsg) {self.require_bytes(state,val(state,&args[3]),None,None)?;}if matches!(func,StdFn::HostLstat|StdFn::HostReadlink|StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathSet|StdFn::HostXattrLpathSet|StdFn::HostXattrPathList|StdFn::HostXattrLpathList|StdFn::HostXattrPathRemove|StdFn::HostXattrLpathRemove|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs) {self.require_bytes(state,val(state,&args[0]),None,None)?;}}},                    // Metadata/address construction does not read payload.
                    StdFn::SretBorrow|StdFn::SharedBorrow|StdFn::SliceFromArray|StdFn::SliceFromBuf|StdFn::SliceSubslice {..}|StdFn::StrSlice|StdFn::SliceLen|StdFn::StrLen|StdFn::Len|StdFn::BufLen|StdFn::FatPtrMake|StdFn::FatPtrRawPtr|StdFn::FatPtrRawLen|StdFn::BlackBox|StdFn::DmaSubmit|StdFn::DmaComplete|StdFn::TryResizeBuf|StdFn::EmptyBuf|StdFn::AllocBuf|StdFn::DmaAlloc|StdFn::SchedFree=>{},
                    _=>if check{for arg in args {let value=val(state,arg);if value.descriptor.is_some(){self.require_bytes(state,value,None,None)?;}}},
                }
            }
            _=>{},
        }Ok(())
    }
    fn event_work(&self,event:Option<Event<'_>>)->usize{
        let extra=if let Some(Event::Eval(SirExpr::Call {func_name,..}))=event{
            self.effects.contract(func_name).map_or(0,|c|c.ops.len()*self.cells)
        }else{0};
        let guard=if matches!(event,Some(Event::Eval(SirExpr::StdCall {func:StdFn::FatPtrMake,..}))){128}else{0};
        self.size+self.cells+self.field_count+extra+guard+self.byte_layout.words()
    }
    fn transfer(&self,event:Option<Event<'_>>,state:&mut State,check:bool,plan_values:&mut Vec<Value>,live:Option<&[u64]>,work:&mut usize)->Result<(),Diagnostic>{
        let Some(event)=event else{return Ok(());};
        let frozen=if check{self.frozen(state,live)}else{0};
        if check{if let Some(bits)=live{
            // A slot used only as the source of a subslice in this node is a
            // derivation, not an access: its later direct uses are checked at
            // those nodes, where it is still live together with the view.
            let derived=match &event {Event::Eval(SirExpr::StdCall {func:StdFn::SliceSubslice {..},args})=>match args.first(){Some(SirExpr::Var(s))=>Some(*s),_=>None},_=>None};
            self.check_exclusive_loans(state,bits,derived)?;
        }}
        match event {
            Event::Reenter=>{
                state.values.fill(Value::default());state.memory.fill(Value::default());state.fields.fill(Value::default());state.pairs.fill(false);state.local_pairs.fill(false);state.pending_aggregate=None;state.heap.clear();state.heap_live=0;state.returned=false;state.live=0;
                state.generations=1|self.places.iter().zip(&self.f.locals).filter(|(_,l)|!l.ty.is_linear()).fold(0,|all,(p,_)|all|*p);
                for (_,_,s) in &self.f.params{state.generations|=self.places[*s];}
                state.bytes=self.byte_layout.initial();
                for (_,ty,s) in &self.f.params{if !matches!(ty,Type::Sret(_)){self.byte_layout.define(&mut state.bytes,self.places[*s]);}}
                for (_,ty,s) in &self.f.params{
                    state.live|=self.owners[*s];
                    if !ty.is_linear(){state.values[*s].places=match ty{Type::Sret(_)|Type::Array(..)|Type::Struct(_)=>self.places[*s],Type::Str|Type::Slice {..}|Type::Ref(_)|Type::AbiWord {lane:0,..}=>1,_=>0};}
                    state.values[*s].descriptor=self.parameter_descriptor(ty,*s);
                    if matches!(ty,Type::Ref(_)){state.values[*s].shared=1;}
                }
            }
            Event::Tail(args)=>{
                state.returned=true;
                if check{for (e,(_,ty,_)) in args.iter().zip(&self.f.params) {let value=self.expect_descriptor(state.values[self.id(e)],ty,check)?;if value.invalid||value.loans!=0||self.load(state,self.reachable(state,value.places)).loans!=0{return Err(error(self.f,"tail edge carries an invalid or locally owned borrow"));}}}
            },
            Event::Vector {dst,a,b,read_dst,len,count,reduction}=>{
                let width=|s:usize|match &self.f.locals[s].ty {Type::Array(t,_)=>self.layouts.bytes(t).unwrap_or(8) as u64,_=>8};
                if check {
                    self.require_bytes(state,Value {places:self.places[a],..Value::default()},Some(0),Some(count as u64*width(a)))?;
                    if let Some(b)=b {self.require_bytes(state,Value {places:self.places[b],..Value::default()},Some(0),Some(count as u64*width(b)))?;}
                    if read_dst {self.require_bytes(state,Value {places:self.places[dst],..Value::default()},Some(0),Some(count as u64*width(dst)))?;}
                }
                if len.is_none()&&!reduction {self.byte_layout.write(&mut state.bytes,self.places[dst],Some(0),Some(count as u64*width(dst)));}
                if check&&self.places[dst]&frozen!=0{return Err(error(self.f,"vector write while a shared reference is live"));}
                let mut payload=self.load(state,self.places[a]).join(state.values[a]);
                if let Some(b)=b{payload=payload.join(self.load(state,self.places[b])).join(state.values[b]);}
                if read_dst{payload=payload.join(self.load(state,self.places[dst])).join(state.values[dst]);}
                if check&&(payload.invalid||len.is_some_and(|s|state.values[s].invalid)){return Err(error(self.f,"vector read of an invalid indirect loan"));}
                if self.places[dst]!=0 {self.write(state,self.places[dst],payload,check)?;}
                else{state.values[dst]=state.values[dst].join(payload.stored());}
            }
            Event::Exit=>if check{if !state.returned&&matches!(self.f.ret_ty,Type::Str|Type::Slice {..}|Type::Ref(_)|Type::OwnedBuf|Type::MappedPages|Type::DmaBuf|Type::DmaInFlight){return Err(error(self.f,"typed pointer/owner return postcondition cannot be inferred from fallthrough"));}if state.live!=0{return Err(error(self.f,"an owner may still be live at function exit"));}self.outputs(state)?;},
            Event::Consume(slot,e)=>{
                if check&&self.places[slot]&frozen!=0{
                    return Err(error(self.f,"cannot consume an object while a shared reference is live"));}
                let owner=self.owners[slot];
                if check&&state.live&owner!=owner{return Err(error(self.f,"owner already consumed or aggregate is partially moved"));}
                self.invalidate(state,owner);state.live&=!owner;
                // Moving an owner retires the source binding, NOT its payload.
                // For owner parameters the binding place is also the allocation
                // object. Keep its initialized bytes for the consuming operation;
                // free/resize/callee retirement invalidates the actual generation.
                let payload=state.values[self.id(e)].descriptor.map_or(0,|d|d.object);
                self.byte_layout.retire(&mut state.bytes,self.places[slot]&!payload);
                state.values[self.id(e)].moves|=owner;
            }
            Event::ConsumeField(slot,field,e)=>{
                let ty=self.layouts.field(&self.f.locals[slot].ty,field).ok_or_else(||error(self.f,"linear field move is not a declared field"))?;
                let count=self.layouts.storage_slots(ty).map_err(|_|error(self.f,"invalid linear field storage extent"))?;
                let owner=self.owner_mask(slot,field,count);
                if check&&(owner==0||state.live&owner!=owner){return Err(error(self.f,"linear field owner already moved or not initialized"));}
                self.invalidate(state,owner);state.live&=!owner;
                state.values[self.id(e)].moves|=owner;
            }
            Event::Store(slot,e)=>{
                if check&&self.places[slot]&frozen!=0{return Err(error(self.f,"cannot write an object while a shared reference is live"));}
                let value=state.values[self.id(e)];
                if let Some(&(base,index,field))=self.stores.get(&std::ptr::from_ref(e)) {
                    if let Type::Array(elem,len)=&self.f.locals[base].ty {
                        if check&&index.is_some_and(|i|matches!(i,SirExpr::Int(n) if *n<0||*n as u64>=*len as u64)){return Err(crate::sir_byte_masks::Layout::error(self.f,"direct store outside object extent"));}
                        let width=self.layouts.bytes(elem)? as u64;
                        let offset=index.and_then(|i|if let SirExpr::Int(n)=i{Some(*n)}else{None}).and_then(|n|u64::try_from(n).ok()).and_then(|n|n.checked_mul(width));
                        self.byte_layout.write(&mut state.bytes,self.places[base],offset,Some(width));
                    }else if let Some(field)=field{self.byte_layout.write(&mut state.bytes,self.places[base],Some(field as u64*8),Some(8));}
                }
                if check&&value.invalid{return Err(error(self.f,"store of an invalidated borrowed alias"));}
                if let Some(&(_,_,Some(field)))=self.stores.get(&std::ptr::from_ref(e)){
                    if let Some(ty)=self.layouts.field(&self.f.locals[slot].ty,field){
                        if self.layouts.is_linear(ty){
                            let count=self.layouts.storage_slots(ty)?;let owners=self.owner_mask(slot,field,count);
                            if check&&state.live&owners!=0{return Err(error(self.f,"cannot overwrite a live linear field owner"));}
                            state.live|=owners;
                        }
                    }
                    self.write_field(state,self.places[slot],field,value,check)?;
                }else{self.write(state,self.places[slot],value,check)?;}
                state.values[slot]=Value::default();
            }
            Event::Bind(slot,e)=>{
                if check&&self.places[slot]&frozen!=0{return Err(error(self.f,"cannot write an object while a shared reference is live"));}
                let aggregate_fields=match state.pending_aggregate.take(){Some((id,fields))if id==self.id(e)=>Some(fields),_=>None};
                let mut value=state.values[self.id(e)];
                if check&&value.invalid{return Err(error(self.f,"binding an invalidated borrowed alias"));}
                value=self.expect_descriptor(value,&self.f.locals[slot].ty,check)?;
                if let Some((dst,n))=self.parts.get(self.places[slot].trailing_zeros() as usize).copied().flatten(){
                    let source=match e{SirExpr::Var(s)|SirExpr::StructLit {slot:s,..}=>self.places[*s],_=>0};
                    let fields:Vec<_>=if let Some(fields)=aggregate_fields{
                        if fields.len()!=n{return Err(error(self.f,"aggregate return snapshot disagrees with destination layout"));}
                        fields
                    }else{(0..n).map(|field|if source!=0{self.field(state,source,field)}else{value.stored()}).collect()};
                    let _=dst;for (index,value)in fields.into_iter().enumerate(){self.write_field(state,self.places[slot],index,value,check)?;}
                }
                let owner=self.owners[slot];
                self.byte_layout.define(&mut state.bytes,self.places[slot]);
                state.generations|=self.places[slot];
                if owner!=0 {
                    if check&&state.live&owner!=0{return Err(error(self.f,"overwriting a possibly-live owner"));}
                    let payload=self.load(state,value.places).join(Value {places:0,..value.stored()});
                    self.invalidate(state,owner);state.live|=owner;
                    // Unknown callee results may carry loans in the resource
                    // header as well as its payload. Do not discard that fact.
                    state.values[slot]=Value {places:0,reads:0,moves:0,..value};
                    if self.places[slot]!=0 {state.memory[self.places[slot].trailing_zeros() as usize]=payload;}
                }else {
                    state.values[slot]=value.stored();
                    if self.places[slot]!=0 {
                        state.memory[self.places[slot].trailing_zeros() as usize]=value.stored();
                    }
                }
                self.update_local_pair(state,slot);
            }
            Event::Select(out,arm,cond)=>{
                let a=state.values[self.id(arm)];let c=state.values[self.id(cond)];
                state.values[self.id(out)]=Value {reads:a.reads|c.reads,moves:a.moves|c.moves,..a};
            }
            Event::Return(e)=>{
                state.returned=true;
                if check{self.outputs(state)?;}
                let value=self.expect_descriptor(state.values[self.id(e)],&self.f.ret_ty,check)?;
                if check&&matches!(self.f.ret_ty,Type::Slice {..}|Type::Ref(_)|Type::Str){self.require_bytes(state,value,None,None)?;}
                if check&&matches!(self.f.ret_ty,Type::Str)&&value.descriptor.is_some_and(|d|d.object&!1!=0){return Err(error(self.f,"return of a byte-string view into local frame storage"));}
                let payload=self.load(state,self.reachable(state,value.places));
                if check&&(value.invalid||value.loans!=0||payload.invalid||payload.loans!=0){return Err(error(self.f,"return of an alias borrowed from a locally owned resource"));}
            }
            Event::Eval(e)=>{
                state.pending_aggregate=None;
                let mut aggregate_result_fields=None;
                let mut memory_result=None;let mut loan_memory=None;
                // A best-effort diagnostic for simple, exact local regions.
                // Numeric tickets remain forgeable: unknown provenance is NOT
                // a certificate and is deliberately not claimed as safe.
                let mut ticket_result_origin=0;
                if let SirExpr::Call {func_name,args}=e {
                    let callee=self.funcs[func_name.as_str()];
                    for (arg,(_,ty,_)) in args.iter().zip(&callee.params) {
                        if matches!(ty,Type::Sret(_)) {
                            if let SirExpr::StdCall {func:StdFn::SretBorrow,args}=arg {
                                if let Some(SirExpr::Var(slot))=args.first() {
                                    let owner=self.owners[*slot];
                                    if check&&state.live&owner!=0{return Err(error(self.f,"SRET call overwrites a live linear owner"));}
                                    state.live|=owner;
                                }
                            }
                        }
                    }
                    let is_region_alloc=matches!(func_name.as_str(),"__std_mem_pool_runtime_region_alloc"|"__std_mem_pool_runtime_region_alloc_zeroed"|"__std_mem_pool_runtime_region_resize");
                    let is_region_ticket=crate::sir_descriptors::region_ticket_call(func_name);
                    if is_region_alloc || is_region_ticket {
                        if let Some(index)=callee.params.iter().position(|(_,ty,_)|matches!(ty,Type::Slice {..})) {
                            let region=crate::sir_descriptors::region_identity(state.values[self.id(&args[index])].descriptor);
                            if check && is_region_ticket && index+1<args.len() {
                                let ticket=state.values[self.id(&args[index+1])].ticket_origin;
                                if crate::sir_descriptors::different_regions(ticket,region) {
                                    return Err(error(self.f,"region ticket belongs to a different local backing object or offset"));
                                }
                            }
                            if is_region_alloc {ticket_result_origin=region;}
                        }
                    }
                    if !is_region_alloc && callee.params.iter().any(|(_,t,_)|matches!(t,Type::Slice {..})) && matches!(callee.ret_ty,Type::Int(_)) {
                        if let Some(index)=forwarded_region_result(self.funcs,func_name,0) {
                            if let Some(arg)=args.get(index) {ticket_result_origin=crate::sir_descriptors::region_identity(state.values[self.id(arg)].descriptor);}
                        }
                    }
                    if check && !is_region_ticket && args.iter().any(|a|state.values[self.id(a)].ticket_origin!=0) {
                        if let Some((region,ticket))=forwarded_region_pair(self.funcs,func_name,0) {
                            if let (Some(r),Some(t))=(args.get(region),args.get(ticket)) {
                                let origin=state.values[self.id(t)].ticket_origin;
                                let backing=crate::sir_descriptors::region_identity(state.values[self.id(r)].descriptor);
                                if crate::sir_descriptors::different_regions(origin,backing) {
                                    return Err(error(self.f,"region ticket belongs to a different local backing object or offset"));
                                }
                            }
                        }
                    }
                    if check&&callee.params.iter().any(|(_,t,_)|matches!(t,Type::Sret(_)))&&!self.precise_calls.contains(&std::ptr::from_ref(e)){return Err(error(self.f,"output call requires an explicitly sequenced statement, not sibling evaluation-order speculation"));}
                    if check{for(index,(_,ty,_))in callee.params.iter().enumerate(){if matches!(ty,Type::AbiWord {lane:0,..}){self.check_pair(state.values[self.id(&args[index])],state.values[self.id(&args[index+1])],&args[index],&args[index+1],state)?;}}}
                    // Callee output postconditions are proved for distinct
                    // nominal backing objects. Aliased actual outputs could
                    // interleave individually valid pointer/length stores into
                    // an invalid final pair when exact replay is unsupported.
                    let mut output_places=0;
                    for(arg,(_,ty,_))in args.iter().zip(&callee.params){if matches!(ty,Type::Sret(_)){
                        let places=Self::memory_places(state.values[self.id(arg)]);
                        if check&&places&output_places!=0{return Err(error(self.f,"overlapping output capabilities do not satisfy independent SRET postconditions"));}output_places|=places;
                    }}
                    // Pool writes require separate metadata and data. Ordinary
                    // Golda calls can intentionally alias slices, so this is an
                    // API-specific diagnostic, not a general borrow rule. It
                    // rejects overlap and uncertain ranges when both slices
                    // refer to the same known local object. Unknown/external
                    // objects remain unverified.
                    if check && crate::sir_descriptors::is_pool_write(func_name) {
                        for i in 0..callee.params.len() {
                            let Type::Slice {mutable: left_mut,..}=&callee.params[i].1 else {continue};
                            let Some(left)=state.values[self.id(&args[i])].descriptor else {continue};
                            for j in i+1..callee.params.len() {
                                vb::charge_work(1,self.f.span)?;
                                *work=work.checked_sub(1).ok_or_else(||error(self.f,"borrow solver work limit"))?;
                                let Type::Slice {mutable: right_mut,..}=&callee.params[j].1 else {continue};
                                if !left_mut && !right_mut {continue}
                                let Some(right)=state.values[self.id(&args[j])].descriptor else {continue};
                                if crate::sir_descriptors::local_ranges_may_overlap(left,right) {
                                    return Err(error(self.f,"pool metadata and data slices overlap or are not proven disjoint"));
                                }
                            }
                        }
                    }
                    let mut actual=Vec::new();let mut aggregate_fields=Vec::new();
                    let mut needs=self.effects.may_allocate(func_name);
                    for (arg,(_,ty,_)) in args.iter().zip(&callee.params) {
                        let a=self.expect_descriptor(state.values[self.id(arg)],ty,check)?;
                        needs|=a.descriptor.is_some()||a.loans!=0||a.shared!=0||matches!(ty,Type::Slice {..}|Type::Ref(_)|Type::Str);
                        actual.push(a.argument());
                        let fields=if let Type::Struct(name)=ty{needs=true;
                            let slot=match arg{SirExpr::Var(s)|SirExpr::StructLit {slot:s,..}=>Some(*s),_=>None};
                            slot.map(|s|(0..self.layouts.sret_bytes(name).unwrap()/8).map(|index|{let a=self.field(state,self.places[s],index);a.argument()}).collect())
                        }else{None};aggregate_fields.push(fields);
                    }
                    loan_memory=Some(crate::sir_loan_memory::Memory {cells:(0..self.cells).map(|i|crate::sir_loan_memory::Cell {summary:state.memory[i].argument(),words:state.heap.get(&i).map(|words|words.iter().copied().map(Value::argument).collect()).unwrap_or_else(||self.parts[i].map(|(base,n)|state.fields[base..base+n].iter().copied().map(Value::argument).collect()).unwrap_or_default())}).collect(),dirty:vec![false;self.cells],stack:std::collections::BTreeMap::new(),spare:self.allocation_pool,may_live:state.heap_live,renewed:0});
                    if needs&&(!self.effects.may_write(func_name)||self.precise_calls.contains(&std::ptr::from_ref(e))) {memory_result=self.effects.memory.replay_fields_with_aggregate(func_name,&actual,&aggregate_fields,&self.byte_layout,&mut state.bytes,&mut state.generations,&mut loan_memory,&mut aggregate_result_fields,check,work)?;}
                    if check&&memory_result.is_none(){for (arg,(_,ty,_)) in args.iter().zip(&callee.params){let a=state.values[self.id(arg)];if matches!(ty,Type::Sret(_)){
                            // A nominal output is write-only. Its total-field
                            // postcondition is checked on every returning path
                            // of the callee, independently of replay support.
                            if let Some(d)=a.descriptor{self.byte_layout.write(&mut state.bytes,d.object,d.offset,d.bytes);}
                        }else if a.descriptor.is_some()||matches!(ty,Type::Slice {..}|Type::Ref(_)|Type::Str){self.require_bytes(state,a,None,None)?;}}}
                }
                if memory_result.is_none(){if let SirExpr::Call {func_name,args}=e{for(arg,(_,ty,_))in args.iter().zip(&self.funcs[func_name.as_str()].params){if ty.is_linear(){if let Some(d)=state.values[self.id(arg)].descriptor{state.generations&=!d.object;state.heap_live=crate::sir_loan_memory::after_free(state.heap_live,d.object);}}}}}
                if let SirExpr::Call {func_name,args}=e{for(arg,(_,ty,_))in args.iter().zip(&self.funcs[func_name.as_str()].params){if matches!(ty,Type::Sret(_)){let a=state.values[self.id(arg)];if let Some(d)=a.descriptor{self.byte_layout.write(&mut state.bytes,d.object,d.offset,d.bytes);}}}}
                self.byte_event(e,state,check)?;
                let mut value=Value::default();
                for child in expr_children(e) {
                    let c=state.values[self.id(child)];
                    // Current backends have different argument evaluation fast
                    // paths. Reject sibling read/consume conflicts regardless
                    // of order rather than certify only one hypothetical order.
                    if check && ((value.moves&c.reads)|(c.moves&value.reads))!=0 {
                        return Err(error(self.f,"order-dependent read/consume conflict between expression operands"));
                    }
                    value=value.join(c);
                }
                if check&&value.invalid{return Err(error(self.f,"use of an alias after its owner was moved, freed or rebound"));}
                let trace=(value.reads,value.moves);
                value.ticket_origin=0;
                match e {
                    SirExpr::Int(n)=>value.number=Some(*n),
                    SirExpr::Bool(b)=>value.number=Some(i64::from(*b)),
                    SirExpr::Var(s)=>{
                        value=self.local_value(state,*s);
                        if self.owners[*s]!=0 {value.places=value.descriptor.map_or(self.places[*s],|d|d.object);}
                        if matches!(self.f.locals[*s].ty,Type::Array(..)|Type::Struct(_)){
                            if check&&!self.address_operands.contains(&std::ptr::from_ref(e)){if let Some((base,n))=self.parts[self.places[*s].trailing_zeros() as usize]{for index in 0..n{if matches!(self.field_types[base+index],Some(Type::AbiWord {lane:0,..}))&&!state.pairs[base+index]{return Err(error(self.f,"aggregate copy/call has an unproved pointer/length field pair"));}}}}
                            value=value.join(self.load(state,self.places[*s]));
                        }
                        value.reads|=value.loans|self.owners[*s];
                        if check&&value.invalid{return Err(error(self.f,"use of an invalidated borrowed alias"));}
                    }
                    SirExpr::FieldLoad {base_slot,offset_slots}=>{
                        value=self.field(state,self.places[*base_slot],*offset_slots);value.reads|=value.loans;
                        if check&&value.invalid{return Err(error(self.f,"read of an invalidated borrowed field"));}
                    },
                    SirExpr::Index {base_slot,..}|SirExpr::SafeGetOr {base_slot,..}=>{
                        value=value.join(state.values[*base_slot]).join(self.load(state,self.places[*base_slot]));value.reads|=value.loans;
                        if check&&value.invalid{return Err(error(self.f,"read of an invalidated borrowed aggregate field/element"));}
                    }
                    SirExpr::ArrayLit {slot,..}|SirExpr::ArrayRepeat {slot,..}|SirExpr::StructLit {slot,..}=>{
                        self.byte_layout.define(&mut state.bytes,self.places[*slot]);
                        state.values[*slot]=value.stored();
                        state.memory[self.places[*slot].trailing_zeros() as usize]=value.stored();
                        if let SirExpr::StructLit {fields,..}=e{
                            if check{for(index,expr)in fields.iter().enumerate(){if let Some(Type::AbiWord {view,lane:0})=self.layouts.field(&self.f.locals[*slot].ty,index){
                                let p=state.values[self.id(expr)];self.expect_descriptor(p,&Type::AbiWord {view:view.clone(),lane:0},true)?;
                                self.check_pair(p,state.values[self.id(&fields[index+1])],expr,&fields[index+1],state)?;
                            }}}
                            for(field,expr)in fields.iter().enumerate(){self.write_field(state,self.places[*slot],field,state.values[self.id(expr)],check)?;}
                        }
                    }
                    SirExpr::StdCall {func:StdFn::SharedBorrow,args}=>{
                        // E0901 instead of a panic: the operand kind is checked by sir_verify
                        // (ArgKind::Scalar); a non-local operand is malformed SIR, not a bug.
                        let SirExpr::Var(slot)=args[0] else{return Err(error(self.f,"SharedBorrow operand must be a local slot"))};
                        let place=self.places[slot];
                        value=Value {shared:place,places:place,reads:trace.0,moves:trace.1,descriptor:Some(Descriptor {object:place,offset:Some(0),generation:Some(slot),bytes:Some(8),len:Some(1),stride:Some(8),encoding:Encoding::of(&self.f.locals[slot].ty),writable:false,token:Some(self.id(e))}),..Value::default()};
                    }
                    SirExpr::StdCall {func:StdFn::SharedRead {kind},args}=>{
                        let input=state.values[self.id(&args[0])];
                        if check&&(input.invalid||input.places==0||input.unproved_address){return Err(error(self.f,"invalid shared-reference read"));}
                        if check {
                            let d=input.descriptor.ok_or_else(||error(self.f,"shared-reference read lacks a checked referent descriptor"))?;
                            d.access(8,false).map_err(|m|error(self.f,m))?;
                            if d.len!=Some(1)||d.bytes.is_none_or(|n|n<8){return Err(error(self.f,"shared-reference read lacks one complete scalar referent"));}
                            let matches=match kind{crate::stdlib::RefKind::Int=>matches!(d.encoding,Encoding::Integer(..)),crate::stdlib::RefKind::Bool=>d.encoding==Encoding::Bool,crate::stdlib::RefKind::Float=>matches!(d.encoding,Encoding::Float32|Encoding::Float64)};
                            if !matches{return Err(error(self.f,"shared-reference read encoding disagrees with its referent"));}
                        }
                        let payload=self.load(state,input.places);
                        value=Value {reads:trace.0|payload.loans,moves:trace.1,..payload};
                    }
                    SirExpr::StdCall {func:StdFn::TryResizeBuf,args}=>{
                        let old=state.values[self.id(&args[0])];let status=state.values[self.id(&args[2])];
                        let objects=old.descriptor.map_or(old.places,|d|d.object);
                        if check {
                            self.require_bytes(state,old,None,None)?;self.require_bytes(state,status,None,None)?;
                            let d=status.descriptor.ok_or_else(||error(self.f,"resize status lacks descriptor"))?;
                            d.store(8,false).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Integer(true,64){return Err(error(self.f,"resize status requires signed int64 encoding"));}
                            if d.object&objects!=0{return Err(error(self.f,"resize status aliases consumed owner"));}
                            if d.object&frozen!=0{return Err(error(self.f,"resize status targets frozen memory"));}
                        }
                        let payload=self.load(state,self.reachable(state,objects));
                        if check&&(payload.invalid||payload.loans!=0||payload.descriptor.is_some_and(|d|d.object&objects!=0)){return Err(error(self.f,"resize cannot move an allocation containing local loans"));}
                        let place=self.temps[&std::ptr::from_ref(e)];
                        for v in state.values.iter_mut().chain(&mut state.memory).chain(&mut state.fields).chain(state.heap.values_mut().flatten()){if v.descriptor.is_some_and(|d|d.object&place!=0){v.invalid=true;}}
                        state.generations&=!objects;self.byte_layout.retire(&mut state.bytes,objects);
                        state.heap_live=crate::sir_loan_memory::after_free(state.heap_live,objects)|place;
                        self.byte_layout.retire(&mut state.bytes,place);self.byte_layout.define(&mut state.bytes,place);state.generations|=place;
                        state.memory[place.trailing_zeros() as usize]=payload.join(Value::default());state.heap.remove(&(place.trailing_zeros() as usize));
                        self.write_word(state,status,Some(0),8,Value::default(),check)?;
                        let size=state.values[self.id(&args[1])];
                        value=Value {places:place,loans:old.loans|size.loans,shared:old.shared|size.shared,reads:trace.0,moves:trace.1,length_clean:old.length_clean&&size.loans==0&&size.shared==0,
                            length_loans:old.length_loans|size.loans,length_shared:old.length_shared|size.shared,length_places:old.length_places|size.places,
                            descriptor:Some(Descriptor {object:place,offset:Some(0),generation:Some(self.id(e)),bytes:None,len:None,stride:Some(8),encoding:Encoding::Opaque,writable:true,token:Some(self.id(e))}),..Value::default()};
                    }
                    SirExpr::StdCall {func:StdFn::EmptyBuf|StdFn::AllocBuf|StdFn::DmaAlloc,args}=>{
                        let place=self.temps[&std::ptr::from_ref(e)];
                        for old in state.values.iter_mut().chain(&mut state.memory).chain(&mut state.fields) {
                            if old.descriptor.is_some_and(|d|d.object&place!=0){old.invalid=true;}
                        }
                        self.byte_layout.retire(&mut state.bytes,place);
                        state.generations|=place;
                        self.byte_layout.define(&mut state.bytes,place); // fresh zero-initialized allocation (mapping or legacy BSS)
                        state.memory[place.trailing_zeros() as usize]=Value::default();if let Some((base,n))=self.parts[place.trailing_zeros() as usize]{state.fields[base..base+n].fill(Value::default());state.pairs[base..base+n].fill(false);}
                        let len=if args.is_empty(){Some(0)}else{state.values[self.id(&args[0])].number.and_then(|n|u64::try_from(n).ok())};
                        let bytes=len.and_then(|n|n.checked_mul(8));
                        value=Value {loans:value.loans,shared:value.shared,length_loans:value.loans,length_shared:value.shared,length_places:args.first().map_or(0,|a|state.values[self.id(a)].places),length_clean:value.loans==0&&value.shared==0,places:place,reads:trace.0,moves:trace.1,descriptor:Some(Descriptor {object:place,offset:Some(0),generation:Some(self.id(e)),bytes,len,stride:Some(8),encoding:Encoding::Opaque,writable:true,token:Some(self.id(e))}),..Value::default()};
                    }
                    SirExpr::Binary {op:BinOp::Add,lhs,rhs,..}=>{
                        let a=state.values[self.id(lhs)];let b=state.values[self.id(rhs)];
                        let pair=a.descriptor.zip(b.number).or_else(||b.descriptor.zip(a.number));
                        if let Some((d,offset))=pair {
                            match d.offset(offset) {Ok(d)=>value.descriptor=Some(d),Err(m) if check=>return Err(error(self.f,m)),Err(_)=>value.unproved_address=true}
                        }else if a.descriptor.is_some()||b.descriptor.is_some(){value.unproved_address=true;}
                    }
                    // Linux argv/envp storage lives for the whole process, is immutable,
                    // and is bounded by the actual length returned by the helper.
                    SirExpr::StdCall {func:StdFn::HostArgAt|StdFn::HostEnvAt,..}=>{
                        value=Value {places:1,descriptor:Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:None,len:None,stride:Some(1),encoding:Encoding::Bytes,writable:false,token:Some(self.id(e))}),..Value::default()};
                    }
                    SirExpr::StrId(i)=>{value.places=1;let len=self.strings[*i].len() as u64;value.descriptor=Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:Some(len),len:Some(len),stride:Some(1),encoding:Encoding::Bytes,writable:false,token:Some(self.id(e))});}
                    SirExpr::StdCall {func:StdFn::SliceFromArray,args}=>{
                        let slot=match &args[0]{SirExpr::Var(s)|SirExpr::ArrayLit {slot:s,..}|SirExpr::ArrayRepeat {slot:s,..}=>*s,_=>return Err(error(self.f,"array borrow requires a resolved backing slot"))};
                        let Type::Array(elem,n)=&self.f.locals[slot].ty else{unreachable!()};
                        let bytes=self.layouts.bytes(&self.f.locals[slot].ty)? as u64;
                        let stride=u8::try_from(self.layouts.bytes(elem)?).ok();
                        value=Value {places:self.places[slot],reads:trace.0,moves:trace.1,descriptor:Some(Descriptor {object:self.places[slot],offset:Some(0),generation:Some(slot),bytes:Some(bytes),len:Some(*n as u64),stride,encoding:Encoding::of(elem),writable:true,token:Some(self.id(e))}),..Value::default()};
                    }
                    SirExpr::StdCall {func:StdFn::SretBorrow,args}=>{
                        // E0901 instead of a panic (ArgKind::NominalStruct is checked by sir_verify).
                        let SirExpr::Var(slot)=args[0] else{return Err(error(self.f,"SretBorrow operand must be a local slot"))};
                        let Some(local)=self.f.locals.get(slot) else{return Err(error(self.f,"SretBorrow operand slot is out of range"))};
                        let Type::Struct(name)=&local.ty else{return Err(error(self.f,"SretBorrow operand must be a nominal struct"))};let bytes=self.layouts.sret_bytes(name)? as u64;
                        value=Value {places:self.places[slot],reads:trace.0,moves:trace.1,descriptor:Some(Descriptor {object:self.places[slot],offset:Some(0),generation:Some(slot),bytes:Some(bytes),len:Some(bytes/8),stride:Some(8),encoding:Encoding::Opaque,writable:true,token:Some(self.id(e))}),..Value::default()};
                    },
                    SirExpr::StdCall {func:StdFn::SretStore {..},args}=>{
                        let target=state.values[self.id(&args[0])];let mut payload=state.values[self.id(&args[1])];let SirExpr::StdCall {func:StdFn::SretStore {field},..}=e else{unreachable!()};
                        // Nominal field encoding was checked by sir_types; the
                        // physical target still needs a live generation.
                        if check&&target.descriptor.is_some_and(|d|d.object&!state.generations!=0){return Err(error(self.f,"SRET store through retired generation"));}
                        payload=payload.stored();self.write_field(state,target.places,*field,payload,check)?;value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    },
                    SirExpr::StdCall {func:StdFn::SliceFromBuf,args}=>{
                        let source_expr=&args[0];let source=state.values[self.id(source_expr)];
                        let (owner,fallback_object)=match source_expr {
                            SirExpr::Var(slot)=>(self.owners[*slot],self.places[*slot]),
                            SirExpr::FieldLoad {base_slot,offset_slots}=>{
                                let ty=self.layouts.field(&self.f.locals[*base_slot].ty,*offset_slots).ok_or_else(||error(self.f,"borrowed owner is not a declared field"))?;
                                let count=self.layouts.storage_slots(ty).map_err(|_|error(self.f,"invalid borrowed owner field extent"))?;
                                (self.owner_mask(*base_slot,*offset_slots,count),self.places[*base_slot])
                            }
                            _=>return Err(error(self.f,"borrowing a resource requires a stable owner local or field")),
                        };
                        if check&&(owner==0||state.live&owner!=owner){return Err(error(self.f,"borrow of a consumed resource"));}
                        let count=state.values[self.id(&args[1])];
                        let len=count.number.and_then(|n|u64::try_from(n).ok());
                        let object=source.descriptor.map_or(fallback_object,|d|d.object);
                        // Runtime construction checks count<=capacity in qwords;
                        // every supported element width is at most eight bytes.
                        // No zero-copy packed view may claim more initialized bytes.
                        value=Value {loans:owner|count.loans,shared:count.shared,length_loans:count.loans,length_shared:count.shared,length_places:count.places,places:object,reads:trace.0,moves:trace.1,invalid:false,length_clean:count.loans==0&&count.shared==0,
                            descriptor:Some(Descriptor {object,offset:Some(0),generation:source.descriptor.and_then(|d|d.generation),bytes:len.and_then(|n|n.checked_mul(8)),len,stride:None,encoding:Encoding::Opaque,writable:true,token:Some(self.id(e))}),..Value::default()};
                    }
                    // Only known-clean length metadata may drop a descriptor's
                    // address loan. Loads below retain the memory payload's
                    // loans instead of inheriting the container address loan.
                    SirExpr::StdCall {func:StdFn::SliceLen|StdFn::FatPtrRawLen|StdFn::BufLen|StdFn::Len|StdFn::StrLen,..}=>{
                        let source=expr_children(e).next().unwrap();
                        let source=state.values[self.id(source)];
                        value=if source.length_clean {Value {reads:trace.0,moves:trace.1,..Value::default()}}
                              else {Value {loans:source.length_loans,shared:source.length_shared,reads:trace.0,moves:trace.1,..source}};
                        value.descriptor=None;value.places=if source.length_clean{0}else{source.length_places};value.length_places=0;
                        value.number=source.descriptor.and_then(|d|d.len).and_then(|n|i64::try_from(n).ok());
                        value.length_token=source.descriptor.and_then(|d|d.token);
                    }
                    SirExpr::StdCall {func:StdFn::BlackBox|StdFn::FatPtrRawPtr|StdFn::DmaSubmit|StdFn::DmaComplete,args}=>{
                        let input=state.values[self.id(&args[0])];
                        value.descriptor=input.descriptor;value.number=input.number;value.length_token=input.length_token;
                    }
                    SirExpr::StdCall {func:StdFn::BytesAsStr,args}=>{
                        let input=state.values[self.id(&args[0])];
                        let mut d=input.descriptor.ok_or_else(||error(self.f,"bytes_as_str lacks a checked byte descriptor"))?;
                        if check {d.access(1,false).map_err(|m|error(self.f,m))?;if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"bytes_as_str requires nominal u8 storage"));}}
                        d.encoding=Encoding::Bytes;d.writable=false;
                        value=Value {descriptor:Some(d),loans:input.loans|(d.object&!1),shared:input.shared|d.object,reads:trace.0,moves:trace.1,..input};
                    }
                    SirExpr::StdCall {func:StdFn::StrTrim,args}=>{
                        let input=state.values[self.id(&args[0])];
                        value.descriptor=input.descriptor.map(|d|Descriptor {offset:None,bytes:None,len:None,token:Some(self.id(e)),..d});
                    }
                    SirExpr::StdCall {func:StdFn::FatPtrMake,args}=>{
                        let length=state.values[self.id(&args[1])];
                        let pointer=state.values[self.id(&args[0])];
                        if check&&pointer.unproved_address {return Err(error(self.f,"address arithmetic lacks a checked byte descriptor"));}
                        value.places=pointer.places;value.length_clean=length.loans==0&&length.shared==0;value.length_loans=length.loans;value.length_shared=length.shared;value.length_places=length.places;
                        if pointer.places==0&&pointer.descriptor.is_none() {
                            if pointer.number==Some(0)&&length.number==Some(0) {
                                // The canonical empty null view cannot authorize
                                // any byte access or nonempty repack.
                                value.places=1;
                                value.descriptor=Some(Descriptor {object:1,offset:Some(0),generation:None,bytes:Some(0),len:Some(0),stride:None,encoding:Encoding::Opaque,writable:true,token:Some(self.id(e))});
                            }else{value.descriptor=self.guarded_pack(&args[0],&args[1],state,self.id(e),&mut 128);if check&&value.descriptor.is_none(){return Err(error(self.f,"fat-pointer packing lacks a resolved object descriptor"));}}
                        }
                        if let Some(d)=pointer.descriptor {
                            match d.repack(length.number,length.length_token,self.id(e)) {
                                Ok(d)=>value.descriptor=Some(d),Err(m)=>{
                                    value.descriptor=self.guarded_pack(&args[0],&args[1],state,self.id(e),&mut 128);
                                    if check&&value.descriptor.is_none(){return Err(error(self.f,m));}
                                },
                            }
                        }
                        if value.descriptor.is_none(){value.descriptor=self.guarded_pack(&args[0],&args[1],state,self.id(e),&mut 128);}
                    }
                    SirExpr::StdCall {func:StdFn::SliceSubslice {..}|StdFn::StrSlice,args}=>{
                        let input=state.values[self.id(&args[0])];
                        let start=state.values[self.id(&args[1])];let end=state.values[self.id(&args[2])];
                        // Runtime subslice clamps both numeric indices inside
                        // the original view. Index bits cannot manufacture a new
                        // pointer identity; retain only the base address taint.
                        value.unproved_address=input.unproved_address;
                        value.places=input.places;value.length_loans=input.length_loans|start.loans|end.loans;value.length_shared=input.length_shared|start.shared|end.shared;value.length_places=input.length_places|start.places|end.places;value.length_clean=input.length_clean&&value.length_loans==0&&value.length_shared==0;
                        if let Some(d)=input.descriptor {
                            let width=if let SirExpr::StdCall {func:StdFn::SliceSubslice {elem_size},..}=e {*elem_size}else{1};
                            if check {d.access(width,false).map_err(|m|error(self.f,m))?;}
                            value.descriptor=Some(d.subslice(state.values[self.id(&args[1])].number,state.values[self.id(&args[2])].number,self.id(e)));
                        }
                    }
                    SirExpr::StdCall {func:StdFn::AdvisePages|StdFn::Msync|StdFn::Mlock|StdFn::Munlock,..}=>{
                        // A syscall status is an integer, not mapping authority.
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::StdCall {func:StdFn::Mincore,args}=>{
                        // Residency query: the owner contributes no authority
                        // to the status, and the kernel publishes the vector
                        // only into the caller's out buffer — the same
                        // read-side discipline as a bulk host read at args[3].
                        let target=state.values[self.id(&args[3])];
                        if check {
                            if target.invalid||target.unproved_address {return Err(error(self.f,"mincore out buffer lacks a live checked byte descriptor"));}
                            let d=target.descriptor.ok_or_else(||error(self.f,"mincore out buffer lacks a byte descriptor"))?;
                            d.access(1,true).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Integer(false,8) {return Err(error(self.f,"mincore out buffer requires u8 encoding"));}
                            if d.object&frozen!=0 {return Err(error(self.f,"mincore out buffer targets a frozen shared object"));}
                        }
                        self.write(state,Self::memory_places(target),Value::default(),check)?;
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::StdCall {func:func @ (StdFn::HostXattrRemove|StdFn::HostInotifyAdd|StdFn::HostMemfdCreate|StdFn::HostCreateNew|StdFn::HostRenameNew|StdFn::HostOpen|StdFn::HostOpenDir|StdFn::HostMkdir|StdFn::HostRemove|StdFn::HostRename|StdFn::HostChmod|StdFn::HostSymlink|StdFn::HostLinkat|StdFn::StrByteAt|StdFn::StrEq|StdFn::StrStartsWith|StdFn::StrEndsWith|StdFn::StrContains|StdFn::StrFind|StdFn::StrCountByte|StdFn::StrIsAscii|StdFn::StrHash64|StdFn::StrParseInt|StdFn::StrParseFloat|StdFn::HostAccess|StdFn::HostFaccessat|StdFn::HostFaccessat2|StdFn::HostFchmodat|StdFn::HostFchownat|StdFn::HostLchown|StdFn::HostMkdirat|StdFn::HostTruncatePath|StdFn::HostUtime|StdFn::HostUtimes|StdFn::HostFutimesat|StdFn::HostOpenat2),args}=>{
                        for (kind,arg) in func.signature().arguments.iter().zip(args) {if *kind==crate::intrinsic_contracts::ArgKind::Str {
                            let input=state.values[self.id(arg)];
                            if check {let d=input.descriptor.ok_or_else(||error(self.f,"string observer lacks byte descriptor"))?;d.access(1,false).map_err(|m|error(self.f,m))?;if d.encoding!=Encoding::Bytes{return Err(error(self.f,"string observer encoding mismatch"));}}
                        }}
                        // Scalar byte observations and synchronous path syscalls
                        // return data/handles, never pointer/loan authority.
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::StdCall {func:func @ (StdFn::SliceGet {..}|StdFn::BufRead|StdFn::DmaRead|StdFn::AtomicLoad|StdFn::SliceSum {..}),args}=>{
                        let input=state.values[self.id(&args[0])];
                        if check&&input.unproved_address {return Err(error(self.f,"indirect access lacks a checked byte descriptor"));}
                        if check {if let Some(d)=input.descriptor {match *func {
                            StdFn::SliceGet {elem_size,signed,bits,is_f32}=>d.load(elem_size,signed,bits,is_f32,false).map_err(|m|error(self.f,m))?,
                            StdFn::SliceSum {elem_size,signed,bits}=>d.load(elem_size,signed,bits,false,true).map_err(|m|error(self.f,m))?,
                            _=>{},
                        }}}
                        let places=Self::memory_places(input);
                        if check&&places==0{return Err(error(self.f,"indirect load without a resolved memory place"));}
                        let width=if let StdFn::SliceGet {elem_size,..}=func{*elem_size}else{8};
                        let mut payload=if matches!(func,StdFn::SliceSum {..}){self.load(state,places)}else{self.read_word(state,input,state.values[self.id(&args[1])].number,width)};
                        if *func==StdFn::BufRead {payload=payload.join(state.values[self.id(&args[2])].stored());}
                        if check&&payload.invalid{return Err(error(self.f,"indirect load of an invalidated loan"));}
                        value=Value {reads:trace.0|payload.loans,moves:trace.1,..payload};
                    }
                    SirExpr::StdCall {func:StdFn::HostPollMany,args}=>{
                        let target=state.values[self.id(&args[0])];
                        if check {
                            if target.invalid||target.unproved_address{return Err(error(self.f,"host poll lacks a live checked writable byte descriptor"));}
                            let d=target.descriptor.ok_or_else(||error(self.f,"host poll lacks a byte descriptor"))?;
                            d.access(1,true).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"host poll requires u8 kernel-layout bytes"));}
                            if target.places&frozen!=0{return Err(error(self.f,"host poll buffer aliases a frozen shared object"));}
                        }
                        self.write(state,Self::memory_places(target),Value::default(),check)?;
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::StdCall {func:StdFn::HostGetcwd|StdFn::HostUname|StdFn::HostGetcpu|StdFn::HostSysinfo|StdFn::HostTimes,args}=>{
                        let target=state.values[self.id(&args[0])];
                        if check {
                            if target.invalid||target.unproved_address{return Err(error(self.f,"host output lacks a live checked writable byte descriptor"));}
                            let d=target.descriptor.ok_or_else(||error(self.f,"host output lacks a byte descriptor"))?;
                            d.access(1,true).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"host output requires u8 kernel-layout bytes"));}
                            if target.places&frozen!=0{return Err(error(self.f,"host output buffer aliases a frozen shared object"));}
                        }
                        self.write(state,Self::memory_places(target),Value::default(),check)?;
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::StdCall {func:func @ (StdFn::HostRun|StdFn::HostRunAt),args}=>{
                        // run: argv at args[1]; run_at: file Str at args[1] and
                        // argv at args[2] (dirfd at args[0], packed fds at the
                        // tail). Both mirror the fork-snapshot rule below.
                        let argv_index=if *func==StdFn::HostRunAt {2} else {1};
                        let input=state.values[self.id(&args[argv_index])];
                        if check {
                            if input.invalid||input.unproved_address{return Err(error(self.f,"host run lacks live checked argv bytes"));}
                            let d=input.descriptor.ok_or_else(||error(self.f,"host run lacks argv descriptor"))?;
                            d.access(1,false).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"host run requires u8 argv encoding"));}
                        }
                        // The child has a fork snapshot; no parent-memory write or
                        // pointer escape survives the synchronous exec/wait boundary.
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::StdCall {func:StdFn::HostUtimensat,args}=>{
                        // Path bytes at args[1] reach the kernel through the
                        // helper copy; the times record at args[2] is a raw
                        // byte slice the wrapper unpacks into registers.
                        let path=state.values[self.id(&args[1])];
                        if check {
                            if path.invalid||path.unproved_address{return Err(error(self.f,"utimensat path lacks live checked bytes"));}
                            let d=path.descriptor.ok_or_else(||error(self.f,"utimensat path lacks byte descriptor"))?;
                            d.access(1,false).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Bytes{return Err(error(self.f,"utimensat path encoding mismatch"));}
                        }
                        let times=state.values[self.id(&args[2])];
                        if check {
                            if times.invalid||times.unproved_address{return Err(error(self.f,"utimensat times lack live checked bytes"));}
                            let d=times.descriptor.ok_or_else(||error(self.f,"utimensat times lack byte descriptor"))?;
                            d.access(1,false).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"utimensat times require u8 kernel-layout bytes"));}
                        }
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::StdCall {func:func @ (StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathSet|StdFn::HostXattrLpathSet|StdFn::HostXattrPathList|StdFn::HostXattrLpathList|StdFn::HostXattrPathRemove|StdFn::HostXattrLpathRemove),args}=>{
                        // args[0]=path Str loan; name-bearing forms (get/set/remove)
                        // also loan args[1] as a Str. Buffer: args[2] for get/set,
                        // args[1] for list; get/list publish into it.
                        if check {
                            for k in [0usize,1] {
                                if k==1 && matches!(func,StdFn::HostXattrPathList|StdFn::HostXattrLpathList) {continue;}
                                let input=state.values[self.id(&args[k])];
                                let d=input.descriptor.ok_or_else(||error(self.f,"path xattr string lacks descriptor"))?;
                                if input.invalid||input.unproved_address {return Err(error(self.f,"path xattr string lacks live checked bytes"));}
                                d.access(1,false).map_err(|m|error(self.f,m))?;
                                if d.encoding!=Encoding::Bytes{return Err(error(self.f,"path xattr string encoding mismatch"))}
                            }
                        }
                        if !matches!(func,StdFn::HostXattrPathRemove|StdFn::HostXattrLpathRemove) {
                            let writable=matches!(func,StdFn::HostXattrPathGet|StdFn::HostXattrLpathGet|StdFn::HostXattrPathList|StdFn::HostXattrLpathList);
                            let bi=if matches!(func,StdFn::HostXattrPathList|StdFn::HostXattrLpathList) {1} else {2};
                            let target=state.values[self.id(&args[bi])];
                            if check {
                                if target.invalid||target.unproved_address{return Err(error(self.f,"path xattr buffer lacks a live checked byte descriptor"));}
                                let d=target.descriptor.ok_or_else(||error(self.f,"path xattr buffer lacks a byte descriptor"))?;
                                d.access(1,writable).map_err(|m|error(self.f,m))?;
                                if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"path xattr buffer requires u8 encoding"));}
                                if writable&&d.object&frozen!=0{return Err(error(self.f,"path xattr read targets a frozen shared object"));}
                            }
                            if writable {self.write(state,Self::memory_places(target),Value::default(),check)?;}
                        }
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::StdCall {func:func @ (StdFn::HostSocketSendMsg|StdFn::HostSocketRecvMsg|StdFn::HostSocketSendMmsg|StdFn::HostSocketRecvMmsg),args}=>{
                        // args[1]/args[2] are the message buffers (two messages of one
                        // iovec each for the batch forms); recvmmsg also publishes
                        // into the flags+lens record at args[3]. Send forms read only.
                        let writable=matches!(func,StdFn::HostSocketRecvMsg|StdFn::HostSocketRecvMmsg);
                        for k in [1usize,2] {
                            let target=state.values[self.id(&args[k])];
                            if check {
                                if target.invalid||target.unproved_address{return Err(error(self.f,"socket message buffer lacks a live checked byte descriptor"));}
                                let d=target.descriptor.ok_or_else(||error(self.f,"socket message buffer lacks a byte descriptor"))?;
                                d.access(1,writable).map_err(|m|error(self.f,m))?;
                                if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"socket message buffer requires u8 encoding"));}
                                if writable&&d.object&frozen!=0{return Err(error(self.f,"socket message read targets a frozen shared object"));}
                            }
                            if writable {self.write(state,Self::memory_places(target),Value::default(),check)?;}
                        }
                        if matches!(func,StdFn::HostSocketRecvMmsg) {
                            let record=state.values[self.id(&args[3])];
                            if check {
                                if record.invalid||record.unproved_address{return Err(error(self.f,"recvmmsg record lacks a live checked byte descriptor"));}
                                let d=record.descriptor.ok_or_else(||error(self.f,"recvmmsg record lacks a byte descriptor"))?;
                                d.access(1,true).map_err(|m|error(self.f,m))?;
                                if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"recvmmsg record requires u8 encoding"));}
                                if d.object&frozen!=0{return Err(error(self.f,"recvmmsg record read targets a frozen shared object"));}
                            }
                            self.write(state,Self::memory_places(record),Value::default(),check)?;
                        }
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }

                    SirExpr::StdCall {func:func @ (StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrList|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostLstat|StdFn::HostReadDir|StdFn::HostReadlink|StdFn::HostReadv2|StdFn::HostPread|StdFn::HostRead|StdFn::HostWritev2|StdFn::HostPwrite|StdFn::HostPwritev|StdFn::HostPreadv|StdFn::HostPwritev2|StdFn::HostPreadv2|StdFn::HostVmsplice|StdFn::HostWrite|StdFn::HostSocketSend|StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostClockRes|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs),args}=>{
                        if matches!(func,StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostReadlink) && check {
                            let input=state.values[self.id(&args[0])];
                            let d=input.descriptor.ok_or_else(||error(self.f,"xattr name lacks descriptor"))?;
                            if input.invalid||input.unproved_address {return Err(error(self.f,"xattr name lacks live checked bytes"));}
                            d.access(1,false).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Bytes{return Err(error(self.f,"xattr name encoding mismatch"));}
                        }
                        let target=state.values[self.id(&args[1])];
                        if check {
                            if target.invalid||target.unproved_address{return Err(error(self.f,"host bulk I/O lacks a live checked byte descriptor"));}
                            let d=target.descriptor.ok_or_else(||error(self.f,"host bulk I/O lacks a byte descriptor"))?;
                            d.access(1,matches!(func,StdFn::HostReadv2|StdFn::HostPread|StdFn::HostPreadv|StdFn::HostPreadv2|StdFn::HostRead|StdFn::HostReadDir|StdFn::HostLstat|StdFn::HostXattrGet|StdFn::HostReadlink|StdFn::HostXattrList|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostClockRes|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs)).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"host bulk I/O cannot reinterpret non-u8 storage"));}
                            if matches!(func,StdFn::HostReadv2|StdFn::HostPread|StdFn::HostPreadv|StdFn::HostPreadv2|StdFn::HostRead|StdFn::HostReadDir|StdFn::HostLstat|StdFn::HostXattrGet|StdFn::HostReadlink|StdFn::HostXattrList|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostClockRes|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs)&&d.object&frozen!=0{return Err(error(self.f,"host read targets a frozen shared object"));}                        }
                        if matches!(func,StdFn::HostReadv2|StdFn::HostWritev2|StdFn::HostPreadv|StdFn::HostPwritev|StdFn::HostPreadv2|StdFn::HostPwritev2) {
                            let second=state.values[self.id(&args[2])];
                            if check {
                                if second.invalid||second.unproved_address{return Err(error(self.f,"vectored I/O lacks live checked second view"));}
                                let d=second.descriptor.ok_or_else(||error(self.f,"vectored I/O lacks second descriptor"))?;
                                d.access(1,matches!(func,StdFn::HostReadv2|StdFn::HostPreadv|StdFn::HostPreadv2)).map_err(|m|error(self.f,m))?;
                                if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"vectored I/O requires u8 encoding"));}
                                if matches!(func,StdFn::HostReadv2|StdFn::HostPreadv|StdFn::HostPreadv2) && d.object&frozen!=0{return Err(error(self.f,"vectored read targets a frozen shared object"));}
                            }
                            if matches!(func,StdFn::HostReadv2|StdFn::HostPreadv|StdFn::HostPreadv2) {self.write(state,Self::memory_places(second),Value::default(),check)?;}                        }
                        if matches!(func,StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom) && check {
                            let address=state.values[self.id(&args[4])];
                            if address.invalid||address.unproved_address{return Err(error(self.f,"socket address lacks live checked bytes"));}
                            let d=address.descriptor.ok_or_else(||error(self.f,"socket address lacks descriptor"))?;
                            d.access(1,*func==StdFn::HostSocketRecvFrom).map_err(|m|error(self.f,m))?;
                            if *func==StdFn::HostSocketRecvFrom && d.object&frozen!=0{return Err(error(self.f,"socket address targets a frozen shared object"));}
                            if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"socket address requires u8 encoding"));}
                        }
                        if matches!(func,StdFn::HostEpollPwait|StdFn::HostEpollPwait2) && check {
                            let sigset=state.values[self.id(&args[3])];
                            if sigset.invalid||sigset.unproved_address{return Err(error(self.f,"epoll signal set lacks live checked bytes"));}
                            let d=sigset.descriptor.ok_or_else(||error(self.f,"epoll signal set lacks a byte descriptor"))?;
                            d.access(1,false).map_err(|m|error(self.f,m))?;
                            if d.encoding!=Encoding::Integer(false,8){return Err(error(self.f,"epoll signal set requires u8 encoding"));}
                        }
                        if *func==StdFn::HostSocketRecvFrom {let address=state.values[self.id(&args[4])];self.write(state,Self::memory_places(address),Value::default(),check)?;}
                        // Partial external writes kill numeric/payload precision,
                        // not initialization facts or the original allocation.
                        if matches!(func,StdFn::HostReadv2|StdFn::HostPread|StdFn::HostPreadv|StdFn::HostPreadv2|StdFn::HostRead|StdFn::HostReadDir|StdFn::HostLstat|StdFn::HostXattrGet|StdFn::HostReadlink|StdFn::HostXattrList|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostClockRes|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs){self.write(state,Self::memory_places(target),Value::default(),check)?;}
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::StdCall {func:func @ (StdFn::SliceSet {..}|StdFn::BufWrite|StdFn::DmaWrite|StdFn::AtomicStore|StdFn::AtomicFetchAdd|StdFn::AtomicCas|StdFn::BufCopy|StdFn::BufFill),args}=>{
                        let target=state.values[self.id(&args[0])];
                        if check&&target.unproved_address {return Err(error(self.f,"indirect access lacks a checked byte descriptor"));}
                        if check {if let (Some(d),StdFn::SliceSet {elem_size,is_f32})=(target.descriptor,*func) {d.store(elem_size,is_f32).map_err(|m|error(self.f,m))?;}}
                        let target_places=Self::memory_places(target);
                        if check&&target_places&frozen!=0{return Err(error(self.f,"cannot write through an alias while a shared reference is live"));}
                        let func=*func;
                        let payload=match func {
                            StdFn::BufCopy=>{
                                let source=state.values[self.id(&args[2])].places;
                                if check&&source==0{return Err(error(self.f,"copy from unresolved memory"));}
                                self.load(state,source)
                            }
                            StdFn::BufFill|StdFn::AtomicCas=>state.values[self.id(&args[3])].stored(),
                            _=>state.values[self.id(&args[2])].stored(),
                        };
                        let width=if let StdFn::SliceSet {elem_size,..}=func{elem_size}else{8};
                        let index=state.values[self.id(&args[1])].number;
                        let old=self.read_word(state,target,index,width);
                        if matches!(func,StdFn::SliceSet {..}|StdFn::BufWrite|StdFn::DmaWrite|StdFn::AtomicStore){self.write_word(state,target,index,width,payload,check)?;}else{self.write(state,target_places,payload,check)?;}
                        if matches!(func,StdFn::AtomicFetchAdd|StdFn::AtomicCas){
                            if check&&old.invalid{return Err(error(self.f,"atomic read of an invalidated loan"));}
                            value=Value {reads:trace.0|old.loans,moves:trace.1,..old.join(payload)};
                        }else {value=Value {reads:trace.0,moves:trace.1,..Value::default()};}
                    }
                    SirExpr::StdCall {func:StdFn::MmioWrite,args}=>{
                        self.write(state,1,state.values[self.id(&args[3])],check)?;
                        value=Value {reads:trace.0,moves:trace.1,..Value::default()};
                    }
                    SirExpr::Call {func_name,args}=>{
                        for (arg,(_,ty,_)) in args.iter().zip(&self.funcs[func_name.as_str()].params) {
                            self.expect_descriptor(state.values[self.id(arg)],ty,check)?;
                        }
                        // Body-derived transitive read-only evidence can rule
                        // out writes, but does not rule out reads or returned
                        // loans. For all other callees keep the previous weak
                        // writeback to every reachable argument object.
                        let places=self.reachable(state,value.places);
                        // Immutable input views cannot be write targets: their
                        // body is independently checked with readonly physical
                        // descriptors. SRET writes the backing words, not the
                        // referents of old fields in that backing object.
                        let mut write_places=0;
                        for(arg,(_,ty,_))in args.iter().zip(&self.funcs[func_name.as_str()].params){
                            let a=state.values[self.id(arg)];
                            if !matches!(ty,Type::Ref(_)|Type::Str|Type::Slice {mutable:false,..}|Type::AbiWord {..})&&!a.descriptor.is_some_and(|d|!d.writable){
                                write_places|=if matches!(ty,Type::Sret(_)){Self::memory_places(a)}else{self.reachable(state,Self::memory_places(a))};
                            }
                        }
                        let payload=self.load(state,places).join(value.stored());
                        if check&&memory_result.is_none()&&payload.invalid&&self.effects.contract(func_name).is_none(){return Err(error(self.f,"callee may read an invalid indirect loan"));}
                        if let Some(result)=memory_result{
                            value=Value {reads:trace.0,moves:trace.1,..Value::from_argument(result)};
                            if let Some(memory)=&loan_memory{
                                for old in state.values.iter_mut().chain(&mut state.memory).chain(&mut state.fields).chain(state.heap.values_mut().flatten()){if (old.descriptor.map_or(old.places,|d|d.object)|old.length_places)&memory.renewed!=0{old.invalid=true;}}
                                state.heap_live=memory.may_live;
                                let heap_bytes=memory.cells.iter().enumerate().filter(|(i,_)|self.parts[*i].is_none()).map(|(_,c)|c.words.len()*std::mem::size_of::<Value>()).sum::<usize>();
                                if heap_bytes>self.heap_budget{return Err(error(self.f,"dynamic interprocedural heap-state budget exceeded"));}
                                for (i,cell) in memory.cells.iter().enumerate(){if memory.dirty[i]{
                                if let Some((base,n))=self.parts[i]{
                                    let mut words:Vec<_>=cell.words.iter().take(n).copied().map(Value::from_argument).collect();
                                    for index in 0..words.len(){if let Some(Type::AbiWord {view,lane:0})=self.field_types[base+index]{
                                        if index+1>=words.len(){continue;}if words[index].number==Some(0)&&words[index+1].number==Some(0){continue;}
                                        // Every callee output arm is independently pair-checked.
                                        // CFG payload joins retain the field's exact origin set,
                                        // even when null/non-null arms erase the descriptor itself.
                                        let token=self.size+base+index;
                                        let mut d=words[index].descriptor.unwrap_or_else(||{let mut d=self.parameter_descriptor(view,token).unwrap();d.object=if words[index].places==0{1}else{words[index].places};d.offset=None;if !matches!(view.as_ref(),Type::Ref(_)){d.bytes=None;d.len=None;}d});
                                        d.token=Some(token);words[index].descriptor=Some(d);words[index].unproved_address=false;if words[index+1].number.is_none(){words[index+1].length_token=Some(token);}
                                    }}
                                    for (index,a) in words.into_iter().enumerate(){self.write_field(state,1u128<<i,index,a,check)?;}
                                }else{state.memory[i]=Value::from_argument(cell.summary);if !cell.words.is_empty(){state.heap.insert(i,cell.words.iter().copied().map(Value::from_argument).collect());}else{state.heap.remove(&i);}}
                            }}}
                        }else if let Some(contract)=self.effects.contract(func_name){
                            use crate::sir_param_contracts::Op;
                            // Plans are flattened and transfer never recurses.
                            // One bounded scratch stack serves every call/event.
                            let values=&mut *plan_values;values.clear();values.reserve(contract.ops.len());
                            for op in &contract.ops{
                                let out=match *op{
                                    Op::Input(i)=>{let mut a=state.values[self.id(&args[i])].stored();if matches!(self.funcs[func_name.as_str()].params[i].1,Type::Struct(_)){if let SirExpr::Var(s)|SirExpr::StructLit {slot:s,..}=&args[i]{a.places=self.places[*s];}}a},
                                    Op::Clean=>Value::default(),
                                    Op::Number(n)=>Value {number:Some(n),..Value::default()},
                                    Op::Erase(a)=>Value {descriptor:None,number:None,length_token:None,unproved_address:values[a].unproved_address||values[a].descriptor.is_some(),..values[a]},
                                    Op::RawLen(a)=>Value {number:values[a].descriptor.and_then(|d|d.len).and_then(|n|i64::try_from(n).ok()),length_token:values[a].descriptor.and_then(|d|d.token),..Value::default()},
                                    Op::FieldLoad(a,i)=>{let data=self.field(state,values[a].places,i);if check&&(values[a].invalid||data.invalid){return Err(error(self.f,"callee read of invalidated aggregate field"));}data},
                                    Op::FieldStore(a,i,b)=>{if check&&values[a].invalid{return Err(error(self.f,"callee field store through invalidated alias"));}self.write_field(state,values[a].places,i,values[b],check)?;Value::default()},
                                    Op::WordLoad(a,index,width)=>{let data=self.read_word(state,values[a],values[index].number,width);if check&&(values[a].invalid||data.invalid){return Err(error(self.f,"callee read of invalidated owner word"));}data},
                                    Op::WordStore(a,index,b,width)=>{if check&&values[a].invalid{return Err(error(self.f,"callee write through invalidated owner alias"));}self.write_word(state,values[a],values[index].number,width,values[b],check)?;Value::default()},
                                    Op::Join(a,b)=>values[a].join(values[b]),
                                    Op::Load(a)=>{
                                        if check&&values[a].places==0{return Err(error(self.f,"callee indirect load without a resolved memory place"));}
                                        let data=self.load(state,self.reachable(state,values[a].places));
                                        if check&&(values[a].invalid||data.invalid){return Err(error(self.f,"callee load of an invalidated loan"));}data
                                    }
                                    Op::Store(a,b)=>{if check&&values[a].invalid{return Err(error(self.f,"callee store through an invalidated alias"));}self.write(state,values[a].places,values[b],check)?;Value::default()},
                                };values.push(out);
                            }
                            let result=values[contract.result];
                            value=Value {reads:trace.0|payload.loans,moves:trace.1,length_clean:false,length_loans:result.loans,length_shared:result.shared,length_places:result.places,..result};
                        }else{
                            if write_places!=0&&self.effects.may_write(func_name) {self.write(state,write_places,payload,check)?;}
                            value=Value {reads:trace.0|payload.loans,moves:trace.1,length_clean:false,length_loans:payload.loans,length_shared:payload.shared,length_places:payload.places,..payload};
                        }
                        if memory_result.is_none(){
                            let mut origins=1u128;
                            for(arg,(_,ty,_))in args.iter().zip(&self.funcs[func_name.as_str()].params){let a=state.values[self.id(arg)];origins|=self.input_origins(state,a,ty);}
                            for(param,(arg,(_,ty,_)))in args.iter().zip(&self.funcs[func_name.as_str()].params).enumerate(){if let Type::Sret(name)=ty{
                                let target=state.values[self.id(arg)];
                                for field in 0..self.layouts.sret_bytes(name)?/8{if let Some(Type::AbiWord {view,lane:0})=self.layouts.field(&Type::Struct(name.clone()),field){
                                    if let Some((base,_))=self.parts.get(target.places.trailing_zeros() as usize).copied().flatten(){if state.pairs[base+field]{continue;}}
                                    let token=self.id(e).checked_mul(64).and_then(|n|n.checked_add(param)).and_then(|n|n.checked_mul(262_145)).and_then(|n|n.checked_add(field)).and_then(|n|n.checked_add(self.size+self.field_count+self.f.locals.len())).ok_or_else(||error(self.f,"output snapshot token overflow"))?;
                                    let mut d=self.parameter_descriptor(view,self.id(e)).ok_or_else(||error(self.f,"missing output lane schema"))?;d.object=origins;d.token=Some(token);if !matches!(view.as_ref(),Type::Ref(_)){d.bytes=None;d.len=None;}d.generation=None;
                                    self.write_field(state,target.places,field,Value {places:origins,descriptor:Some(d),shared:payload.shared|if matches!(view.as_ref(),Type::Str){d.object}else{0},..payload.stored()},check)?;
                                    self.write_field(state,target.places,field+1,Value {length_token:Some(token),..Value::default()},check)?;
                                }}
                            }}
                        }
                        // Loan plans are NOT byte/descriptor plans: Join may
                        // stand for arithmetic, range clamping or branch merge.
                        // Never reinterpret their loan payload as a pointer or
                        // numeric/length certificate across a call boundary.
                        value.descriptor=None;value.number=None;value.length_token=None;
                        let ret=&self.funcs[func_name.as_str()].ret_ty;
                        if matches!(ret,Type::Ref(_)){value.descriptor=self.parameter_descriptor(ret,self.id(e));value.shared|=payload.shared;}
                        if let Some(result)=memory_result {value.descriptor=result.descriptor;value.number=result.number;value.length_token=result.length_token;value.unproved_address|=result.unproved;if let Some(d)=result.descriptor{value.places|=d.object;}}
                        if value.descriptor.is_none()&&matches!(ret,Type::Str|Type::Slice {..}|Type::Ref(_)){
                            let mut origins=1u128;for (arg,(_,ty,_)) in args.iter().zip(&self.funcs[func_name.as_str()].params){let a=state.values[self.id(arg)];origins|=self.input_origins(state,a,ty);}
                            let mut d=self.parameter_descriptor(ret,self.id(e)).ok_or_else(||error(self.f,"missing typed return postcondition"))?;d.object=origins;d.generation=None;d.token=Some(self.id(e));
                            value.descriptor=Some(d);value.places=origins;
                            if matches!(ret,Type::Str){value.shared|=d.object;}
                        }
                        let writes=if memory_result.is_some(){loan_memory.as_ref().map_or(write_places,|m|m.dirty.iter().enumerate().filter(|(_,dirty)|**dirty).fold(0,|bits,(i,_)|bits|(1u128<<i)))}else{write_places};
                        if check&&self.effects.may_write(func_name)&&writes&frozen!=0{return Err(error(self.f,"callee may write an object frozen by a shared reference"));}
                        value=self.expect_descriptor(value,ret,check)?;
                        // Preserve only the precise source of a direct result;
                        // arbitrary arithmetic, storage and unknown calls may
                        // erase this diagnostic information.
                        value.ticket_origin=if ticket_result_origin!=0 {ticket_result_origin}
                            else if let Some(contract)=self.effects.contract(func_name) {
                                // Only an exact body-derived identity result is
                                // an identity transfer. Arithmetic/join/load or
                                // unknown calls do not prove ticket provenance.
                                if !contract.writes {
                                    if let Some(crate::sir_param_contracts::Op::Input(index))=contract.ops.get(contract.result) {
                                        args.get(*index).map_or(0,|a|state.values[self.id(a)].ticket_origin)
                                    }else{0}
                                }else{0}
                            }else{0};
                    }
                    SirExpr::StdCall {func,args}=>{
                        // Descriptor/move/IO operations below do not copy words
                        // between process memory objects. Unclassified reference
                        // intrinsics must not silently erase an indirect loan.
                        if !matches!(func,StdFn::FatPtrRawPtr|StdFn::FatPtrMake|StdFn::SliceSubslice {..}|StdFn::StrSlice|StdFn::BlackBox|StdFn::FreeBuf|StdFn::DmaSubmit|StdFn::DmaComplete|StdFn::DmaFree|StdFn::DeviceRelease|StdFn::Print|StdFn::Println|StdFn::Eprintln|StdFn::PrintInt|StdFn::PrintHex|StdFn::PrintBool|StdFn::Assert|StdFn::AssertEq|StdFn::AssertNe) {
                            let signature=func.signature();
                            let memory_args=signature.arguments.iter().any(|kind|matches!(kind,crate::intrinsic_contracts::ArgKind::Array|crate::intrinsic_contracts::ArgKind::ByteSlice {..}|crate::intrinsic_contracts::ArgKind::Slice|crate::intrinsic_contracts::ArgKind::Owned|crate::intrinsic_contracts::ArgKind::Dma|crate::intrinsic_contracts::ArgKind::Flight|crate::intrinsic_contracts::ArgKind::Str|crate::intrinsic_contracts::ArgKind::ArrayOrSlice|crate::intrinsic_contracts::ArgKind::Hashable|crate::intrinsic_contracts::ArgKind::FatPtr|crate::intrinsic_contracts::ArgKind::Sized));
                            if memory_args {
                                let payload=self.load(state,self.reachable(state,value.places)).join(value);
                                if check&&(payload.loans!=0||payload.invalid){return Err(error(self.f,"intrinsic has no indirect-loan memory contract"));}
                                value=value.join(payload);
                            }
                        }
                        // A union of operand loans is not an identity transfer
                        // for either numeric constants or physical descriptors.
                        if func.signature().arguments.iter().zip(args).any(|(kind,arg)|matches!(kind,crate::intrinsic_contracts::ArgKind::Int|crate::intrinsic_contracts::ArgKind::Float)&&state.values[self.id(arg)].descriptor.is_some()){value.unproved_address=true;}
                        value.descriptor=None;value.number=None;value.length_token=None;
                        // A scalar/void result is a plain value, not a reference or
                        // owner: it must not inherit `shared`/`places` (or loan
                        // identity) from a reference-typed operand. Otherwise the
                        // result (e.g. `poll(&f)`) would keep `f` frozen by a live
                        // shared reference after the call has consumed the borrow.
                        match func.signature().result {
                            crate::intrinsic_contracts::ResultKind::Int|crate::intrinsic_contracts::ResultKind::Bool|crate::intrinsic_contracts::ResultKind::Float|crate::intrinsic_contracts::ResultKind::Void=>{
                                value.shared=0;value.places=0;
                                // Numeric operations can preserve or transform
                                // erased address bits (notably bitcasts and
                                // wrapping_add(x, 0)). Keep numeric input loans,
                                // but never interpret them as pointer evidence.
                                let numeric_loans=func.signature().arguments.iter().zip(args).filter(|(kind,_)|matches!(kind,crate::intrinsic_contracts::ArgKind::Int|crate::intrinsic_contracts::ArgKind::Float|crate::intrinsic_contracts::ArgKind::Word)).fold(0,|loans,(_,arg)|loans|state.values[self.id(arg)].loans);
                                value.loans=numeric_loans;
                                value.unproved_address|=numeric_loans!=0;
                                value.invalid=false;
                            },
                            _=>{}
                        }
                    }
                    _=>{
                        if expr_children(e).any(|child|state.values[self.id(child)].descriptor.is_some()){value.unproved_address=true;}
                    }
                }
                match e {
                    SirExpr::Binary {op,lhs,rhs,..}=>{
                        let a=state.values[self.id(lhs)];let b=state.values[self.id(rhs)];
                        value.number=if a.descriptor.is_none()&&b.descriptor.is_none(){a.number.zip(b.number).and_then(|(a,b)|constant_binary(*op,a,b))}else{None};
                        value.length_token=None;
                    }
                    SirExpr::Unary {op,expr}=>{
                        value.number=state.values[self.id(expr)].number.map(|n|match op{UnaryOp::Neg=>n.wrapping_neg(),UnaryOp::BitNot=>!n,UnaryOp::Not=>i64::from(n==0)});
                        value.length_token=None;
                    }
                    SirExpr::Int(_)|SirExpr::Bool(_)|SirExpr::Var(_)|SirExpr::Call {..}|SirExpr::StdCall {..}|SirExpr::Index {..}|SirExpr::FieldLoad {..}|SirExpr::SafeGetOr {..}=>{},
                    _=>{value.number=None;value.length_token=None;},
                }
                if check&&value.invalid{return Err(error(self.f,"computed value contains an invalidated loan"));}
                let id=self.id(e);state.values[id]=value;
                if let Some(fields)=aggregate_result_fields{state.pending_aggregate=Some((id,fields.into_iter().map(Value::from_argument).collect()));}
            }
        }Ok(())
    }
}
pub(crate) fn constant_binary(op:BinOp,a:i64,b:i64)->Option<i64>{
    use BinOp::*;
    Some(match op {
        Add=>a.wrapping_add(b),Sub=>a.wrapping_sub(b),Mul=>a.wrapping_mul(b),Div=>a.checked_div(b)?,Rem=>a.checked_rem(b)?,SafeDiv=>a.checked_div(b).unwrap_or(0),
        BitAnd=>a&b,BitOr=>a|b,BitXor=>a^b,Shl=>a.wrapping_shl(b as u32),Shr=>a.wrapping_shr(b as u32),
        Eq=>i64::from(a==b),Ne=>i64::from(a!=b),Lt=>i64::from(a<b),Le=>i64::from(a<=b),Gt=>i64::from(a>b),Ge=>i64::from(a>=b),And=>i64::from(a!=0&&b!=0),Or=>i64::from(a!=0||b!=0),
    })
}
pub(crate) fn verify<'a>(f:&'a SirFunc,nodes:&[Node<'_>],effects:&crate::sir_effects::Summaries<'a>,layouts:&'a crate::sir_layout::Layouts<'a>,strings:&'a [String],funcs:&'a HashMap<&'a str,&'a SirFunc>)->Result<(),Diagnostic>{
    let mut ids=HashMap::new();let mut size=f.locals.len();let mut owners=vec![0;size];let mut owner_fields=vec![Vec::new();size];let mut count=0;
    for (i,local) in f.locals.iter().enumerate(){
        if local.qword_count==0{continue;}
        for offset in layouts.linear_offsets(&local.ty)?{
            if offset>=local.qword_count{return Err(error(f,"linear owner field exceeds local storage"));}
            if count>=128{return Err(error(f,"owner-fact budget exceeded (128)"));}
            let owner=1u128<<count;count+=1;owners[i]|=owner;owner_fields[i].push((offset,owner));
        }
    }
    let mut places=vec![0;f.locals.len()];let mut cells=1;
    let mut new_place=||->Result<u128,Diagnostic>{
        if cells>=128{return Err(error(f,"memory-place budget exceeded (127 local/temp objects)"));}
        let bit=1u128<<cells;cells+=1;Ok(bit)
    };
    for (i,l) in f.locals.iter().enumerate(){if l.qword_count!=0&&matches!(l.ty,Type::Sret(_)|Type::Array(..)|Type::Struct(_)|Type::OwnedBuf|Type::MappedPages|Type::DmaBuf|Type::DmaInFlight){places[i]=new_place()?;}}
    for node in nodes {if let Some(Event::Eval(SirExpr::StdCall {func:StdFn::SharedBorrow,args}))=node.event {
        if let SirExpr::Var(slot)=args[0]{if places[slot]==0{places[slot]=new_place()?;}}
    }}
    let mut temps=HashMap::new();
    for node in nodes {if let Some(event)=node.event {
        let exprs=match event {Event::Eval(e)|Event::Bind(_,e)|Event::Store(_,e)|Event::Consume(_,e)|Event::Return(e)=>[Some(e),None,None],Event::ConsumeField(_,_,e)=>[Some(e),None,None],Event::Select(e,a,c)=>[Some(e),Some(a),Some(c)],Event::Exit|Event::Reenter|Event::Tail(_)|Event::Vector {..}=>[None;3]};
        for e in exprs.into_iter().flatten(){
            if let std::collections::hash_map::Entry::Vacant(entry)=ids.entry(std::ptr::from_ref(e)){
                entry.insert(size);size+=1;
                if matches!(e,SirExpr::StdCall {func:StdFn::TryResizeBuf|StdFn::EmptyBuf|StdFn::AllocBuf|StdFn::DmaAlloc,..}){temps.insert(std::ptr::from_ref(e),new_place()?);}
            }
        }
    }}
    let mut allocation_pool=0;
    if nodes.iter().any(|n|matches!(n.event,Some(Event::Eval(SirExpr::Call {func_name,..})) if effects.may_allocate(func_name))){
        // Same explicit 127-object budget as direct allocations. Spare objects
        // acquire payload words lazily, not 4096 fields in every CFG state.
        drop(new_place);while cells<128{allocation_pool|=1u128<<cells;cells+=1;}
    }
    // Snapshot only at basic-block boundaries, not after every expression.
    // Transfer/check every event in order inside a block. This changes storage,
    // not which memory/lifetime rules are mandatory.
    // A physically sequential graph needs neither reachability/leader arrays
    // nor block/edge allocation. Stop at the first reachable terminal below.
    let linear=nodes.iter().enumerate().all(|(i,n)|n.next.as_slice().is_empty()||n.next.as_slice()==[i+1]);
    let blocks=if linear{Vec::new()}else{basic_blocks(nodes,f.span)?};
    let mut parts=vec![None;cells];let mut field_count=0usize;
    for(slot,l)in f.locals.iter().enumerate(){if places[slot]!=0&&l.qword_count!=0{let count=match &l.ty{Type::Struct(_)=>l.qword_count,Type::Sret(name)=>layouts.sret_bytes(name)?/8,_=>0};if count!=0{parts[places[slot].trailing_zeros() as usize]=Some((field_count,count));field_count=field_count.checked_add(count).ok_or_else(||error(f,"field state extent overflow"))?;}}}
    for n in nodes{if let Some(Event::Eval(e @ SirExpr::StdCall {func:StdFn::EmptyBuf|StdFn::AllocBuf|StdFn::DmaAlloc,args}))=n.event{if let Some(SirExpr::Int(count))=args.first(){let count=*count;if (0..=4096).contains(&count){let count=count as usize;let place=temps[&std::ptr::from_ref(e)];parts[place.trailing_zeros() as usize]=Some((field_count,count));field_count=field_count.checked_add(count).ok_or_else(||error(f,"owner word fact extent overflow"))?;}}}}
    if field_count>262_144{return Err(error(f,"aggregate field fact budget exceeded"));}
    let mut field_types=vec![None;field_count];
    for(slot,l)in f.locals.iter().enumerate(){if places[slot]!=0{if let Some((base,n))=parts[places[slot].trailing_zeros() as usize]{let ty=match &l.ty{Type::Sret(name)=>Type::Struct(name.clone()),other=>other.clone()};for index in 0..n{field_types[base+index]=layouts.field(&ty,index);}}}}

    let mut aggregate_result_words=0usize;
    for node in nodes{if let Some(Event::Eval(SirExpr::Call {func_name,..}))=node.event{if let Some(callee)=funcs.get(func_name.as_str()){if let Type::Struct(name)=&callee.ret_ty{aggregate_result_words=aggregate_result_words.max(layouts.sret_bytes(name)?/8);}}}}
    let bytes=size.checked_add(cells).and_then(|n|n.checked_add(field_count)).and_then(|n|n.checked_mul(std::mem::size_of::<Value>())).and_then(|n|n.checked_add(field_count)).and_then(|n|n.checked_add(f.locals.len())).and_then(|n|n.checked_add(std::mem::size_of::<Option<(usize,Vec<Value>)>>())).and_then(|n|aggregate_result_words.checked_mul(std::mem::size_of::<Value>()).and_then(|extra|n.checked_add(extra))).and_then(|n|n.checked_mul(blocks.len().max(1)));
    if bytes.map_or(true,|n|n>64*1024*1024){return Err(error(f,"borrow-state memory budget exceeded"));}
    let byte_layout=crate::sir_byte_masks::Layout::new(f,&places,cells,layouts)?;
    let byte_initial=byte_layout.initial();
    let bytes=bytes.and_then(|n|byte_initial.bytes().checked_add(16).and_then(|b|b.checked_mul(blocks.len().max(1))).and_then(|b|n.checked_add(b)));
    if bytes.map_or(true,|n|n>64*1024*1024){return Err(error(f,"combined borrow/byte-state memory budget exceeded"));}
    let mut address_operands=HashSet::new();
    for n in nodes {if let Some(Event::Eval(SirExpr::StdCall {func:StdFn::SliceFromArray|StdFn::SretBorrow,args}))=n.event {if matches!(args[0],SirExpr::Var(_)){address_operands.insert(std::ptr::from_ref(&args[0]));}}}
    let mut precise_calls=HashSet::new();
    let mut roots:Vec<_>=f.body.iter().collect();
    while let Some(s)=roots.pop(){let root=match s{
        SirStmt::Let {init,..}|SirStmt::Assign {val:init,..}|SirStmt::Expr(init)|SirStmt::Return(Some(init))=>Some(init),
        SirStmt::If {cond,then_body,else_body}=>{roots.extend(then_body);roots.extend(else_body);Some(cond)},
        SirStmt::While {cond,body}=>{roots.extend(body);Some(cond)},
        SirStmt::ForRange {body,..}=>{roots.extend(body);None},
        SirStmt::Switch {scrut,cases,default_body}=>{roots.extend(default_body);for(_,b)in cases{roots.extend(b);}Some(scrut)},
        SirStmt::CfgGraph {blocks,..}=>{for b in blocks{roots.extend(&b.stmts);if let SirCfgTerm::Return(Some(e))|SirCfgTerm::Branch {cond:e,..}=&b.term{if matches!(e,SirExpr::Call {..}){precise_calls.insert(std::ptr::from_ref(e));}}}None},
        _=>None,
    };if let Some(e @ SirExpr::Call {..})=root{precise_calls.insert(std::ptr::from_ref(e));}}
    let mut stores=HashMap::new();let mut todo:Vec<_>=f.body.iter().collect();
    while let Some(s)=todo.pop(){match s {
        SirStmt::IndexAssign {base_slot,idx,val}=>{stores.insert(std::ptr::from_ref(val),(*base_slot,Some(idx),None));},
        SirStmt::FieldAssign {base_slot,offset_slots,val}=>{stores.insert(std::ptr::from_ref(val),(*base_slot,None,Some(*offset_slots)));},
        SirStmt::If {then_body,else_body,..}=>{todo.extend(then_body);todo.extend(else_body);},
        SirStmt::While {body,..}|SirStmt::ForRange {body,..}=>todo.extend(body),
        SirStmt::CfgGraph {blocks,..}=>for b in blocks{todo.extend(&b.stmts);},
        SirStmt::Switch {cases,default_body,..}=>{todo.extend(default_body);for (_,body) in cases{todo.extend(body);}},_=>{},
    }}
    let heap_budget=(64*1024*1024-bytes.unwrap())/blocks.len().max(1);
    let model=Model {allocation_pool,heap_budget,f,ids,owners,owner_fields,places,temps,cells,size,effects,layouts,strings,funcs,byte_layout,address_operands,precise_calls,stores,parts,field_count,field_types};
    let mut work=20_000_000usize;
    let shared=nodes.iter().any(|n|matches!(n.event,Some(Event::Eval(SirExpr::StdCall {func:StdFn::SharedBorrow|StdFn::BytesAsStr|StdFn::SliceFromArray|StdFn::SliceFromBuf|StdFn::SliceSubslice {..},..}|SirExpr::Call {..}))))||f.locals.iter().any(|l|matches!(l.ty,Type::Ref(_)|Type::Slice {..}));
    let live=if shared {model.reference_liveness(nodes,&mut work,bytes.unwrap())?}else{Vec::new()};
    let mut initial=State {values:vec![Value::default();model.size],memory:vec![Value::default();model.cells],fields:vec![Value::default();model.field_count],pairs:vec![false;model.field_count],local_pairs:vec![false;f.locals.len()],pending_aggregate:None,returned:false,heap:HashMap::new(),heap_live:0,live:0,generations:1|model.places.iter().zip(&f.locals).filter(|(_,l)|!l.ty.is_linear()).fold(0,|all,(p,_)|all|*p),bytes:byte_initial};
    // Lowered ABI struct pointer components are Int parameters too. Caller
    // memory is an alias overapproximation, not pointer-validity evidence.
    for (_,ty,s) in &f.params{initial.generations|=model.places[*s];if !matches!(ty,Type::Sret(_)){model.byte_layout.define(&mut initial.bytes,model.places[*s]);}initial.live|=model.owners[*s];if !ty.is_linear(){initial.values[*s].places=match ty{Type::Sret(_)|Type::Array(..)|Type::Struct(_)=>model.places[*s],Type::Str|Type::Slice {..}|Type::Ref(_)|Type::AbiWord {lane:0,..}=>1,_=>0};}initial.values[*s].descriptor=model.parameter_descriptor(ty,*s);if matches!(ty,Type::Ref(_)){initial.values[*s].shared=1;}}
    for(_,ty,slot)in &f.params{if matches!(ty,Type::Struct(_)){if let Some((base,n))=model.parts[model.places[*slot].trailing_zeros() as usize]{for index in 0..n{if matches!(model.field_types[base+index],Some(Type::AbiWord {lane:0,..})){initial.pairs[base+index]=true;initial.fields[base+index].places=1;}}}}}
    for(_,ty,slot)in &f.params{if let Type::AbiWord {lane:1,..}=ty{initial.values[*slot].length_token=slot.checked_sub(1);}}
    for(_,_,slot)in &f.params{model.update_local_pair(&mut initial,*slot);}
    let mut plan_values=Vec::new();
    // With no joins/backedges, the initial state is already the fixed point at
    // entry. Check each transfer exactly once; there are no predecessor facts
    // requiring the unchecked solver + checked replay used for general CFGs.
    if linear{
        for (n,node) in nodes.iter().enumerate(){
            vb::charge_work(model.event_work(node.event).max(1),f.span)?;
            work=work.checked_sub(model.event_work(node.event).max(1)).ok_or_else(||error(f,"borrow solver work limit"))?;
            model.transfer(node.event,&mut initial,true,&mut plan_values,live.get(n).map(Vec::as_slice),&mut work)?;
            if node.next.as_slice().is_empty(){break;}
        }return Ok(());
    }
    if blocks.len()==1&&blocks[0].next.is_empty(){
        for &n in &blocks[0].nodes{
            vb::charge_work(model.event_work(nodes[n].event).max(1),f.span)?;
            work=work.checked_sub(model.event_work(nodes[n].event).max(1)).ok_or_else(||error(f,"borrow solver work limit"))?;
            model.transfer(nodes[n].event,&mut initial,true,&mut plan_values,live.get(n).map(Vec::as_slice),&mut work)?;
        }return Ok(());
    }
    let mut incoming=vec![None;blocks.len()];incoming[0]=Some(initial);
    let mut queue=VecDeque::from([0]);let mut queued=vec![false;blocks.len()];queued[0]=true;
    while let Some(i)=queue.pop_front(){
        queued[i]=false;
        let mut out=incoming[i].as_ref().unwrap().clone();
        for &n in &blocks[i].nodes {
            vb::charge_work(model.event_work(nodes[n].event).max(1),f.span)?;
            work=work.checked_sub(model.event_work(nodes[n].event).max(1)).ok_or_else(||error(f,"borrow solver work limit"))?;
            model.transfer(nodes[n].event,&mut out,false,&mut plan_values,None,&mut work)?;
        }
        for &next in &blocks[i].next {
            vb::charge_work((model.size+model.cells+model.field_count).max(1),f.span)?;
            work=work.checked_sub((model.size+model.cells+model.field_count).max(1)).ok_or_else(||error(f,"borrow edge-work limit"))?;
            let changed=match &mut incoming[next] {
                None=>{incoming[next]=Some(out.clone());true}
                Some(old)=>{
                    let mut changed=old.bytes.intersect(&out.bytes);let returned=old.returned&&out.returned;changed|=returned!=old.returned;old.returned=returned;for(a,b)in old.pairs.iter_mut().chain(&mut old.local_pairs).zip(out.pairs.iter().chain(&out.local_pairs)){let v=*a&&*b;changed|=*a!=v;*a=v;}let generations=old.generations&out.generations;changed|=generations!=old.generations;old.generations=generations;let live=old.live|out.live;changed|=live!=old.live;old.live=live;
                    for (&cell,words) in &out.heap{
                        if let Some(previous)=old.heap.get_mut(&cell){if previous.len()==words.len(){for(a,b)in previous.iter_mut().zip(words){let next=a.join(*b);changed|=next!=*a;*a=next;}}else{changed|=!previous.is_empty();previous.clear();}}
                        else{old.heap.insert(cell,words.iter().map(|a|a.join(old.memory[cell])).collect());changed=true;}
                    }
                    let heap_live=old.heap_live|out.heap_live;changed|=heap_live!=old.heap_live;old.heap_live=heap_live;
                    for (a,&b) in old.values.iter_mut().chain(&mut old.memory).chain(&mut old.fields).zip(out.values.iter().chain(&out.memory).chain(&out.fields)){let joined=a.join(b);changed|=joined!=*a;*a=joined;}
                    match (&mut old.pending_aggregate,&out.pending_aggregate){
                        (Some((left_id,left)),Some((right_id,right)))if left_id==right_id&&left.len()==right.len()=>{
                            for (a,&b) in left.iter_mut().zip(right){let joined=a.join(b);changed|=joined!=*a;*a=joined;}
                        }
                        (None,None)=>{},
                        (Some(_),_)=>{old.pending_aggregate=None;changed=true;}
                        (None,Some(_))=>{},
                    }changed
                }
            };
            if changed&&!queued[next]{queued[next]=true;queue.push_back(next);}
        }
    }
    for (block,state) in blocks.iter().zip(incoming){if let Some(mut state)=state{
        for &n in &block.nodes{model.transfer(nodes[n].event,&mut state,true,&mut plan_values,live.get(n).map(Vec::as_slice),&mut work)?;}
    }}
    Ok(())
}

/// Memory-only helpers need checking too: absence of an OwnedBuf local does
/// not make a forged raw pointer or an external store a valid alias contract.
pub(crate) fn needed(f:&SirFunc)->bool {
    if matches!(f.ret_ty,Type::Str|Type::Slice {..}|Type::Ref(_)|Type::OwnedBuf|Type::MappedPages|Type::DmaBuf|Type::DmaInFlight){return true;}
    if f.locals.iter().any(|l|l.qword_count!=0&&!matches!(l.ty,Type::Int(_)|Type::BitInt {..}|Type::Float(_)|Type::F32|Type::Bool|Type::Void|Type::Enum(_)|Type::I64x4|Type::F64x4)){return true;}
    let mut stmts:Vec<_>=f.body.iter().collect();let mut exprs=Vec::new();
    while let Some(s)=stmts.pop(){match s {
        SirStmt::Let {init,..}|SirStmt::Assign {val:init,..}|SirStmt::Expr(init)|SirStmt::FieldAssign {val:init,..}=>exprs.push(init),
        SirStmt::IndexAssign {idx,val,..}=>{exprs.push(idx);exprs.push(val);}
        SirStmt::Return(Some(e))=>exprs.push(e),
        SirStmt::If {cond,then_body,else_body}=>{exprs.push(cond);stmts.extend(then_body);stmts.extend(else_body);}
        SirStmt::While {cond,body}=>{exprs.push(cond);stmts.extend(body);}
        SirStmt::ForRange {start,end,body,..}=>{exprs.push(start);exprs.push(end);stmts.extend(body);}
        SirStmt::Switch {scrut,cases,default_body}=>{exprs.push(scrut);for (_,b) in cases{stmts.extend(b);}stmts.extend(default_body);}
        SirStmt::CfgGraph {blocks,..}=>for b in blocks{stmts.extend(&b.stmts);match &b.term{SirCfgTerm::Branch {cond,..}|SirCfgTerm::Return(Some(cond))=>exprs.push(cond),_=>{}}},
        SirStmt::TailCallSelf {args}=>exprs.extend(args),SirStmt::Prefetch {idx,..}=>exprs.push(idx),
        SirStmt::SimdVecLoop {..}=>return true,
        SirStmt::Return(None)|SirStmt::Break|SirStmt::Continue=>{},
    }}
    while let Some(e)=exprs.pop(){
        if matches!(e,SirExpr::StrId(_)|SirExpr::ArrayLit {..}|SirExpr::ArrayRepeat {..}|SirExpr::StructLit {..}){return true;}
        if let SirExpr::StdCall {func,..}=e {
            use crate::intrinsic_contracts::{ArgKind as A,ResultKind as R};
            let sig=func.signature();
            if matches!(sig.result,R::Ref|R::Owned|R::Dma|R::Flight|R::Device|R::Slice|R::Fat|R::Str)||sig.arguments.iter().any(|a|matches!(a,A::Ref|A::Str|A::Array|A::Owned|A::Slice|A::Device|A::Dma|A::Flight|A::ArrayOrSlice|A::FatPtr|A::Hashable|A::Sized)){return true;}
        }
        exprs.extend(expr_children(e));
    }false
}

struct Block {nodes:Vec<usize>,next:Vec<usize>}
fn basic_blocks(nodes:&[Node<'_>],span:crate::span::Span)->Result<Vec<Block>,Diagnostic>{
    let mut reachable=vec![false;nodes.len()];let mut pending=vec![0];reachable[0]=true;
    while let Some(n)=pending.pop(){vb::charge_node(span)?;for &next in nodes[n].next.as_slice(){if !reachable[next]{reachable[next]=true;pending.push(next);}}}
    let mut indegree=vec![0usize;nodes.len()];
    for (n,node) in nodes.iter().enumerate(){vb::charge_node(span)?;if reachable[n]{for &next in node.next.as_slice(){indegree[next]+=1;}}}
    let mut leaders=vec![false;nodes.len()];leaders[0]=true;
    for (n,node) in nodes.iter().enumerate(){vb::charge_node(span)?;if reachable[n]{
        if indegree[n]!=1{leaders[n]=true;}
        if node.next.as_slice().len()!=1{for &next in node.next.as_slice(){leaders[next]=true;}}
    }}
    let mut owner=vec![usize::MAX;nodes.len()];let mut blocks=Vec::new();
    for start in 0..nodes.len(){if reachable[start]&&leaders[start]{
        let id=blocks.len();let mut sequence=Vec::new();let mut n=start;
        loop {
            vb::charge_node(span)?;
            owner[n]=id;sequence.push(n);
            if nodes[n].next.as_slice().len()!=1||leaders[nodes[n].next.as_slice()[0]]{break;}
            n=nodes[n].next.as_slice()[0];
        }
        blocks.push(Block {nodes:sequence,next:Vec::new()});
    }}
    // start zero is always the first leader, so the entry block is zero.
    for block in &mut blocks{block.next=nodes[*block.nodes.last().unwrap()].next.as_slice().iter().map(|&n|owner[n]).collect();}
    Ok(blocks)
}
