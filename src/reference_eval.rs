//! Independent scalar SIR oracle for differential migration tests. Deliberately
//! excludes heap, I/O and aggregates other than the fixed-size array memory
//! model below. Binary64 scalar operations have a bounded bit-observable
//! model; unspecified arithmetic NaN payloads remain Unsupported.
//!
//! Memory model (P6): fixed-size arrays in locals (ArrayLit/ArrayRepeat/Index/
//! IndexAssign/SafeGetOr) are modeled as owned value vectors. Out-of-bounds
//! Index/IndexAssign is a Bounds trap (stricter than the legacy trust.rs
//! interpreter, which silently ignores them); SafeGetOr evaluates its fallback
//! only when the access is out of range. Array writes are recorded as
//! Observations so comparisons cover memory effects, not only return values.
//! Switch/ForRange/CfgGraph are executed with the same semantics as the
//! bytecode VM (see oracle_vm.rs); Break/Continue inside a CfgGraph block
//! propagate out of the graph.
use crate::ast::*;

/// `Heap(b)` is an opaque handle to a heap buffer whose identity is its
/// allocation ordinal (see `HeapState`); `Slice` is a view (byte offset +
/// element length) into such a buffer. Handles compare by identity, so two
/// executions agree on a returned handle only when their allocation
/// sequences aligned up to that allocation.
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Value { Int(i64), Bool(bool), FloatBits(u64), Void, Array(Vec<Value>), Heap(u64), Slice { buffer:u64, offset:usize, len:usize } }
/// Observable effect of one execution — the canonical stream compared
/// element-by-element across engines. Local scalar stores are not
/// observable. `ArrayWrite` covers direct stores into stack-array locals;
/// `HeapWrite` covers stores into heap buffers (direct word stores and
/// slice-element stores), where `buffer` is the shared allocation ordinal
/// (see `HeapState`), `offset` is the byte offset of the store within the
/// buffer, and `value` is the canonical stored scalar (`Int` of the word
/// after width truncation). `HostCall`/`HostWrite` carry RAW host effects
/// (never digests); they are emitted only where an engine really executes
/// the host operation — currently no oracle engine executes print-class
/// StdFns (they stay `Unsupported`), so an out-of-zone host call can never
/// fabricate agreement.
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Observation {
    ArrayWrite { slot:usize, index:i64, value:Value },
    HeapWrite { buffer:u64, offset:usize, value:Value },
    HostCall { name:String, args:Vec<Value> },
    HostWrite { channel:String, bytes:Vec<u8> },
}
/// One observed execution: outcome, observable memory effects, and the exact
/// fuel consumed under the shared tree/VM fuel unit.
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct ExecutionRecord { pub outcome:Result<Value,EvalError>, pub observations:Vec<Observation>, pub fuel_used:usize }
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum ObservedComparison {
    AgreeOnCase { value:Value, observations:Vec<Observation> },
    Mismatch { baseline:ExecutionRecord, candidate:ExecutionRecord },
    Inconclusive { baseline:ExecutionRecord, candidate:ExecutionRecord },
}
/// Heap buffer table shared by the tree oracle and the bytecode VM.
///
/// Allocation-ordinal scheme (canonical across reference_eval, oracle_vm
/// and memory_oracle): each allocation in an execution takes the next
/// ordinal in one sequence:
///   1. one ordinal per program string (`p.strings`, in order) —
///      memory_oracle pre-allocates every string object before `main`;
///   2. one ordinal per local slot at each function-frame entry, in
///      locals order — memory_oracle allocates one backing object per
///      local in `call()`;
///   3. one ordinal per `AllocBuf`/`DmaAlloc` execution, in execution
///      order (nested calls interleave by execution order).
/// `HeapState::new` seeds (1); frame entry calls `reserve(locals)` for
/// (2); `alloc` assigns (3). Handles (`Value::Heap`) and
/// `HeapWrite.buffer` are these ordinals. Programs whose allocation
/// sequence an engine does not mirror (e.g. struct materialization in
/// the tree/VM) are `Unsupported` there, hence inconclusive rather than
/// falsely agreeing.
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct HeapState { entries:Vec<HeapEntry> }

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum HeapKind { Reserved, Buffer, Dma }

#[derive(Debug,Clone,PartialEq,Eq)]
struct HeapEntry { words:Vec<Value>, kind:HeapKind, live:bool }

const fn reserved_entry() -> HeapEntry { HeapEntry { words:Vec::new(), kind:HeapKind::Reserved, live:true } }

impl Default for HeapState {
    fn default() -> Self { Self { entries:Vec::new() } }
}

