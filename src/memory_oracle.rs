//! Concrete object/byte interpreter, independent of verifier transfer functions
//! and machine ABI classification. This is an execution oracle, NOT a universal
//! proof. Unsupported operations, resource limits and invalid executions are
//! distinct errors; none is reported as an agreeing execution.
use crate::{ast::*,stdlib::StdFn};
use crate::reference_eval::{Observation,Value as CanonValue};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T,OracleError>;
#[derive(Clone,Debug,PartialEq,Eq)]
pub enum OracleError { Unsupported(String), Invalid(String), FuelExhausted, ResourceLimit }
fn invalid(s:&str)->OracleError{OracleError::Invalid(s.into())}
#[derive(Clone,Copy,Debug)]
pub struct Limits {pub steps:usize,pub bytes:usize,pub frames:usize}
impl Default for Limits{fn default()->Self{Self {steps:1_000_000,bytes:8*1024*1024,frames:256}}}
#[derive(Clone,Debug,PartialEq,Eq)]
/// `observations` is the canonical shared stream (reference_eval::Observation):
/// ArrayWrite for direct stores into stack-array locals, HeapWrite for stores
/// into heap buffers with `buffer` = this machine's object id, which follows
/// the same allocation-ordinal sequence as the tree/VM oracles (strings
/// pre-allocated first, then per-frame locals, then AllocBuf/DmaAlloc).
/// The field is additive: existing consumers reading return_code /
/// steps_used / allocations are unaffected.
pub struct Execution {pub return_code:i64,pub steps_used:usize,pub allocations:usize,pub observations:Vec<Observation>}
#[derive(Clone,Debug,PartialEq,Eq)]
struct Pointer {object:usize,generation:u64,offset:usize,extent:usize,writable:bool,element:Option<Type>}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Resource {Buffer,Dma,Flight}
#[derive(Clone,Debug,PartialEq,Eq)]
enum Value {Word(i64),Address(Pointer),View(Pointer,usize),Owner(Pointer,usize,Resource),Output(Pointer,String),Aggregate(Type,Vec<Value>),Void}
impl Value {
    fn word(&self)->Result<i64>{if let Self::Word(n)=self{Ok(*n)}else{Err(invalid("expected scalar word, not an address/capability"))}}
    fn pointer(&self)->Result<&Pointer>{match self{Self::Address(p)|Self::View(p,_)|Self::Owner(p,_,_)|Self::Output(p,_)=>Ok(p),_=>Err(invalid("expected an object capability"))}}
    fn len(&self)->Result<usize>{match self{Self::View(_,n)|Self::Owner(_,n,_)=>Ok(*n),Self::Aggregate(Type::Array(_,n),_)=>Ok(*n),_=>Err(invalid("value has no length"))}}
}
// A tagged complete machine word coexists with raw bytes. Partial stores erase
// every overlapping tag, preventing reconstruction of a pointer from half of
// one capability and half of another (or from a plain numeric coincidence).
struct Object {generation:u64,live:bool,bytes:Vec<Option<u8>>,tags:BTreeMap<usize,Value>,heap:bool}
struct Frame {slots:Vec<Pointer>}
enum Flow {Next,Return(Value),Break,Continue,Tail(Vec<Value>)}
struct Machine<'a>{p:&'a CompiledProgram,objects:Vec<Object>,steps:usize,limits:Limits,used_bytes:usize,depth:usize,allocations:usize,strings:Vec<Pointer>,observations:Vec<Observation>}