impl HeapState {
    pub fn new(string_count:usize) -> Self {
        Self { entries:(0..string_count).map(|_| reserved_entry()).collect() }
    }
    pub fn reserve(&mut self, n:usize) {
        self.entries.extend((0..n).map(|_| reserved_entry()));
    }
    pub fn alloc(&mut self, words:usize, kind:HeapKind) -> Result<u64,EvalError> {
        if kind == HeapKind::Reserved { return Err(EvalError::Type); }
        if words > 1_000_000 { return Err(EvalError::ResourceLimit); }
        let ordinal = self.entries.len() as u64;
        self.entries.push(HeapEntry { words:vec![Value::Int(0); words], kind, live:true });
        Ok(ordinal)
    }
    fn entry(&self, buffer:u64) -> Result<&HeapEntry,EvalError> {
        self.entries.get(buffer as usize).filter(|e| e.live && e.kind != HeapKind::Reserved).ok_or(EvalError::Type)
    }
    fn entry_mut(&mut self, buffer:u64) -> Result<&mut HeapEntry,EvalError> {
        self.entries.get_mut(buffer as usize).filter(|e| e.live && e.kind != HeapKind::Reserved).ok_or(EvalError::Type)
    }
    pub fn free(&mut self, buffer:u64, kind:HeapKind) -> Result<(),EvalError> {
        let e = self.entry_mut(buffer)?;
        if e.kind != kind { return Err(EvalError::Type); }
        e.live = false;
        Ok(())
    }
    pub fn word_len(&self, buffer:u64) -> Result<usize,EvalError> { Ok(self.entry(buffer)?.words.len()) }
    pub fn write_word(&mut self, buffer:u64, index:i64, word:i64) -> Result<Option<Value>,EvalError> {
        let e = self.entry_mut(buffer)?;
        if index < 0 || (index as usize) >= e.words.len() { return Ok(None); }
        e.words[index as usize] = Value::Int(word);
        Ok(Some(Value::Int(word)))
    }
    pub fn read_word(&self, buffer:u64, index:i64) -> Result<Option<Value>,EvalError> {
        let e = self.entry(buffer)?;
        if index < 0 || (index as usize) >= e.words.len() { return Ok(None); }
        Ok(Some(e.words[index as usize].clone()))
    }
    pub fn make_view(&self, buffer:u64, count:usize) -> Result<Value,EvalError> {
        let e = self.entry(buffer)?;
        if e.kind != HeapKind::Buffer || count > e.words.len() { return Err(EvalError::Type); }
        Ok(Value::Slice { buffer, offset:0, len:count })
    }
    pub fn write_bytes(&mut self, buffer:u64, byte_offset:usize, elem_size:usize, word:i64) -> Result<Value,EvalError> {
        if !matches!(elem_size, 1|2|4|8) { return Err(EvalError::Type); }
        let e = self.entry_mut(buffer)?;
        let total = e.words.len().saturating_mul(8);
        if byte_offset.checked_add(elem_size).is_none_or(|end| end > total) { return Err(EvalError::Type); }
        let bits = word as u64;
        for i in 0..elem_size {
            let byte = byte_offset + i;
            let shift = (byte % 8) * 8;
            match &mut e.words[byte / 8] {
                Value::Int(w) => *w = ((*w as u64) & !(0xFFu64 << shift) | ((bits >> (i * 8)) & 0xFF) << shift) as i64,
                _ => return Err(EvalError::Type),
            }
        }
        let mask = if elem_size >= 8 { u64::MAX } else { (1u64 << (elem_size * 8)) - 1 };
        Ok(Value::Int((bits & mask) as i64))
    }
    pub fn read_bytes(&self, buffer:u64, byte_offset:usize, elem_size:usize) -> Result<u64,EvalError> {
        if !matches!(elem_size, 1|2|4|8) { return Err(EvalError::Type); }
        let e = self.entry(buffer)?;
        let total = e.words.len().saturating_mul(8);
        if byte_offset.checked_add(elem_size).is_none_or(|end| end > total) { return Err(EvalError::Type); }
        let mut out = 0u64;
        for i in 0..elem_size {
            let byte = byte_offset + i;
            match &e.words[byte / 8] {
                Value::Int(w) => out |= (((*w as u64) >> ((byte % 8) * 8)) & 0xFF) << (i * 8),
                _ => return Err(EvalError::Type),
            }
        }
        Ok(out)
    }
}

/// Scalar-to-word conversion for heap stores: buffers hold 64-bit words;
/// capability/aggregate stores into buffers are not modeled (`Unsupported`).
pub(crate) fn scalar_word(v:&Value) -> Result<i64,EvalError> {
    match v {
        Value::Int(n) => Ok(*n),
        Value::Bool(b) => Ok(*b as i64),
        Value::FloatBits(b) => Ok(*b as i64),
        _ => Err(EvalError::Unsupported),
    }
}