/// Execute `main` without consulting verify_program, descriptors, byte masks,
/// effect summaries, physical ABI classifiers or the legacy trust interpreter.
/// Arguments are scalar words; aggregate/view call boundaries inside the
/// program are serialized according to their declared logical storage schema.
pub fn execute(p:&CompiledProgram,args:&[i64],limits:Limits)->Result<Execution>{
    let mut m=Machine {p,objects:Vec::new(),steps:limits.steps,limits,used_bytes:0,depth:0,allocations:0,strings:Vec::new(),observations:Vec::new()};
    for text in &p.strings{
        let mut ptr=m.allocate(text.len(),false,false)?;
        for (i,b) in text.bytes().enumerate(){m.objects[ptr.object].bytes[i]=Some(b);}
        ptr.writable=false;ptr.element=Some(Type::BitInt {signed:false,bits:8});m.strings.push(ptr);
    }
    let value=m.call("main",args.iter().copied().map(Value::Word).collect())?;
    if m.objects.iter().any(|o|o.heap&&o.live){return Err(invalid("live heap allocation at program exit"));}
    Ok(Execution {return_code:if value==Value::Void{0}else{value.word()?},steps_used:limits.steps-m.steps,allocations:m.allocations,observations:m.observations})
}
impl Machine<'_>{
    fn tick(&mut self)->Result<()>{self.steps=self.steps.checked_sub(1).ok_or(OracleError::FuelExhausted)?;Ok(())}
    fn width(&self,t:&Type)->Result<usize>{self.width_at(t,0)}
    fn width_at(&self,t:&Type,depth:usize)->Result<usize>{if depth>=128{return Err(OracleError::ResourceLimit);}Ok(match t{
        Type::Void=>0,Type::BitInt {bits,..} if (1..=64).contains(bits)=>{let n=usize::from(*bits);if n<=8{1}else if n<=16{2}else if n<=32{4}else{8}},
        Type::F32=>4,Type::Slice {..}|Type::Ref(_)|Type::Str=>16,
        Type::Array(elem,n)=>self.width_at(elem,depth+1)?.checked_mul(*n).ok_or(OracleError::ResourceLimit)?,
        Type::Struct(name)=>self.schema(name)?.len().checked_mul(8).ok_or(OracleError::ResourceLimit)?,
        Type::Int(_)|Type::Bool|Type::Float(_)|Type::Enum(_)|Type::OwnedBuf|Type::DmaBuf|Type::DmaInFlight|Type::DeviceCap(_)|Type::AbiWord {..}|Type::Sret(_)=>8,
        _=>return Err(OracleError::Unsupported(format!("storage type {t:?}"))),
    })}
    fn schema(&self,name:&str)->Result<&[(String,Type)]>{self.p.structs.iter().find(|s|s.name==name).map(|s|s.fields.as_slice()).ok_or_else(||invalid("unknown nominal schema"))}
    fn allocate(&mut self,n:usize,heap:bool,zero:bool)->Result<Pointer>{
        self.tick()?;self.used_bytes=self.used_bytes.checked_add(n).ok_or(OracleError::ResourceLimit)?;
        if self.used_bytes>self.limits.bytes||self.objects.len()>=self.limits.steps{return Err(OracleError::ResourceLimit);}
        let id=self.objects.len();self.objects.push(Object {generation:1,live:true,bytes:vec![if zero{Some(0)}else{None};n],tags:BTreeMap::new(),heap});
        if heap{self.allocations+=1;}Ok(Pointer {object:id,generation:1,offset:0,extent:n,writable:true,element:None})
    }
    fn access(&self,p:&Pointer,n:usize,write:bool)->Result<&Object>{
        let o=self.objects.get(p.object).ok_or_else(||invalid("unknown physical object"))?;
        if !o.live||o.generation!=p.generation{return Err(invalid("retired object generation"));}
        if write&&!p.writable{return Err(invalid("write through immutable capability"));}
        if n>p.extent||p.offset.checked_add(n).is_none_or(|end|end>o.bytes.len()){return Err(invalid("access exceeds object/view extent"));}Ok(o)
    }
    fn offset(&self,p:&Pointer,delta:usize)->Result<Pointer>{
        if delta>p.extent{return Err(invalid("pointer offset exceeds accessible extent"));}
        let mut p=p.clone();p.offset=p.offset.checked_add(delta).ok_or_else(||invalid("pointer offset overflow"))?;p.extent-=delta;Ok(p)
    }
    fn raw_read(&mut self,p:&Pointer,n:usize,signed_bits:Option<u8>)->Result<Value>{
        self.tick()?;let o=self.access(p,n,false)?;
        if n==0||n>8{return Err(invalid("invalid scalar access width"));}
        if o.bytes[p.offset..p.offset+n].iter().any(Option::is_none){return Err(invalid("read of uninitialized object bytes"));}
        if n==8{if let Some(v)=o.tags.get(&p.offset){return Ok(v.clone());}}
        // A load overlapping an address fragment is not an ordinary integer.
        if o.tags.range(..p.offset+n).any(|(start,v)|*start+8>p.offset&&!matches!(v,Value::Word(_))){return Err(invalid("partial load of a capability"));}
        let mut bytes=[0u8;8];for (dst,src) in bytes.iter_mut().zip(&o.bytes[p.offset..p.offset+n]){*dst=src.unwrap();}
        let mut value=u64::from_le_bytes(bytes);
        if let Some(bits)=signed_bits{if bits==0||bits>64{return Err(invalid("invalid signed encoding"));}if bits<64{value=(((value<<(64-bits)) as i64)>>(64-bits)) as u64;}}
        Ok(Value::Word(value as i64))
    }
    fn raw_write(&mut self,p:&Pointer,n:usize,value:Value)->Result<()>{
        self.tick()?;self.access(p,n,true)?;
        if n==0||n>8{return Err(invalid("invalid scalar store width"));}
        if n!=8&&!matches!(value,Value::Word(_)){return Err(invalid("capability cannot be stored in a partial word"));}
        let bits=match &value{Value::Word(n)=>*n as u64,_=>0};
        let o=&mut self.objects[p.object];o.tags.retain(|start,_|*start+8<=p.offset||*start>=p.offset+n);
        for (dst,b) in o.bytes[p.offset..p.offset+n].iter_mut().zip(bits.to_le_bytes()){*dst=Some(b);}
        if n==8&&!matches!(value,Value::Word(_)){o.tags.insert(p.offset,value);}Ok(())
    }
    fn read(&mut self,p:&Pointer,t:&Type)->Result<Value>{
        match t{
            Type::Struct(name)=>{let fields=self.schema(name)?.to_vec();let mut values=Vec::new();for (i,(_,ty)) in fields.iter().enumerate(){let at=self.offset(p,i*8)?;values.push(self.read_lane(&at,ty)?);}Ok(Value::Aggregate(t.clone(),values))},
            Type::Array(elem,n)=>{let width=self.width(elem)?;let mut values=Vec::new();for i in 0..*n{let at=self.offset(p,i*width)?;values.push(self.read(&at,elem)?);}Ok(Value::Aggregate(t.clone(),values))},
            Type::Str|Type::Slice {..}|Type::Ref(_)=>{
                let ptr=self.raw_read(p,8,None)?;let at=self.offset(p,8)?;let n=self.raw_read(&at,8,None)?.word()?;
                self.view(ptr,n,t)
            },
            _=>{let n=self.width(t)?;let value=self.raw_read(p,n,match t{Type::BitInt {signed:true,bits}=>Some(*bits),_=>None})?;
                if matches!(t,Type::F32){let bits=value.word()? as u32;Ok(Value::Word((f32::from_bits(bits) as f64).to_bits() as i64))}else{self.check(value,t)}},
        }
    }
    // Struct scalar fields occupy a complete physical lane even for f32/u8;
    // packed array elements use their element width instead.
    fn read_lane(&mut self,p:&Pointer,t:&Type)->Result<Value>{let value=self.raw_read(p,8,None)?;self.check(value,t)}
    fn same_storage(a:&Type,b:&Type)->bool{match(a,b){
        (Type::Int(_),Type::Int(_))|(Type::Float(_),Type::Float(_))=>true,
        (Type::Array(a,n),Type::Array(b,m))=>n==m&&Self::same_storage(a,b),
        _=>a==b,
    }}
    fn check(&self,value:Value,t:&Type)->Result<Value>{
        let valid=match (t,&value){
            (Type::Void,Value::Void)=>true,
            (Type::Struct(a),Value::Aggregate(Type::Struct(b),_))=>a==b,
            (Type::Array(a,n),Value::Aggregate(Type::Array(b,m),_))=>Self::same_storage(a,b)&&n==m,
            (Type::Sret(a),Value::Output(_,b))=>a==b,
            (Type::OwnedBuf,Value::Owner(_,_,Resource::Buffer))|(Type::DmaBuf,Value::Owner(_,_,Resource::Dma))|(Type::DmaInFlight,Value::Owner(_,_,Resource::Flight))=>true,
            (Type::Str|Type::Slice {..}|Type::Ref(_),Value::View(..))=>true,
            (Type::AbiWord {lane:0,..},Value::Address(_)|Value::Word(0))=>true,
            (Type::AbiWord {lane:1,..},Value::Word(_))=>true,
            (Type::Int(_)|Type::BitInt {..}|Type::Enum(_),Value::Word(_)|Value::Address(_))=>true,
            (Type::Bool,Value::Word(n))=>*n==0||*n==1,
            (Type::Float(_)|Type::F32,Value::Word(_))=>true,
            _=>false,
        };if valid{Ok(value)}else{Err(OracleError::Invalid(format!("value {value:?} disagrees with declared storage schema {t:?}")))}
    }
    /// Canonical observable value for the shared observation stream: scalar
    /// words projected by declared storage type (width-truncated, sign-
    /// extended for signed bitints), arrays recursively. Stores the
    /// tree/VM oracles do not model (capabilities, structs) yield None —
    /// no observation is fabricated for them.
    fn canon(&self,v:&Value,t:&Type)->Option<CanonValue>{
        match (t,v){
            (Type::Int(_),Value::Word(w))=>Some(CanonValue::Int(*w)),
            (Type::BitInt {signed,bits},Value::Word(w))=>{
                let width=self.width(t).ok()?;
                let mask=if width>=8{u64::MAX}else{(1u64<<(width*8))-1};
                let mut x=(*w as u64)&mask;
                if *signed&&*bits>=1&&*bits<64{x=((x<<(64-bits)) as i64>>(64-bits)) as u64;}
                Some(CanonValue::Int(x as i64))
            },
            (Type::Bool,Value::Word(w))=>Some(CanonValue::Bool(*w!=0)),
            (Type::Float(_),Value::Word(w))=>Some(CanonValue::FloatBits(*w as u64)),
            (Type::F32,Value::Word(w))=>Some(CanonValue::FloatBits((f32::from_bits(*w as u32) as f64).to_bits())),
            (Type::Array(elem,_),Value::Aggregate(_,vals))=>vals.iter().map(|x|self.canon(x,elem)).collect::<Option<Vec<_>>>().map(CanonValue::Array),
            _=>None,
        }
    }
    fn view(&self,ptr:Value,n:i64,t:&Type)->Result<Value>{
        let n=usize::try_from(n).map_err(|_|invalid("negative view length"))?;
        let width=match t{Type::Str=>1,Type::Ref(_)=>8,Type::Slice {elem,..}=>self.width(elem)?,_=>1};
        let bytes=n.checked_mul(width).ok_or_else(||invalid("view extent overflow"))?;
        let mut p=match ptr{Value::Address(p)=>p,Value::Word(0) if n==0=>return Ok(Value::View(Pointer {object:usize::MAX,generation:0,offset:0,extent:0,writable:false,element:None},0)),_=>return Err(invalid("forged view pointer"))};
        let element=match t{Type::Str=>Type::BitInt {signed:false,bits:8},Type::Ref(elem)|Type::Slice {elem,..}=>(**elem).clone(),_=>return Err(invalid("invalid view type"))};
        if p.element.as_ref().is_some_and(|old|!Self::same_storage(old,&element)){return Err(invalid("view encoding disagrees with storage schema"));}
        if matches!(t,Type::Slice {mutable:true,..})&&!p.writable{return Err(invalid("immutable capability cannot become a mutable view"));}
        p.element=Some(element);
        if bytes>p.extent{return Err(invalid("repack expands accessible extent"));}
        if matches!(t,Type::Ref(_))&&n!=1{return Err(invalid("reference must contain exactly one scalar"));}
        if matches!(t,Type::Str|Type::Ref(_)|Type::Slice {mutable:false,..}){p.writable=false;}
        p.extent=bytes;Ok(Value::View(p,n))
    }
    fn transfer(&mut self,value:Value)->Result<Value>{
        if let Value::Owner(mut p,n,kind)=value{
            self.access(&p,0,true)?;
            let o=&mut self.objects[p.object];o.generation=o.generation.checked_add(1).ok_or(OracleError::ResourceLimit)?;p.generation=o.generation;
            Ok(Value::Owner(p,n,kind))
        }else{Ok(value)}
    }
    fn write(&mut self,p:&Pointer,t:&Type,value:Value)->Result<()>{
        let value=self.check(value,t)?;
        match (t,value){
            (Type::Struct(name),Value::Aggregate(_,values))=>{let fields=self.schema(name)?.to_vec();if fields.len()!=values.len(){return Err(invalid("struct field count mismatch"));}for (i,((_,ty),v)) in fields.iter().zip(values).enumerate(){let at=self.offset(p,i*8)?;let v=self.check(v,ty)?;let v=self.transfer(v)?;self.raw_write(&at,8,v)?;}Ok(())},
            (Type::Array(elem,n),Value::Aggregate(_,values))=>{if *n!=values.len(){return Err(invalid("array element count mismatch"));}let width=self.width(elem)?;for (i,v) in values.into_iter().enumerate(){let at=self.offset(p,i*width)?;self.write(&at,elem,v)?;}Ok(())},
            (Type::Str|Type::Slice {..}|Type::Ref(_),Value::View(ptr,n))=>{
                let value=self.view(Value::Address(ptr),n as i64,t)?;let Value::View(ptr,n)=value else{unreachable!()};
                self.raw_write(p,8,Value::Address(ptr))?;let at=self.offset(p,8)?;self.raw_write(&at,8,Value::Word(n as i64))
            },
            (Type::F32,Value::Word(bits))=>self.raw_write(p,4,Value::Word((f64::from_bits(bits as u64) as f32).to_bits() as i64)),
            (_,v)=>{let n=self.width(t)?;let v=self.transfer(v)?;self.raw_write(p,n,v)},
        }
    }
    fn slot<'a>(&self,frame:&'a Frame,slot:usize)->Result<&'a Pointer>{frame.slots.get(slot).ok_or_else(||invalid("invalid local slot"))}
    fn local_type<'a>(&self,f:&'a SirFunc,slot:usize)->Result<&'a Type>{f.locals.get(slot).map(|l|&l.ty).ok_or_else(||invalid("missing local type"))}
    fn local(&mut self,f:&SirFunc,frame:&Frame,slot:usize)->Result<Value>{let ptr=self.slot(frame,slot)?.clone();self.read(&ptr,self.local_type(f,slot)?)}
    fn bind(&mut self,f:&SirFunc,frame:&Frame,slot:usize,value:Value)->Result<()>{let ptr=self.slot(frame,slot)?.clone();self.write(&ptr,self.local_type(f,slot)?,value)}
    fn call(&mut self,name:&str,mut args:Vec<Value>)->Result<Value>{
        self.tick()?;if self.depth>=self.limits.frames.min(128){return Err(OracleError::ResourceLimit);}
        let f=self.p.funcs.iter().find(|f|f.name==name).ok_or_else(||invalid("unknown callee"))?;
        self.width(&f.ret_ty)?;
        if f.params.len()!=args.len(){return Err(invalid("call arity mismatch"));}
        self.depth+=1;
        let result=(||{loop{
            self.tick()?;let mut frame=Frame {slots:Vec::new()};
            for l in &f.locals{let width=self.width(&l.ty)?;if l.qword_count!=0&&l.qword_count.checked_mul(8).is_none_or(|n|n<width){return Err(invalid("undersized local backing"));}frame.slots.push(self.allocate(width,false,false)?);}
            for (v,(_,ty,slot)) in args.into_iter().zip(&f.params){if self.local_type(f,*slot)?!=ty{return Err(invalid("parameter/local schema mismatch"));}self.bind(f,&frame,*slot,v)?;}
            let flow=self.body(f,&frame,&f.body,0);
            // Every returned frame address becomes dead, even if nested in a
            // scalar lane/aggregate. Object tags preserve identity through copies.
            for ptr in &frame.slots{let o=&mut self.objects[ptr.object];o.live=false;o.generation+=1;}
            match flow?{
                Flow::Return(v)=>return self.check(v,&f.ret_ty),
                Flow::Next if f.ret_ty==Type::Void=>return Ok(Value::Void),
                Flow::Tail(values)=>args=values,
                _=>return Err(invalid("function fell through or leaked loop control")),
            }
        }})();self.depth-=1;result
    }
    // S24-eval slice 1 (audit finding 5 / bounds table): Div/Rem are
    // trapping ops in every evaluator -- divisor 0 and MIN_I64/-1 are
    // Invalid errors (never fabricated values); SafeDiv is total and
    // yields 0 on both edges.
    fn binary(&self,op:BinOp,a:Value,b:Value)->Result<Value>{
        if op==BinOp::Add{if let (Value::Address(p),Value::Word(n))=(&a,&b){let n=usize::try_from(*n).map_err(|_|invalid("negative pointer offset"))?;return Ok(Value::Address(self.offset(p,n)?));}}
        let a=a.word()?;let b=b.word()?;Ok(Value::Word(match op{
            BinOp::Add=>a.wrapping_add(b),BinOp::Sub=>a.wrapping_sub(b),BinOp::Mul=>a.wrapping_mul(b),
            BinOp::Div|BinOp::SafeDiv=>if b==0||(a==i64::MIN&&b==-1){if op==BinOp::SafeDiv{0}else{return Err(invalid(if b==0{"division by zero"}else{"division overflow"}));}}else{a.wrapping_div(b)},
            BinOp::Rem=>if b==0{return Err(invalid("remainder by zero"));}else if a==i64::MIN&&b==-1{return Err(invalid("remainder overflow"));}else{a.wrapping_rem(b)},
            BinOp::BitAnd=>a&b,BinOp::BitOr=>a|b,BinOp::BitXor=>a^b,BinOp::Shl=>a.wrapping_shl(b as u32),BinOp::Shr=>a.wrapping_shr(b as u32),
            BinOp::Eq=>i64::from(a==b),BinOp::Ne=>i64::from(a!=b),BinOp::Lt=>i64::from(a<b),BinOp::Le=>i64::from(a<=b),BinOp::Gt=>i64::from(a>b),BinOp::Ge=>i64::from(a>=b),BinOp::And=>i64::from(a!=0&&b!=0),BinOp::Or=>i64::from(a!=0||b!=0),
        }))
    }
    fn expr(&mut self,f:&SirFunc,frame:&Frame,e:&SirExpr,depth:usize)->Result<Value>{
        self.tick()?;if depth>=256{return Err(OracleError::ResourceLimit);}
        use SirExpr::*;let d=depth+1;
        match e{
            Int(n)=>Ok(Value::Word(*n)),FloatBits(n)=>Ok(Value::Word(*n as i64)),Bool(b)=>Ok(Value::Word(i64::from(*b))),
            StrId(i)=>{let p=self.strings.get(*i).ok_or_else(||invalid("invalid string id"))?.clone();let n=p.extent;Ok(Value::View(p,n))},
            Var(slot)=>self.local(f,frame,*slot),
            Binary {op,lhs,rhs,..}=>{let a=self.expr(f,frame,lhs,d)?;if (*op==BinOp::And&&a.word()?==0)||(*op==BinOp::Or&&a.word()?!=0){return Ok(Value::Word(i64::from(*op==BinOp::Or)));}let b=self.expr(f,frame,rhs,d)?;self.binary(*op,a,b)},
            Unary {op,expr}=>{let a=self.expr(f,frame,expr,d)?.word()?;Ok(Value::Word(match op{UnaryOp::Neg=>a.wrapping_neg(),UnaryOp::Not=>i64::from(a==0),UnaryOp::BitNot=>!a}))},
            Select {cond,then_val,else_val}=>{let b=self.expr(f,frame,cond,d)?.word()?!=0;self.expr(f,frame,if b{then_val}else{else_val},d)},
            ArrayLit {slot,elems}|StructLit {slot,fields:elems}=>{let mut values=Vec::new();for e in elems{values.push(self.expr(f,frame,e,d)?);}let value=Value::Aggregate(self.local_type(f,*slot)?.clone(),values);self.bind(f,frame,*slot,value.clone())?;Ok(value)},
            ArrayRepeat {slot,val,len}=>{let value=self.expr(f,frame,val,d)?;let value=Value::Aggregate(self.local_type(f,*slot)?.clone(),vec![value;*len]);self.bind(f,frame,*slot,value.clone())?;Ok(value)},
            Index {base_slot,idx,elem_size}=>{let index=self.expr(f,frame,idx,d)?.word()?;let Type::Array(elem,n)=self.local_type(f,*base_slot)? else{return Err(invalid("index of non-array"));};if *elem_size!=self.width(elem)?{return Err(invalid("index stride mismatch"));}if index<0||index as usize>=*n{return Err(invalid("direct array index out of bounds"));}let at=self.offset(self.slot(frame,*base_slot)?,index as usize*elem_size)?;self.read(&at,elem)},
            SafeGetOr {base_slot,len,idx,fallback}=>{let index=self.expr(f,frame,idx,d)?.word()?;let Type::Array(elem,n)=self.local_type(f,*base_slot)? else{return Err(invalid("fallback read of non-array"));};if n!=len{return Err(invalid("fallback array extent mismatch"));}if index<0||index as usize>=*n{return self.expr(f,frame,fallback,d);}let at=self.offset(self.slot(frame,*base_slot)?,index as usize*self.width(elem)?)?;self.read(&at,elem)},
            FieldLoad {base_slot,offset_slots}=>{let Type::Struct(name)=self.local_type(f,*base_slot)? else{return Err(invalid("field load of non-struct"));};let ty=self.schema(name)?.get(*offset_slots).ok_or_else(||invalid("field outside schema"))?.1.clone();let at=self.offset(self.slot(frame,*base_slot)?,offset_slots*8)?;self.read_lane(&at,&ty)},
            Call {func_name,args}=>{let mut values=Vec::new();for e in args{values.push(self.expr(f,frame,e,d)?);}self.call(func_name,values)},
            StdCall {func,args}=>self.intrinsic(f,frame,*func,args,d),
            Lea {base,index,scale,disp}=>{let a=if let Some(base)=base{self.expr(f,frame,base,d)?}else{Value::Word(0)};let i=self.expr(f,frame,index,d)?.word()?;self.binary(BinOp::Add,a,Value::Word(i.wrapping_mul(*scale as i64).wrapping_add(*disp as i64)))},
            Popcnt(a)|Tzcnt(a)|Lzcnt(a)|Bswap(a)|Abs(a)|Blsr(a)|Blsi(a)=>{let n=self.expr(f,frame,a,d)?.word()?;Ok(Value::Word(match e{Popcnt(_)=>n.count_ones() as i64,Tzcnt(_)=>n.trailing_zeros() as i64,Lzcnt(_)=>n.leading_zeros() as i64,Bswap(_)=>n.swap_bytes(),Abs(_)=>n.wrapping_abs(),Blsr(_)=>n&n.wrapping_sub(1),_=>n&n.wrapping_neg()}))},
            Min(a,b)|Max(a,b)|AndNot(a,b)|Rotl(a,b)|Rotr(a,b)=>{let a=self.expr(f,frame,a,d)?.word()?;let b=self.expr(f,frame,b,d)?.word()?;Ok(Value::Word(match e{Min(..)=>a.min(b),Max(..)=>a.max(b),AndNot(..)=>!a&b,Rotl(..)=>a.rotate_left(b as u32),_=>a.rotate_right(b as u32)}))},
            Clamp(a,b,c)=>{let a=self.expr(f,frame,a,d)?.word()?;let b=self.expr(f,frame,b,d)?.word()?;let c=self.expr(f,frame,c,d)?.word()?;Ok(Value::Word(a.max(b).min(c)))},
            FloatBin {op,lhs,rhs,..}=>{let a=f64::from_bits(self.expr(f,frame,lhs,d)?.word()? as u64);let b=f64::from_bits(self.expr(f,frame,rhs,d)?.word()? as u64);let n=match op{BinOp::Add=>a+b,BinOp::Sub=>a-b,BinOp::Mul=>a*b,BinOp::Div=>a/b,_=>return Err(OracleError::Unsupported("float operator".into()))};Ok(Value::Word(n.to_bits() as i64))},
            _=>Err(OracleError::Unsupported(format!("expression {e:?}"))),
        }
    }
    fn intrinsic(&mut self,f:&SirFunc,frame:&Frame,func:StdFn,args:&[SirExpr],depth:usize)->Result<Value>{
        use StdFn::*;
        // Address operands are places, not reads of uninitialized objects.
        if matches!(func,SretBorrow|SharedBorrow|SliceFromArray){
            let slot=match args.first(){Some(SirExpr::Var(s))=>*s,Some(SirExpr::ArrayLit {slot,..}|SirExpr::ArrayRepeat {slot,..}) if func==SliceFromArray=>{self.expr(f,frame,&args[0],depth)?;*slot},_=>return Err(invalid("borrow requires stable backing place"))};
            let mut p=self.slot(frame,slot)?.clone();let t=self.local_type(f,slot)?;
            return match func{
                SretBorrow=>{let Type::Struct(name)=t else{return Err(invalid("nominal borrow requires struct"));};Ok(Value::Output(p,name.clone()))},
                SharedBorrow=>{p.writable=false;p.element=Some(t.clone());Ok(Value::View(p,1))},
                _=>{let Type::Array(elem,n)=t else{return Err(invalid("array borrow requires array"));};let count=self.expr(f,frame,args.get(1).ok_or_else(||invalid("missing array count"))?,depth)?.word()?;if count<0||count as usize>*n{return Err(invalid("array view length exceeds capacity"));}p.extent=count as usize*self.width(elem)?;p.element=Some((**elem).clone());Ok(Value::View(p,count as usize))},
            };
        }
        if func==BufRead{
            if args.len()!=3{return Err(invalid("buf_read arity"));}let b=self.expr(f,frame,&args[0],depth)?;let index=self.expr(f,frame,&args[1],depth)?.word()?;
            let Value::Owner(p,n,Resource::Buffer)=b else{return Err(invalid("buf_read requires owner"));};self.access(&p,0,false)?;
            if index<0||index as usize>=n{return self.expr(f,frame,&args[2],depth);}
            let at=self.offset(&p,index as usize*8)?;return self.raw_read(&at,8,None);
        }
        if matches!(func,DivOr|ModOr){
            // Total with lazy fallback (evaluator slice 2, audit finding
            // 5): evaluate a, then b; the fallback executes only on
            // b==0 or MIN_I64/-1 and is never evaluated on a valid
            // divisor. Must precede the generic eager argument vector.
            if args.len()!=3{return Err(invalid("div_or/mod_or arity"));}
            let a=self.expr(f,frame,&args[0],depth)?.word()?;
            let b=self.expr(f,frame,&args[1],depth)?.word()?;
            if b==0||(a==i64::MIN&&b==-1){return self.expr(f,frame,&args[2],depth);}
            return Ok(Value::Word(if matches!(func,DivOr){a.wrapping_div(b)}else{a.wrapping_rem(b)}));
        }
        let mut a=Vec::new();for e in args{a.push(self.expr(f,frame,e,depth)?);}
        let get=|i:usize|a.get(i).cloned().ok_or_else(||invalid("intrinsic arity"));
        match func{
            BlackBox|FloatToBits|BitsToFloat=>get(0),
            BytesAsStr=>{
                let Value::View(p,n)=get(0)? else{return Err(invalid("bytes_as_str requires byte view"));};
                if p.element!=Some(Type::BitInt {signed:false,bits:8}){return Err(invalid("bytes_as_str requires nominal u8 storage"));}
                for i in 0..n {self.tick()?;self.raw_read(&self.offset(&p,i)?,1,None)?;}
                self.view(Value::Address(p),n as i64,&Type::Str)
            },
            StrByteAt=>{let Value::View(p,n)=get(0)? else{return Err(invalid("str_byte_at requires view"));};let index=get(1)?.word()?;if index<0||index as usize>=n {Ok(Value::Word(-1))}else{self.raw_read(&self.offset(&p,index as usize)?,1,None)}},
            AllocBuf|DmaAlloc=>{let n=get(0)?.word()?;let n=usize::try_from(n).map_err(|_|invalid("negative allocation size"))?;let bytes=n.checked_mul(8).ok_or(OracleError::ResourceLimit)?;let p=self.allocate(bytes,true,true)?;Ok(Value::Owner(p,n,if func==AllocBuf{Resource::Buffer}else{Resource::Dma}))},
            FreeBuf|DmaFree=>{let v=get(0)?;let Value::Owner(p,_,kind)=v else{return Err(invalid("free requires owner"));};if kind!=if func==FreeBuf{Resource::Buffer}else{Resource::Dma}{return Err(invalid("free resource kind mismatch"));}self.access(&p,0,true)?;let o=&mut self.objects[p.object];if !o.heap||p.offset!=0{return Err(invalid("free requires whole heap allocation"));}o.live=false;o.generation+=1;Ok(Value::Void)},
            BufLen|Len|SliceLen|StrLen|FatPtrRawLen=>{let v=get(0)?;if let Value::Owner(p,_,_) = &v{self.access(p,0,false)?;}Ok(Value::Word(v.len()? as i64))},
            FatPtrRawPtr=>Ok(Value::Address(get(0)?.pointer()?.clone())),
            FatPtrMake=>{let n=usize::try_from(get(1)?.word()?).map_err(|_|invalid("negative packed length"))?;match get(0)?{
                Value::Address(p) if n<=p.extent=>Ok(Value::View(p,n)),
                Value::Word(0) if n==0=>Ok(Value::View(Pointer {object:usize::MAX,generation:0,offset:0,extent:0,writable:false,element:None},0)),
                _=>Err(invalid("packed length/pointer lacks accessible extent")),
            }},
            SliceFromBuf=>{let v=get(0)?;let Value::Owner(mut p,n,Resource::Buffer)=v else{return Err(invalid("buffer borrow requires owner"));};self.access(&p,0,false)?;let count=get(1)?.word()?;if count<0||count as usize>n{return Err(invalid("buffer view exceeds allocation"));}p.extent=count as usize*8;Ok(Value::View(p,count as usize))},
            MulHi64=>{let a=get(0)?.word()?;let b=get(1)?.word()?;Ok(Value::Word(((a as i128*b as i128)>>64) as i64))},
            UMulHi64=>{let a=get(0)?.word()?;let b=get(1)?.word()?;Ok(Value::Word((((a as u64 as u128)*(b as u64 as u128))>>64) as u64 as i64))},
            // R2/D-R2-ARITH-2: wrapping/saturating i64 scalar forms (the
            // @wrap_*/@overflow_*/@sat_* runtime lowering); was
            // Unsupported("intrinsic ...") on every runtime shape.
            WrappingAdd=>{let a=get(0)?.word()?;let b=get(1)?.word()?;Ok(Value::Word(a.wrapping_add(b)))},
            WrappingMul=>{let a=get(0)?.word()?;let b=get(1)?.word()?;Ok(Value::Word(a.wrapping_mul(b)))},
            SaturatingAdd=>{let a=get(0)?.word()?;let b=get(1)?.word()?;Ok(Value::Word(a.saturating_add(b)))},
            SaturatingSub=>{let a=get(0)?.word()?;let b=get(1)?.word()?;Ok(Value::Word(a.saturating_sub(b)))},
            SliceSubslice {elem_size}=>{let v=get(0)?;let Value::View(p,n)=v else{return Err(invalid("subslice requires view"));};let start=get(1)?.word()?;let end=get(2)?.word()?;if start<0||end<start||end as usize>n{return Err(invalid("subslice bounds"));}let mut p=self.offset(&p,start as usize*usize::from(elem_size))?;p.extent=(end-start) as usize*usize::from(elem_size);self.access(&p,p.extent,false)?;Ok(Value::View(p,(end-start) as usize))},
            BufWrite=>{let v=get(0)?;let Value::Owner(p,n,Resource::Buffer)=v else{return Err(invalid("buffer store requires owner"));};self.access(&p,0,true)?;let index=get(1)?.word()?;if index>=0&&(index as usize)<n{let at=self.offset(&p,index as usize*8)?;let value=get(2)?;let canon=match &value{Value::Word(w)=>Some(CanonValue::Int(*w)),_=>None};self.raw_write(&at,8,value)?;if let Some(value)=canon{self.observations.push(Observation::HeapWrite {buffer:p.object as u64,offset:index as usize*8,value});}}Ok(Value::Void)},
            SliceGet {elem_size,signed,bits,is_f32}=>{let v=get(0)?;let Value::View(p,n)=v else{return Err(invalid("slice read requires view"));};let i=get(1)?.word()?;if i<0||i as usize>=n{return Err(invalid("slice read out of bounds"));}let at=self.offset(&p,i as usize*usize::from(elem_size))?;let value=self.raw_read(&at,usize::from(elem_size),signed.then_some(bits))?;if is_f32{Ok(Value::Word((f32::from_bits(value.word()? as u32) as f64).to_bits() as i64))}else{Ok(value)}},
            SliceSet {elem_size,is_f32}=>{let v=get(0)?;let Value::View(p,n)=v else{return Err(invalid("slice store requires view"));};let i=get(1)?.word()?;if i<0||i as usize>=n{return Err(invalid("slice store out of bounds"));}let at=self.offset(&p,i as usize*usize::from(elem_size))?;let value=get(2)?;let value=if is_f32{Value::Word((f64::from_bits(value.word()? as u64) as f32).to_bits() as i64)}else{value};let canon=match &value{Value::Word(w)=>{let mask=if elem_size>=8{u64::MAX}else{(1u64<<(8*usize::from(elem_size)))-1};Some(CanonValue::Int(((*w as u64)&mask) as i64))},_=>None};self.raw_write(&at,usize::from(elem_size),value)?;if let Some(value)=canon{self.observations.push(Observation::HeapWrite {buffer:p.object as u64,offset:at.offset,value});}Ok(Value::Void)},
            SharedRead {..}=>{let v=get(0)?;let Value::View(p,1)=v else{return Err(invalid("shared read requires complete referent"));};self.raw_read(&p,8,None)},
            SretStore {field}=>{let target=get(0)?;let Value::Output(p,name)=target else{return Err(invalid("SRET store requires nominal capability"));};let ty=self.schema(&name)?.get(field).ok_or_else(||invalid("SRET field outside schema"))?.1.clone();let value=self.check(get(1)?,&ty)?;let at=self.offset(&p,field*8)?;self.raw_write(&at,8,value)?;Ok(Value::Void)},
            DmaSubmit|DmaComplete=>{let Value::Owner(p,n,kind)=get(0)? else{return Err(invalid("DMA transition requires owner"));};let (from,to)=if func==DmaSubmit{(Resource::Dma,Resource::Flight)}else{(Resource::Flight,Resource::Dma)};if kind!=from{return Err(invalid("DMA state mismatch"));}self.transfer(Value::Owner(p,n,to))},
            Assert=>{if get(0)?.word()?==0{return Err(invalid("assertion failed"));}Ok(Value::Void)},
            AssertEq|AssertNe=>{if (get(0)?==get(1)?)!=(func==AssertEq){return Err(invalid("equality assertion failed"));}Ok(Value::Void)},
            IntToFloat=>Ok(Value::Word((get(0)?.word()? as f64).to_bits() as i64)),
            FloatToInt=>{let n=f64::from_bits(get(0)?.word()? as u64);Ok(Value::Word(n as i64))},
            _=>Err(OracleError::Unsupported(format!("intrinsic {func:?}"))),
        }
    }
    fn body(&mut self,f:&SirFunc,frame:&Frame,body:&[SirStmt],depth:usize)->Result<Flow>{
        // R1/C2: statement-nesting guard (mirrors expr depth
        // 256). Was: unbounded recursion -- a 100k-deep nested
        // If aborted the host process instead of erroring.
        if depth>=256{return Err(OracleError::ResourceLimit);}
        for s in body{self.tick()?;let flow=match s{
            SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>{let value=self.expr(f,frame,init,0)?;self.bind(f,frame,*slot,value)?;Flow::Next},
            SirStmt::IndexAssign {base_slot,idx,val}=>{let index=self.expr(f,frame,idx,0)?.word()?;let Type::Array(elem,n)=self.local_type(f,*base_slot)? else{return Err(invalid("index store of non-array"));};if index<0||index as usize>=*n{return Err(invalid("direct array store out of bounds"));}let at=self.offset(self.slot(frame,*base_slot)?,index as usize*self.width(elem)?)?;let v=self.expr(f,frame,val,0)?;let canon=self.canon(&v,elem);self.write(&at,elem,v)?;if let Some(value)=canon{self.observations.push(Observation::ArrayWrite {slot:*base_slot,index,value});}Flow::Next},
            SirStmt::FieldAssign {base_slot,offset_slots,val}=>{let Type::Struct(name)=self.local_type(f,*base_slot)? else{return Err(invalid("field store of non-struct"));};let ty=self.schema(name)?.get(*offset_slots).ok_or_else(||invalid("field outside schema"))?.1.clone();let at=self.offset(self.slot(frame,*base_slot)?,offset_slots*8)?;let v=self.expr(f,frame,val,0)?;let v=self.check(v,&ty)?;self.raw_write(&at,8,v)?;Flow::Next},
            SirStmt::Expr(e)=>{self.expr(f,frame,e,0)?;Flow::Next},
            SirStmt::Return(e)=>Flow::Return(if let Some(e)=e{self.expr(f,frame,e,0)?}else{Value::Void}),
            SirStmt::If {cond,then_body,else_body}=>{let b=self.expr(f,frame,cond,0)?.word()?!=0;self.body(f,frame,if b{then_body}else{else_body},depth+1)?},
            SirStmt::While {cond,body}=>{loop{if self.expr(f,frame,cond,0)?.word()?==0{break;}match self.body(f,frame,body,depth+1)?{Flow::Next|Flow::Continue=>{},Flow::Break=>break,flow=>return Ok(flow)}}Flow::Next},
            SirStmt::ForRange {iter_slot,start,end,body,..}=>{let mut i=self.expr(f,frame,start,0)?.word()?;let end=self.expr(f,frame,end,0)?.word()?;while i<end{self.bind(f,frame,*iter_slot,Value::Word(i))?;match self.body(f,frame,body,depth+1)?{Flow::Next|Flow::Continue=>{},Flow::Break=>break,flow=>return Ok(flow)}i=i.wrapping_add(1);}Flow::Next},
            SirStmt::Switch {scrut,cases,default_body}=>{let n=self.expr(f,frame,scrut,0)?.word()?;let body=cases.iter().find(|(keys,_)|keys.contains(&n)).map_or(default_body.as_slice(),|(_,body)|body.as_slice());self.body(f,frame,body,depth+1)?},
            SirStmt::TailCallSelf {args}=>{let mut values=Vec::new();for e in args{values.push(self.expr(f,frame,e,0)?);}Flow::Tail(values)},
            SirStmt::CfgGraph {entry,blocks}=>{let mut pc=*entry;loop{self.tick()?;let b=blocks.get(pc).ok_or_else(||invalid("invalid CFG target"))?;match self.body(f,frame,&b.stmts,depth)?{Flow::Next=>{},flow=>return Ok(flow)}match &b.term{SirCfgTerm::Jump(next)=>pc=*next,SirCfgTerm::Branch {cond,then_bb,else_bb}=>pc=if self.expr(f,frame,cond,0)?.word()?!=0{*then_bb}else{*else_bb},SirCfgTerm::Return(e)=>return Ok(Flow::Return(if let Some(e)=e{self.expr(f,frame,e,0)?}else{Value::Void})),SirCfgTerm::ExitCfg=>break}}Flow::Next},
            SirStmt::Break=>Flow::Break,SirStmt::Continue=>Flow::Continue,
            SirStmt::Prefetch {..}=>Flow::Next,
            _=>return Err(OracleError::Unsupported(format!("statement {s:?}"))),
        };if !matches!(flow,Flow::Next){return Ok(flow);}}
        Ok(Flow::Next)
    }
}