pub(crate) fn slice_get_value(raw:u64, signed:bool, bits:u8, is_f32:bool) -> Value {
    if is_f32 {
        Value::FloatBits((f32::from_bits(raw as u32) as f64).to_bits())
    } else {
        let mut w = raw as i64;
        if signed && bits >= 1 && bits < 64 { w = (w << (64 - bits)) >> (64 - bits); }
        Value::Int(w)
    }
}

pub fn compare_call_observed(baseline:&CompiledProgram,candidate:&CompiledProgram,name:&str,args:&[Value],fuel_per_execution:usize)->ObservedComparison {
    let left=evaluate_observed(baseline,name,args,&mut {fuel_per_execution});
    let right=evaluate_observed(candidate,name,args,&mut {fuel_per_execution});
    match (&left.outcome,&right.outcome) {
        (Ok(a),Ok(b)) if a==b && left.observations==right.observations => ObservedComparison::AgreeOnCase { value:a.clone(), observations:left.observations },
        (Ok(_),Ok(_)) => ObservedComparison::Mismatch { baseline:left, candidate:right },
        _ => ObservedComparison::Inconclusive { baseline:left, candidate:right },
    }
}
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum EvalError { Unsupported, Uninitialized, Type, Bounds, ZeroDivisor, Overflow, Fuel, MissingFunction, Arity, ResourceLimit }
/// Evidence for exactly one call/input, never all possible inputs. Error pairs
/// remain inconclusive; a VM failure is not a language-level observable trap.
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Comparison {
    AgreeOnCase { value:Value },
    Mismatch { baseline:Value,candidate:Value },
    Inconclusive { baseline:Result<Value,EvalError>,candidate:Result<Value,EvalError> },
}
pub fn compare_call(baseline:&CompiledProgram,candidate:&CompiledProgram,name:&str,args:&[Value],fuel_per_execution:usize)->Comparison {
    // Equal independent budgets; neither execution consumes the other's fuel.
    let left=evaluate(baseline,name,args,&mut {fuel_per_execution});
    let right=evaluate(candidate,name,args,&mut {fuel_per_execution});
    match (left,right) {
        (Ok(a),Ok(b)) if a==b=>Comparison::AgreeOnCase { value:a },
        (Ok(a),Ok(b))=>Comparison::Mismatch { baseline:a,candidate:b },
        (a,b)=>Comparison::Inconclusive { baseline:a,candidate:b },
    }
}

fn int(v:Value)->Result<i64,EvalError> { if let Value::Int(i)=v { Ok(i) } else { Err(EvalError::Type) } }
fn boolean(v:Value)->Result<bool,EvalError> { if let Value::Bool(b)=v { Ok(b) } else { Err(EvalError::Type) } }
/// Fuel unit (tree engine): 1 per function-call entry, statement,
/// expression node, and CfgGraph block step. Exhaustion consumes the
/// whole budget and fails with EvalError::Fuel. The VM charges the same
/// ticks, bundled per instruction at prepare time (oracle_vm pending_fuel).
fn tick(fuel:&mut usize)->Result<(),EvalError> { if *fuel==0 { return Err(EvalError::Fuel); } *fuel-=1; Ok(()) }
fn read(env:&[Option<Value>],s:usize)->Result<Value,EvalError> { env.get(s).ok_or(EvalError::Bounds)?.clone().ok_or(EvalError::Uninitialized) }
fn write(env:&mut [Option<Value>],s:usize,v:Value)->Result<(),EvalError> { *env.get_mut(s).ok_or(EvalError::Bounds)?=Some(v); Ok(()) }

pub fn evaluate(p:&CompiledProgram,name:&str,args:&[Value],fuel:&mut usize)->Result<Value,EvalError> {
    evaluate_observed(p,name,args,fuel).outcome
}
pub fn evaluate_observed(p:&CompiledProgram,name:&str,args:&[Value],fuel:&mut usize)->ExecutionRecord {
    let budget=*fuel;
    let mut observations=Vec::new();
    let mut heap=HeapState::new(p.strings.len());
    let outcome=evaluate_at_depth(p,name,args,fuel,0,&mut observations,&mut heap);
    ExecutionRecord { outcome, observations, fuel_used:budget.saturating_sub(*fuel) }
}
fn evaluate_at_depth(p:&CompiledProgram,name:&str,args:&[Value],fuel:&mut usize,depth:usize,obs:&mut Vec<Observation>,heap:&mut HeapState)->Result<Value,EvalError> {
    if depth>=64 { return Err(EvalError::Fuel); }
    tick(fuel)?;
    let f=p.funcs.iter().find(|f| f.name==name).ok_or(EvalError::MissingFunction)?;
    if f.params.len()!=args.len() { return Err(EvalError::Arity); }
    // Bound allocation independently of execution fuel. Each frame is small,
    // and the shared recursion ceiling also caps aggregate live frame storage.
    if f.locals.len()>4096 { return Err(EvalError::ResourceLimit); }
    heap.reserve(f.locals.len());
    let mut env=vec![None;f.locals.len()];
    for ((_,ty,s),v) in f.params.iter().zip(args) {
        value_type(v,ty)?;
        write(&mut env,*s,v.clone())?;
    }
    match statements(&f.body,&mut env,p,fuel,depth,obs,heap)? {
        Flow::Return(v)=> { value_type(&v,&f.ret_ty)?; Ok(v) },
        _=>Err(EvalError::Unsupported)
    }
}
fn value_type(v:&Value,t:&Type)->Result<(),EvalError> {
    match (v,t) {
        (Value::Int(_),Type::Int(_))|(Value::Bool(_),Type::Bool)|(Value::FloatBits(_),Type::Float(_))|(Value::Void,Type::Void)=>Ok(()),
        (Value::Array(elems),Type::Array(elem,len))=>{
            if elems.len()!=*len { return Err(EvalError::Type); }
            for el in elems { value_type(el,elem)?; }
            Ok(())
        },
        (Value::Heap(_),Type::OwnedBuf|Type::DmaBuf|Type::DmaInFlight)|(Value::Slice{..},Type::Slice{..})=>Ok(()),
        (_,Type::Int(_)|Type::Bool|Type::Float(_)|Type::Void|Type::Array(..))=>Err(EvalError::Type),
        _=>Err(EvalError::Unsupported),
    }
}
fn expression(e:&SirExpr,env:&mut [Option<Value>],p:&CompiledProgram,fuel:&mut usize,depth:usize,obs:&mut Vec<Observation>,heap:&mut HeapState)->Result<Value,EvalError> {
    if depth>=64 { return Err(EvalError::ResourceLimit); }
    let depth=depth+1;
    tick(fuel)?;
    use SirExpr::*;
    Ok(match e {
        Int(i)=>Value::Int(*i), Bool(b)=>Value::Bool(*b),FloatBits(b)=>Value::FloatBits(*b), Var(s)=>read(env,*s)?,
        Unary { op,expr }=> {
            let v=expression(expr,env,p,fuel,depth,obs,heap)?;
            match op { UnaryOp::Neg=>Value::Int(int(v)?.wrapping_neg()), UnaryOp::BitNot=>Value::Int(!int(v)?), UnaryOp::Not=>Value::Bool(!boolean(v)?) }
        }
        Binary { op,lhs,rhs,.. }=> {
            let a=expression(lhs,env,p,fuel,depth,obs,heap)?;
            if *op==BinOp::And && !boolean(a.clone())? { return Ok(Value::Bool(false)); }
            if *op==BinOp::Or && boolean(a.clone())? { return Ok(Value::Bool(true)); }
            let b=expression(rhs,env,p,fuel,depth,obs,heap)?;
            match (a,b) {
                (Value::Bool(a),Value::Bool(b))=> Value::Bool(match op { BinOp::And=>a&&b,BinOp::Or=>a||b,BinOp::Eq=>a==b,BinOp::Ne=>a!=b,_=>return Err(EvalError::Type) }),
                (Value::Int(a),Value::Int(b))=>match op {
                    BinOp::Add=>Value::Int(a.wrapping_add(b)),BinOp::Sub=>Value::Int(a.wrapping_sub(b)),BinOp::Mul=>Value::Int(a.wrapping_mul(b)),
                    BinOp::Div|BinOp::Rem|BinOp::SafeDiv=> {
                        if *op==BinOp::SafeDiv && (b==0 || (a==i64::MIN && b== -1)) { Value::Int(0) }
                        else if b==0 { return Err(EvalError::ZeroDivisor); }
                        else { Value::Int(if *op==BinOp::Rem { a.checked_rem(b) } else { a.checked_div(b) }.ok_or(EvalError::Overflow)?) }
                    }
                    BinOp::BitAnd=>Value::Int(a&b),BinOp::BitOr=>Value::Int(a|b),BinOp::BitXor=>Value::Int(a^b),
                    BinOp::Shl=>Value::Int(a.wrapping_shl((b&63) as u32)),BinOp::Shr=>Value::Int(a.wrapping_shr((b&63) as u32)),
                    BinOp::Eq=>Value::Bool(a==b),BinOp::Ne=>Value::Bool(a!=b),BinOp::Lt=>Value::Bool(a<b),BinOp::Le=>Value::Bool(a<=b),BinOp::Gt=>Value::Bool(a>b),BinOp::Ge=>Value::Bool(a>=b),
                    _=>return Err(EvalError::Type)
                },
                _=>return Err(EvalError::Type)
            }
        }
        FloatBin {op,lhs,rhs,..}=>{
            let a=float(expression(lhs,env,p,fuel,depth,obs,heap)?)?;let b=float(expression(rhs,env,p,fuel,depth,obs,heap)?)?;
            match op{
                BinOp::Add=>fp_result(a+b)?,BinOp::Sub=>fp_result(a-b)?,BinOp::Mul=>fp_result(a*b)?,BinOp::Div=>fp_result(a/b)?,
                BinOp::Eq=>Value::Bool(a==b),BinOp::Ne=>Value::Bool(a!=b),BinOp::Lt=>Value::Bool(a<b),BinOp::Le=>Value::Bool(a<=b),BinOp::Gt=>Value::Bool(a>b),BinOp::Ge=>Value::Bool(a>=b),_=>return Err(EvalError::Unsupported),
            }
        },
        Fma {a,b,c}=>{
            let a=float(expression(a,env,p,fuel,depth,obs,heap)?)?;let b=float(expression(b,env,p,fuel,depth,obs,heap)?)?;let c=float(expression(c,env,p,fuel,depth,obs,heap)?)?;fp_result(a.mul_add(b,c))?
        },
        StdCall {func,args}=>{
            use crate::stdlib::StdFn::*;
            // Heap-buffer family (AllocBuf/BufWrite/...) with the canonical
            // ordinal/stream semantics documented on HeapState/Observation.
            // Evaluation order and bounds behavior mirror memory_oracle:
            // arguments evaluate left-to-right; BufWrite out-of-range word
            // indices are silent no-ops; BufRead yields its fallback,
            // evaluated lazily only when out of range.
            match func {
                AllocBuf|DmaAlloc=>{
                    if args.len()!=1{return Err(EvalError::Arity);}
                    let n=int(expression(&args[0],env,p,fuel,depth,obs,heap)?)?;
                    if n<0{return Err(EvalError::Type);}
                    let kind=if matches!(func,AllocBuf){HeapKind::Buffer}else{HeapKind::Dma};
                    Value::Heap(heap.alloc(n as usize,kind)?)
                },
                BufWrite=>{
                    if args.len()!=3{return Err(EvalError::Arity);}
                    let buf=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let idx=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    let val=expression(&args[2],env,p,fuel,depth,obs,heap)?;
                    let Value::Heap(b)=buf else {return Err(EvalError::Type)};
                    let word=scalar_word(&val)?;
                    if let Some(canon)=heap.write_word(b,idx,word)? {
                        obs.push(Observation::HeapWrite { buffer:b, offset:(idx as usize)*8, value:canon });
                    }
                    Value::Void
                },
                BufRead=>{
                    if args.len()!=3{return Err(EvalError::Arity);}
                    let buf=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let idx=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    let Value::Heap(b)=buf else {return Err(EvalError::Type)};
                    match heap.read_word(b,idx)? { Some(v)=>v, None=>expression(&args[2],env,p,fuel,depth,obs,heap)? }
                },
                FreeBuf|DmaFree=>{
                    if args.len()!=1{return Err(EvalError::Arity);}
                    let buf=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let Value::Heap(b)=buf else {return Err(EvalError::Type)};
                    heap.free(b,if matches!(func,FreeBuf){HeapKind::Buffer}else{HeapKind::Dma})?;
                    Value::Void
                },
                SliceFromBuf=>{
                    if args.len()!=2{return Err(EvalError::Arity);}
                    let buf=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let count=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    let Value::Heap(b)=buf else {return Err(EvalError::Type)};
                    if count<0{return Err(EvalError::Type);}
                    heap.make_view(b,count as usize)?
                },
                SliceGet { elem_size, signed, bits, is_f32 }=>{
                    if args.len()!=2{return Err(EvalError::Arity);}
                    if !matches!(elem_size,1|2|4|8)||*bits==0||*bits>64{return Err(EvalError::Type);}
                    let view=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let idx=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    let Value::Slice { buffer, offset, len }=view else {return Err(EvalError::Type)};
                    if idx<0||(idx as usize)>=len { if *is_f32 {Value::FloatBits(0)} else {Value::Int(0)} }
                    else {
                        let raw=heap.read_bytes(buffer,offset+(idx as usize)*(*elem_size as usize),*elem_size as usize)?;
                        slice_get_value(raw,*signed,*bits,*is_f32)
                    }
                },
                SliceSet { elem_size, is_f32 }=>{
                    if args.len()!=3{return Err(EvalError::Arity);}
                    if !matches!(elem_size,1|2|4|8){return Err(EvalError::Type);}
                    let view=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let idx=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    let val=expression(&args[2],env,p,fuel,depth,obs,heap)?;
                    let Value::Slice { buffer, offset, len }=view else {return Err(EvalError::Type)};
                    if idx>=0&&(idx as usize)<len {
                        let mut word=scalar_word(&val)?;
                        if *is_f32 { word=(f64::from_bits(word as u64) as f32).to_bits() as i64; }
                        let byte_offset=offset+(idx as usize)*(*elem_size as usize);
                        let canon=heap.write_bytes(buffer,byte_offset,*elem_size as usize,word)?;
                        obs.push(Observation::HeapWrite { buffer, offset:byte_offset, value:canon });
                    }
                    Value::Void
                },
                SliceSubslice { elem_size }=>{
                    if args.len()!=3{return Err(EvalError::Arity);}
                    if !matches!(elem_size,1|2|4|8){return Err(EvalError::Type);}
                    let view=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let start=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    let end=int(expression(&args[2],env,p,fuel,depth,obs,heap)?)?;
                    let Value::Slice { buffer, offset, len }=view else {return Err(EvalError::Type)};
                    if start<0||end<start||(end as usize)>len{return Err(EvalError::Type);}
                    Value::Slice { buffer, offset:offset+(start as usize)*(*elem_size as usize), len:(end-start) as usize }
                },
                BufLen|SliceLen|Len=>{
                    if args.len()!=1{return Err(EvalError::Arity);}
                    match expression(&args[0],env,p,fuel,depth,obs,heap)? {
                        Value::Heap(b)=>Value::Int(heap.word_len(b)? as i64),
                        Value::Slice { len, .. }=>Value::Int(len as i64),
                        _=>return Err(EvalError::Type),
                    }
                },
                _=>{
                    let arity=match func{BlackBox|FloatToBits|BitsToFloat|IntToFloat|FloatToInt|Fsqrt|RsqrtFast|Fabs|Ffloor|Fceil|Ftrunc|Fround=>1,Fmin|Fmax|Copysign=>2,crate::stdlib::StdFn::Fma=>3,_=>return Err(EvalError::Unsupported)};
                    if args.len()!=arity{return Err(EvalError::Arity);}
                    let a=args.iter().map(|a|expression(a,env,p,fuel,depth,obs,heap)).collect::<Result<Vec<_>,_>>()?;
                    fp_intrinsic(*func,&a)?
                }
            }
        },
        Select { cond,then_val,else_val }=>if boolean(expression(cond,env,p,fuel,depth,obs,heap)?)? { expression(then_val,env,p,fuel,depth,obs,heap)? } else { expression(else_val,env,p,fuel,depth,obs,heap)? },
        Call { func_name,args }=> {
            let av=args.iter().map(|a| expression(a,env,p,fuel,depth,obs,heap)).collect::<Result<Vec<_>,_>>()?;
            evaluate_at_depth(p,func_name,&av,fuel,depth+1,obs,heap)?
        }
        ArrayLit { elems,.. }=>{
            let mut out=Vec::with_capacity(elems.len());
            for el in elems { out.push(expression(el,env,p,fuel,depth,obs,heap)?); }
            Value::Array(out)
        },
        ArrayRepeat { val,len,.. }=>{
            let v=expression(val,env,p,fuel,depth,obs,heap)?;
            if *len>1_000_000 { return Err(EvalError::ResourceLimit); }
            Value::Array(vec![v;*len])
        },
        Index { base_slot, idx: idx_expr, .. }=>{
            let idx=int(expression(idx_expr,env,p,fuel,depth,obs,heap)?)?;
            match read(env,*base_slot)? {
                Value::Array(elems)=>{
                    if idx<0 || (idx as usize)>=elems.len() { return Err(EvalError::Bounds); }
                    elems[idx as usize].clone()
                },
                _=>return Err(EvalError::Type),
            }
        },
        SafeGetOr { base_slot,len,idx,fallback }=>{
            let i=int(expression(idx,env,p,fuel,depth,obs,heap)?)?;
            let hit=match env.get(*base_slot) {
                Some(Some(Value::Array(elems))) if i>=0 && (i as usize)<*len && (i as usize)<elems.len()=>Some(elems[i as usize].clone()),
                _=>None,
            };
            match hit { Some(v)=>v, None=>expression(fallback,env,p,fuel,depth,obs,heap)? }
        },
        _=>return Err(EvalError::Unsupported)
    })
}
enum Flow { Next,Return(Value),Break,Continue }
fn statements(ss:&[SirStmt],env:&mut [Option<Value>],p:&CompiledProgram,fuel:&mut usize,depth:usize,obs:&mut Vec<Observation>,heap:&mut HeapState)->Result<Flow,EvalError> {
    if depth>=64 { return Err(EvalError::ResourceLimit); }
    let depth=depth+1;
    for s in ss {
        tick(fuel)?;
        match s {
            SirStmt::Let { slot,init }|SirStmt::Assign { slot,val:init }=> { let v=expression(init,env,p,fuel,depth,obs,heap)?; write(env,*slot,v)?; }
            SirStmt::Expr(e)=> { expression(e,env,p,fuel,depth,obs,heap)?; }
            SirStmt::Return(e)=>return Ok(Flow::Return(if let Some(e)=e { expression(e,env,p,fuel,depth,obs,heap)? } else { Value::Void })),
            SirStmt::Break=>return Ok(Flow::Break),SirStmt::Continue=>return Ok(Flow::Continue),
            SirStmt::If { cond,then_body,else_body }=> {
                let b=if boolean(expression(cond,env,p,fuel,depth,obs,heap)?)? { then_body } else { else_body };
                let flow=statements(b,env,p,fuel,depth,obs,heap)?;
                if !matches!(flow,Flow::Next) { return Ok(flow); }
            }
            SirStmt::While { cond,body }=> {
                while boolean(expression(cond,env,p,fuel,depth,obs,heap)?)? {
                    match statements(body,env,p,fuel,depth,obs,heap)? { Flow::Return(v)=>return Ok(Flow::Return(v)), Flow::Break=>break, _=>{} }
                }
            }
            SirStmt::IndexAssign { base_slot,idx,val }=>{
                let i=int(expression(idx,env,p,fuel,depth,obs,heap)?)?;
                let v=expression(val,env,p,fuel,depth,obs,heap)?;
                match env.get_mut(*base_slot).ok_or(EvalError::Bounds)?.as_mut().ok_or(EvalError::Uninitialized)? {
                    Value::Array(elems)=>{
                        if i<0 || (i as usize)>=elems.len() { return Err(EvalError::Bounds); }
                        elems[i as usize]=v.clone();
                        obs.push(Observation::ArrayWrite { slot:*base_slot, index:i, value:v });
                    },
                    _=>return Err(EvalError::Type),
                }
            }
            SirStmt::Switch { scrut,cases,default_body }=>{
                let sv=int(expression(scrut,env,p,fuel,depth,obs,heap)?)?;
                let mut chosen: &[SirStmt]=default_body;
                for (vals,cb) in cases { if vals.contains(&sv) { chosen=cb; break; } }
                let flow=statements(chosen,env,p,fuel,depth,obs,heap)?;
                if !matches!(flow,Flow::Next) { return Ok(flow); }
            }
            SirStmt::ForRange { iter_slot,start,end,body,.. }=>{
                let mut cur=int(expression(start,env,p,fuel,depth,obs,heap)?)?;
                loop {
                    let e=int(expression(end,env,p,fuel,depth,obs,heap)?)?;
                    if cur>=e { break; }
                    write(env,*iter_slot,Value::Int(cur))?;
                    match statements(body,env,p,fuel,depth,obs,heap)? { Flow::Return(v)=>return Ok(Flow::Return(v)), Flow::Break=>break, _=>{} }
                    cur=cur.wrapping_add(1);
                }
            }
            SirStmt::CfgGraph { entry,blocks }=>{
                let mut pc=*entry;
                loop {
                    tick(fuel)?;
                    let b=blocks.get(pc).ok_or(EvalError::Bounds)?;
                    match statements(&b.stmts,env,p,fuel,depth,obs,heap)? { Flow::Next=>{}, flow=>return Ok(flow) }
                    pc=match &b.term {
                        SirCfgTerm::Jump(dst)=>*dst,
                        SirCfgTerm::Branch { cond,then_bb,else_bb }=>if boolean(expression(cond,env,p,fuel,depth,obs,heap)?)? { *then_bb } else { *else_bb },
                        SirCfgTerm::Return(e)=>return Ok(Flow::Return(match e { Some(e2)=>expression(e2,env,p,fuel,depth,obs,heap)?, None=>Value::Void })),
                        SirCfgTerm::ExitCfg=>break,
                    };
                }
            }
            _=>return Err(EvalError::Unsupported)
        }
    }
    Ok(Flow::Next)
}

fn float(v:Value)->Result<f64,EvalError>{if let Value::FloatBits(b)=v{Ok(f64::from_bits(b))}else{Err(EvalError::Type)}}
fn fp_result(x:f64)->Result<Value,EvalError>{if x.is_nan(){Err(EvalError::Unsupported)}else{Ok(Value::FloatBits(x.to_bits()))}}
// Kept independent of fp_policy and VM dispatch. IEEE arithmetic uses the host
// RN-even/gradual-underflow scalar operations, not production CTFE or lowering.
fn fp_intrinsic(op:crate::stdlib::StdFn,a:&[Value])->Result<Value,EvalError>{
    use crate::stdlib::StdFn::*;
    match op{
        BlackBox=>Ok(a[0].clone()),
        BitsToFloat=>Ok(Value::FloatBits(int(a[0].clone())? as u64)),
        FloatToBits=>if let Value::FloatBits(b)=a[0]{Ok(Value::Int(b as i64))}else{Err(EvalError::Type)},
        IntToFloat=>Ok(Value::FloatBits((int(a[0].clone())? as f64).to_bits())),
        FloatToInt=>Ok(Value::Int(float(a[0].clone())? as i64)),
        _=>{
            let x=float(a[0].clone())?;
            let bits=match op{
                Fabs=>x.to_bits()&!(1<<63),
                Ffloor|Fceil|Ftrunc|Fround=>if x.abs()>=4503599627370496.0||x.is_nan(){x.to_bits()}else{match op{Ffloor=>x.floor(),Fceil=>x.ceil(),Ftrunc=>x.trunc(),_=>x.round_ties_even()}.to_bits()},
                Fsqrt=>return fp_result(x.sqrt()),RsqrtFast=>return fp_result(1.0/x.sqrt()),
                Fmin|Fmax=>{
                    let y=float(a[1].clone())?;
                    if x.is_nan(){if y.is_nan(){x.to_bits()|1<<51}else{y.to_bits()}}
                    else if y.is_nan(){x.to_bits()}
                    else if x==0.0&&y==0.0{let negative=if op==Fmin{x.is_sign_negative()||y.is_sign_negative()}else{x.is_sign_negative()&&y.is_sign_negative()};if negative{1<<63}else{0}}
                    else if (x<y)==(op==Fmin){x.to_bits()}else{y.to_bits()}
                },
                Copysign=>{let y=float(a[1].clone())?;(x.to_bits()&!(1<<63))|(y.to_bits()&(1<<63))},
                Fma=>return fp_result(x.mul_add(float(a[1].clone())?,float(a[2].clone())?)),
                _=>return Err(EvalError::Unsupported),
            };Ok(Value::FloatBits(bits))
        }
    }
}

/// Result of executing one straight-line region slice of a function body:
/// live-out slot values (in the requested order), observations, fuel used.
/// Used by P7 region capsules; not a whole-program entry point.
#[derive(Debug,Clone,PartialEq,Eq)]
pub struct RegionRecord { pub outcome:Result<Vec<Value>,EvalError>, pub observations:Vec<Observation>, pub fuel_used:usize }

/// Execute `func.body[range]` with locals initialized only from `live_in`
/// (slot, value) pairs. A region that lets Return/Break/Continue escape is
/// not closed: the outcome is Err(Unsupported) rather than a fabricated
/// live-out snapshot. Calls inside the region resolve against `p` normally.
pub fn evaluate_region(p:&CompiledProgram,func:&SirFunc,range:(usize,usize),live_in:&[(usize,Value)],live_out:&[usize],fuel:&mut usize)->RegionRecord {
    let budget=*fuel;
    let mut observations=Vec::new();
    let outcome=(|| {
        let slice=func.body.get(range.0..range.1).ok_or(EvalError::Bounds)?;
        let mut env:Vec<Option<Value>>=vec![None;func.locals.len()];
        for (slot,v) in live_in { write(&mut env,*slot,v.clone())?; }
        let mut heap=HeapState::new(p.strings.len());
        heap.reserve(func.locals.len());
        match statements(slice,&mut env,p,fuel,0,&mut observations,&mut heap)? {
            Flow::Next=>{
                let mut out=Vec::with_capacity(live_out.len());
                for s in live_out { out.push(read(&env,*s)?); }
                Ok(out)
            },
            _=>Err(EvalError::Unsupported),
        }
    })();
    RegionRecord { outcome, observations, fuel_used:budget.saturating_sub(*fuel) }
}
