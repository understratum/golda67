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
pub struct HeapState { entries:Vec<HeapEntry>, total_words:usize }

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum HeapKind { Reserved, Buffer, Dma }

#[derive(Debug,Clone,PartialEq,Eq)]
struct HeapEntry { words:Vec<Value>, kind:HeapKind, live:bool, sret:Option<String> }

const fn reserved_entry() -> HeapEntry { HeapEntry { words:Vec::new(), kind:HeapKind::Reserved, live:true, sret:None } }

impl Default for HeapState {
    fn default() -> Self { Self { entries:Vec::new(), total_words:0 } }
}

impl HeapState {
    pub fn new(string_count:usize) -> Self {
        Self { entries:(0..string_count).map(|_| reserved_entry()).collect(), total_words:0 }
    }
    pub fn reserve(&mut self, n:usize) {
        self.entries.extend((0..n).map(|_| reserved_entry()));
    }
    pub fn alloc(&mut self, words:usize, kind:HeapKind) -> Result<u64,EvalError> {
        if kind == HeapKind::Reserved { return Err(EvalError::Type); }
        if words > 1_000_000 { return Err(EvalError::ResourceLimit); }
        // R1/C2 cumulative cap (mirrors memory_oracle's bytes
        // model: 8 MiB total-ever-allocated; freeing does NOT
        // refund, exactly like memory's used_bytes). Was: no
        // cumulative limit -- repeated AllocBuf under fuel could
        // grow the heap without bound (host OOM instead of an
        // explicit ResourceLimit).
        self.total_words=self.total_words.checked_add(words).filter(|&t|t<=1_048_576).ok_or(EvalError::ResourceLimit)?;
        let ordinal = self.entries.len() as u64;
        self.entries.push(HeapEntry { words:vec![Value::Int(0); words], kind, live:true, sret:None });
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
    /// SRET backing allocation (struct-return ABI): a zero-word buffer
    /// marked as an unbound sret entry (sentinel name ""). The callee
    /// entry binding (evaluate_at_depth) binds the nominal struct name;
    /// SretStore writes fields; the caller Call arm takes the words out
    /// (sret_take) and materializes them into the backing slot as an
    /// Array. Ordinal parity with oracle_vm is preserved: allocation
    /// happens at the same execution point in both engines.
    pub fn sret_alloc(&mut self) -> Result<u64,EvalError> {
        let id=self.alloc(0,HeapKind::Buffer)?;
        if let Some(e)=self.entries.get_mut(id as usize) { e.sret=Some(String::new()); }
        Ok(id)
    }
    pub fn sret_bind(&mut self, id:u64, name:&str) -> Result<(),EvalError> {
        let e=self.entry_mut(id)?;
        match &e.sret { Some(n) if n.is_empty()=>{ e.sret=Some(name.to_string()); Ok(()) }, _=>Err(EvalError::Type) }
    }
    pub fn sret_name(&self, id:u64) -> Result<String,EvalError> {
        let e=self.entry(id)?;
        match &e.sret { Some(n) if !n.is_empty()=>Ok(n.clone()), _=>Err(EvalError::Type) }
    }
    pub fn sret_store(&mut self, id:u64, field:usize, value:Value) -> Result<(),EvalError> {
        let e=self.entry_mut(id)?;
        if !matches!(&e.sret, Some(n) if !n.is_empty()) { return Err(EvalError::Type); }
        if field>=e.words.len() { e.words.resize(field+1,Value::Void); }
        e.words[field]=value;
        Ok(())
    }
    pub fn sret_take(&mut self, id:u64) -> Result<Vec<Value>,EvalError> {
        let e=self.entry_mut(id)?;
        if e.sret.is_none() { return Err(EvalError::Type); }
        e.live=false;
        Ok(std::mem::take(&mut e.words))
    }
    pub fn alloc_values(&mut self, words:Vec<Value>, kind:HeapKind) -> Result<u64,EvalError> {
        if kind == HeapKind::Reserved { return Err(EvalError::Type); }
        if words.len() > 1_000_000 { return Err(EvalError::ResourceLimit); }
        self.total_words=self.total_words.checked_add(words.len()).filter(|&t|t<=1_048_576).ok_or(EvalError::ResourceLimit)?;
        let ordinal = self.entries.len() as u64;
        self.entries.push(HeapEntry { words, kind, live:true, sret:None });
        Ok(ordinal)
    }
    pub fn words_snapshot(&self, buffer:u64) -> Result<Vec<Value>,EvalError> { Ok(self.entry(buffer)?.words.clone()) }
    pub fn heap_kind(&self, buffer:u64) -> Result<HeapKind,EvalError> { Ok(self.entry(buffer)?.kind) }
    /// TryResizeBuf successful path: allocate the new buffer, copy the
    /// overlapping words, retire the old owner. Allocation failure
    /// (caps) propagates as Err and leaves the old entry live; the
    /// caller maps it to the -12 (ENOMEM) status mirroring native.
    pub fn resize_try(&mut self, old:u64, words:usize) -> Result<u64,EvalError> {
        let old_words={ let e=self.entry(old)?; if e.kind!=HeapKind::Buffer { return Err(EvalError::Type); } e.words.clone() };
        let new_id=self.alloc(words,HeapKind::Buffer)?;
        let n=old_words.len().min(words);
        for i in 0..n { self.entries[new_id as usize].words[i]=old_words[i].clone(); }
        self.entries[old as usize].live=false;
        Ok(new_id)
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
    // D2/D3 (Agent-4): call-depth ceiling aligned to the
    // verifier canon (256-family; calibrated so nested-call
    // boundary = 255 ok / 256 exceeds, matching verifier).
    // Was: >=64 -> Fuel -- depth exhaustion misreported as
    // fuel exhaustion (and raced the expr guard into the
    // calls-62 Fuel anomaly). Fuel is only for tick() fuel.
    if depth>=259 { return Err(EvalError::ResourceLimit); }
    tick(fuel)?;
    let f=p.funcs.iter().find(|f| f.name==name).ok_or(EvalError::MissingFunction)?;
    if f.params.len()!=args.len() { return Err(EvalError::Arity); }
    // Bound allocation independently of execution fuel. Each frame is small,
    // and the shared recursion ceiling also caps aggregate live frame storage.
    if f.locals.len()>4096 { return Err(EvalError::ResourceLimit); }
    heap.reserve(f.locals.len());
    let mut env=vec![None;f.locals.len()];
    for ((_,ty,s),v) in f.params.iter().zip(args) {
        value_type(v,ty,p)?;
        if let Type::Sret(name)=ty {
            let Value::Heap(id)=v else { return Err(EvalError::Type) };
            heap.sret_bind(*id,name)?;
        }
        write(&mut env,*s,v.clone())?;
    }
    match statements(&f.body,&mut env,p,fuel,depth,obs,heap)? {
        Flow::Return(v)=> { value_type(&v,&f.ret_ty,p)?; Ok(v) },
        _=>Err(EvalError::Unsupported)
    }
}
/// Copy a heap slice backing store back into a caller array slot
/// (&mut-parameter / status-slice materialization, mirroring the SRET
/// Call-arm pattern). The backing entry stays live: an escaped Slice
/// value may still read it after the call (documented snapshot
/// boundary: post-return writes through an escaped slice do not
/// propagate back into the array slot).
fn copy_back_array(env:&mut [Option<Value>], slot:usize, buffer:u64, heap:&HeapState)->Result<(),EvalError> {
    let cur=read(env,slot)?;
    let Value::Array(old)=cur else { return Err(EvalError::Type) };
    let words=heap.words_snapshot(buffer)?;
    let mut elems=old;
    for i in 0..elems.len().min(words.len()) { elems[i]=words[i].clone(); }
    write(env,slot,Value::Array(elems))
}
fn value_type(v:&Value,t:&Type,p:&CompiledProgram)->Result<(),EvalError> {
    match (v,t) {
        (Value::Int(_),Type::Int(_))|(Value::Int(_),Type::BitInt{bits:1..=64,..})|(Value::Bool(_),Type::Bool)|(Value::FloatBits(_),Type::Float(_))|(Value::Void,Type::Void)=>Ok(()),
        (Value::Array(elems),Type::Array(elem,len))=>{
            if elems.len()!=*len { return Err(EvalError::Type); }
            for el in elems { value_type(el,elem,p)?; }
            Ok(())
        },
        (Value::Array(elems),Type::Struct(name))=>{
            let def=p.structs.iter().find(|d|&d.name==name).ok_or(EvalError::Unsupported)?;
            if elems.len()!=def.fields.len() { return Err(EvalError::Type); }
            for (el,(_,fty)) in elems.iter().zip(def.fields.iter()) { value_type(el,fty,p)?; }
            Ok(())
        },
        (Value::Heap(_),Type::Sret(_))=>Ok(()),
        (_,Type::Struct(_)|Type::Sret(_))=>Err(EvalError::Type),
        (Value::Heap(_),Type::OwnedBuf|Type::DmaBuf|Type::DmaInFlight)|(Value::Slice{..},Type::Slice{..})=>Ok(()),
        (_,Type::Int(_)|Type::BitInt{bits:1..=64,..}|Type::Bool|Type::Float(_)|Type::Void|Type::Array(..))=>Err(EvalError::Type),
        _=>Err(EvalError::Unsupported),
    }
}
fn expression(e:&SirExpr,env:&mut [Option<Value>],p:&CompiledProgram,fuel:&mut usize,depth:usize,obs:&mut Vec<Observation>,heap:&mut HeapState)->Result<Value,EvalError> {
    // D2 (Agent-4): expr-depth ceiling aligned to canon 256
    // (add-chain boundary 256 ok / 257 exceeds = verifier).
    // Was >=64 (boundary 62). Unary chains share this counter
    // and land at 256 (verifier counts unary 2 stricter via
    // its leaf fast-path accounting -- pinned actual).
    if depth>=258 { return Err(EvalError::ResourceLimit); }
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
                SretBorrow=>{
                    if args.len()!=1{return Err(EvalError::Arity);}
                    // The backing slot may be uninitialized; allocate only.
                    // The caller Call arm materializes the written fields
                    // into the backing slot after the callee returns.
                    Value::Heap(heap.sret_alloc()?)
                },
                SretStore{field}=>{
                    if args.len()!=2{return Err(EvalError::Arity);}
                    let handle=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let value=expression(&args[1],env,p,fuel,depth,obs,heap)?;
                    let Value::Heap(id)=handle else { return Err(EvalError::Type) };
                    let name=heap.sret_name(id)?;
                    let def=p.structs.iter().find(|d|d.name==name).ok_or(EvalError::Unsupported)?;
                    let fty=&def.fields.get(*field).ok_or(EvalError::Bounds)?.1;
                    value_type(&value,fty,p)?;
                    heap.sret_store(id,*field,value)?;
                    Value::Void
                },
                EmptyBuf=>{
                    if !args.is_empty(){return Err(EvalError::Arity);}
                    // Zero-capacity owner, no host allocation (stdlib
                    // contract). Allocations emit no observation in any
                    // engine, and memory_oracle rejects EmptyBuf
                    // outright, so no cross-engine ordinal sequence
                    // exists to match; the zero-word entry consumes its
                    // ordinal identically in reference_eval/oracle_vm/
                    // replay. Native "no allocation" is the host mmap,
                    // which the engines model uniformly as heap entries
                    // (AllocBuf likewise). NOT a silent AllocBuf alias:
                    // buf_len/free/resize semantics below are the empty
                    // owner's, pinned in contour tests.
                    Value::Heap(heap.alloc(0,HeapKind::Buffer)?)
                },
                TryResizeBuf=>{
                    if args.len()!=3{return Err(EvalError::Arity);}
                    let buf=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let words=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    let status=expression(&args[2],env,p,fuel,depth,obs,heap)?;
                    let Value::Heap(old)=buf else { return Err(EvalError::Type) };
                    let Value::Slice { buffer:sbuf, offset:soff, len:slen }=status else { return Err(EvalError::Type) };
                    if slen==0 { return Err(EvalError::Bounds); }
                    if heap.heap_kind(old)?!=HeapKind::Buffer { return Err(EvalError::Type); }
                    // Native __rt_owned_try_resize contract: always
                    // returns an owner; status[0]=0 on success (new
                    // buffer, overlapping words copied), -22 for
                    // words<=0 and -75 for words>2^61-2 with the old
                    // owner returned unchanged, -errno on allocation
                    // failure (engine cap -> -12 ENOMEM), old returned.
                    let (status_val,result_id)=if words<=0 { (-22,old) }
                        else if words>0x0FFF_FFFF_FFFF_FFFE { (-75,old) }
                        else { match heap.resize_try(old,words as usize) { Ok(nid)=>(0,nid), Err(_)=>(-12,old) } };
                    let canon=heap.write_bytes(sbuf,soff,8,status_val)?;
                    obs.push(Observation::HeapWrite { buffer:sbuf, offset:soff, value:canon });
                    // Immediate copy-back when the status slice was a
                    // SliceFromArray over a caller array slot.
                    if let SirExpr::StdCall{func,args:a2}=&args[2] {
                        if matches!(func,crate::stdlib::StdFn::SliceFromArray) && a2.len()==2 {
                            if let SirExpr::Var(slot)=&a2[0] { copy_back_array(env,*slot,sbuf,heap)?; }
                        }
                    }
                    Value::Heap(result_id)
                },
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
                SliceFromArray=>{
                    if args.len()!=2{return Err(EvalError::Arity);}
                    let base=expression(&args[0],env,p,fuel,depth,obs,heap)?;
                    let count=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    let Value::Array(elems)=base else { return Err(EvalError::Type) };
                    if count<0{return Err(EvalError::Type);}
                    let mut words:Vec<Value>=Vec::with_capacity(count as usize);
                    for el in elems.iter().take(count as usize) { words.push(Value::Int(scalar_word(el)?)); }
                    while words.len()<(count as usize) { words.push(Value::Int(0)); }
                    let id=heap.alloc_values(words,HeapKind::Buffer)?;
                    Value::Slice { buffer:id, offset:0, len:count as usize }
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
                    if idx<0||(idx as usize)>=len { return Err(EvalError::Bounds); }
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
                    if idx<0||(idx as usize)>=len { return Err(EvalError::Bounds); }
                    {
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
                    // P8 defense-in-depth: a view whose owner was
                    // freed/resized is dangling even though
                    // subslicing reads no memory -- reject like
                    // every deref (memory oracle: retired
                    // generation). Was: sub-view fabricated
                    // silently from a freed buffer.
                    heap.entry(buffer)?;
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
                StrByteAt=>{
                    if args.len()!=2{return Err(EvalError::Arity);}
                    // Total form (OOB idx or unknown StrId -> -1, mirroring
                    // trust/CTFE). The scalar zone holds no string values,
                    // so only a StrId-literal base resolves; any other base
                    // is Unsupported -- distinguishable from a -1 result.
                    let idx=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    match &args[0] {
                        SirExpr::StrId(i)=>Value::Int(p.strings.get(*i).and_then(|st| if idx>=0&&(idx as usize)<st.len() { Some(st.as_bytes()[idx as usize] as i64) } else { None }).unwrap_or(-1)),
                        _=>return Err(EvalError::Unsupported),
                    }
                },
                DivOr|ModOr=>{
                    if args.len()!=3{return Err(EvalError::Arity);}
                    // Total with lazy fallback (evaluator slice 2, audit
                    // finding 5): evaluate a, then b; the fallback
                    // executes only on b==0 or MIN_I64/-1 and is never
                    // evaluated on a valid divisor.
                    let a=int(expression(&args[0],env,p,fuel,depth,obs,heap)?)?;
                    let b=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    if b==0||(a==i64::MIN&&b==-1){ expression(&args[2],env,p,fuel,depth,obs,heap)? }
                    else { Value::Int(if matches!(func,DivOr) { a.wrapping_div(b) } else { a.wrapping_rem(b) }) }
                },
                // Agent-4/R1-C5 (spec #272): runtime multiply-high.
                // Was: fell to the default Unsupported arm at
                // runtime (const-fold at compile time already
                // worked) -- now spec-exact: signed high word of
                // the i128 product; unsigned high word of the
                // u128 product of the 64-bit patterns, as i64 bits.
                MulHi64|UMulHi64=>{
                    if args.len()!=2{return Err(EvalError::Arity);}
                    let a=int(expression(&args[0],env,p,fuel,depth,obs,heap)?)?;
                    let b=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    Value::Int(if matches!(func,MulHi64){((a as i128*b as i128)>>64) as i64}else{(((a as u64 as u128)*(b as u64 as u128))>>64) as u64 as i64})
                },
                // Agent-4/R2 (D-R2-ARITH-2, catalog src/std_catalog.rs):
                // two's-complement wrapping and i64-saturating add/sub/mul
                // -- the StdCall forms the @wrap_*/@overflow_*/@sat_*
                // frontend lowering emits at runtime (was: default
                // Unsupported on every runtime shape; const operands
                // were folded by the frontend). Spec-exact i64 ops,
                // same semantics as StdFn::eval_comptime and native.
                WrappingAdd|WrappingMul|SaturatingAdd|SaturatingSub=>{
                    if args.len()!=2{return Err(EvalError::Arity);}
                    let a=int(expression(&args[0],env,p,fuel,depth,obs,heap)?)?;
                    let b=int(expression(&args[1],env,p,fuel,depth,obs,heap)?)?;
                    Value::Int(match func{
                        WrappingAdd=>a.wrapping_add(b),
                        WrappingMul=>a.wrapping_mul(b),
                        SaturatingAdd=>a.saturating_add(b),
                        _=>a.saturating_sub(b),
                    })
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
            // SRET: direct SretBorrow(Var(slot)) args denote caller
            // backing slots; after a successful return, materialize the
            // callee-written fields into those slots as Arrays (the
            // StructLit/FieldLoad copy pattern reads them from there).
            let sret_slots: Vec<Option<usize>> = args.iter().map(|a| match a {
                SirExpr::StdCall{func,args} if matches!(func,crate::stdlib::StdFn::SretBorrow) && args.len()==1 => match &args[0] { SirExpr::Var(slot)=>Some(*slot), _=>None },
                _=>None,
            }).collect();
            // &mut-arraymaterializationmut-array materialization slots: direct SliceFromArray(Var(slot),_)
            // args are copied into a fresh heap backing store by the
            // SliceFromArray arm; after a successful return, copy the
            // (possibly mutated) words back into the caller array slot.
            let slice_slots: Vec<Option<usize>> = args.iter().map(|a| match a {
                SirExpr::StdCall{func,args} if matches!(func,crate::stdlib::StdFn::SliceFromArray) && args.len()==2 => match &args[0] { SirExpr::Var(slot)=>Some(*slot), _=>None },
                _=>None,
            }).collect();
            let av=args.iter().map(|a| expression(a,env,p,fuel,depth,obs,heap)).collect::<Result<Vec<_>,_>>()?;
            // D2 (Agent-4): callee body base = Call node depth-1
            // (was +1, then +0): a call level must count exactly
            // like one statement-nesting level in the shared
            // lineage, so nested-call and if boundaries both
            // land on the verifier numbers (255 ok / 256 RL)
            // while true call chains still accumulate +1/level
            // (statements() owns the +1 per frame).
            let ret=evaluate_at_depth(p,func_name,&av,fuel,depth-1,obs,heap)?;
            for (slot_opt,arg_val) in sret_slots.iter().zip(av.iter()) {
                if let Some(slot)=slot_opt {
                    let Value::Heap(id)=arg_val else { return Err(EvalError::Type) };
                    let words=heap.sret_take(*id)?;
                    write(env,*slot,Value::Array(words))?;
                }
            }
            for (slot_opt,arg_val) in slice_slots.iter().zip(av.iter()) {
                if let Some(slot)=slot_opt {
                    let Value::Slice { buffer, .. }=arg_val else { return Err(EvalError::Type) };
                    copy_back_array(env,*slot,*buffer,heap)?;
                }
            }
            ret
        }
        StructLit { fields,.. }=>{
            let mut out=Vec::with_capacity(fields.len());
            for f in fields { out.push(expression(f,env,p,fuel,depth,obs,heap)?); }
            Value::Array(out)
        },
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
        // Class-C scalar forms (F2): semantics mirror the capsule oracle
        // (`trust::eval_expr`), so the two oracles cover the same SIR.
        // Evaluator slice 1: Div/Rem/Index/SliceGet/SliceSet error
        // identically in both (ZeroDivisor/Overflow/Bounds), Select and
        // SafeGetOr are lazy in both, SafeDiv is total in both.
        // RuntimeDivMagic remains deliberately totalized in both
        // (d==0 -> 0, MIN/-1 wraps; pinned below).
        Popcnt(a)=>Value::Int(i64::from((int(expression(a,env,p,fuel,depth,obs,heap)?)? as u64).count_ones())),
        Tzcnt(a)=>Value::Int(i64::from((int(expression(a,env,p,fuel,depth,obs,heap)?)? as u64).trailing_zeros())),
        Lzcnt(a)=>Value::Int(i64::from((int(expression(a,env,p,fuel,depth,obs,heap)?)? as u64).leading_zeros())),
        Bswap(a)=>Value::Int((int(expression(a,env,p,fuel,depth,obs,heap)?)? as u64).swap_bytes() as i64),
        Blsr(a)=>{let v=int(expression(a,env,p,fuel,depth,obs,heap)?)?;Value::Int(v&v.wrapping_sub(1))},
        Blsi(a)=>{let v=int(expression(a,env,p,fuel,depth,obs,heap)?)?;Value::Int(v&v.wrapping_neg())},
        AndNot(a,b)=>{let av=int(expression(a,env,p,fuel,depth,obs,heap)?)?;let bv=int(expression(b,env,p,fuel,depth,obs,heap)?)?;Value::Int((!av)&bv)},
        Rotl(a,b)=>{let av=int(expression(a,env,p,fuel,depth,obs,heap)?)? as u64;let bv=int(expression(b,env,p,fuel,depth,obs,heap)?)? as u32;Value::Int(av.rotate_left(bv&63) as i64)},
        Rotr(a,b)=>{let av=int(expression(a,env,p,fuel,depth,obs,heap)?)? as u64;let bv=int(expression(b,env,p,fuel,depth,obs,heap)?)? as u32;Value::Int(av.rotate_right(bv&63) as i64)},
        Abs(a)=>Value::Int(int(expression(a,env,p,fuel,depth,obs,heap)?)?.wrapping_abs()),
        Min(a,b)=>Value::Int(int(expression(a,env,p,fuel,depth,obs,heap)?)?.min(int(expression(b,env,p,fuel,depth,obs,heap)?)?)),
        Max(a,b)=>Value::Int(int(expression(a,env,p,fuel,depth,obs,heap)?)?.max(int(expression(b,env,p,fuel,depth,obs,heap)?)?)),
        Clamp(x,lo,hi)=>{let xv=int(expression(x,env,p,fuel,depth,obs,heap)?)?;let lv=int(expression(lo,env,p,fuel,depth,obs,heap)?)?;let hv=int(expression(hi,env,p,fuel,depth,obs,heap)?)?;Value::Int(xv.max(lv).min(hv))},
        Lea { base, index, scale, disp }=>{
            let bv=match base { Some(b)=>int(expression(b,env,p,fuel,depth,obs,heap)?)?, None=>0 };
            let iv=int(expression(index,env,p,fuel,depth,obs,heap)?)?;
            Value::Int(bv.wrapping_add(iv.wrapping_mul(i64::from(*scale))).wrapping_add(i64::from(*disp)))
        },
        RuntimeDivMagic { dividend, divisor, .. }=>{
            // The node's meaning is signed division; the mul/shift slots are
            // the preheader encoding (proven separately by the magic-triple
            // verifier), not part of expression semantics. Totalized like
            // the capsule oracle: d==0 yields 0.
            let n=int(expression(dividend,env,p,fuel,depth,obs,heap)?)?;
            let d=int(expression(divisor,env,p,fuel,depth,obs,heap)?)?;
            Value::Int(if d!=0 { n.wrapping_div(d) } else { 0 })
        },
        ClosedFormLinearSum { start, end, coeff_a, coeff_b }=>{
            let s=int(expression(start,env,p,fuel,depth,obs,heap)?)?;
            let e=int(expression(end,env,p,fuel,depth,obs,heap)?)?;
            if e<=s { Value::Int(0) } else {
                let cnt=i128::from(e)-i128::from(s);
                let sum_i=cnt.wrapping_mul(i128::from(s)+i128::from(e)-1)/2;
                Value::Int(sum_i.wrapping_mul(i128::from(*coeff_a)).wrapping_add(cnt.wrapping_mul(i128::from(*coeff_b))) as i64)
            }
        },
        ClosedFormSquareSum { end }=>{
            let e=int(expression(end,env,p,fuel,depth,obs,heap)?)?;
            if e<=1 { Value::Int(0) } else { let n=e as i128; Value::Int((n.wrapping_mul(n-1).wrapping_mul(2*n-1)/6) as i64) }
        },
        ClosedFormXorZeroToN { end }=>{
            let e=int(expression(end,env,p,fuel,depth,obs,heap)?)?;
            if e<=0 { Value::Int(0) } else {
                let m=e-1;
                Value::Int(match m&3 { 0=>m, 1=>1, 2=>m+1, _=>0 })
            }
        },
        ParReduce { iter_slot, start, end, init, op, body_expr }=>{
            let s=int(expression(start,env,p,fuel,depth,obs,heap)?)?;
            let e=int(expression(end,env,p,fuel,depth,obs,heap)?)?;
            let mut acc=int(expression(init,env,p,fuel,depth,obs,heap)?)?;
            // Same trip cap as the capsule oracle; there it returns the
            // partial accumulator with fuel voided — here the honest
            // mapping is a fuel failure (inconclusive, never fabricated).
            if e.saturating_sub(s)>100_000 { return Err(EvalError::Fuel); }
            for iv in s..e {
                write(env,*iter_slot,Value::Int(iv))?;
                let val=int(expression(body_expr,env,p,fuel,depth,obs,heap)?)?;
                acc=match op {
                    ReduceOp::Add=>acc.wrapping_add(val),ReduceOp::Mul=>acc.wrapping_mul(val),
                    ReduceOp::BitXor=>acc^val,ReduceOp::BitAnd=>acc&val,ReduceOp::BitOr=>acc|val,
                    ReduceOp::Min=>acc.min(val),ReduceOp::Max=>acc.max(val),
                };
            }
            Value::Int(acc)
        },
        FieldLoad { base_slot, offset_slots }=>match read(env,*base_slot)? {
            Value::Array(elems)=>elems.get(*offset_slots).cloned().ok_or(EvalError::Bounds)?,
            Value::Int(v)=>Value::Int(v),
            _=>return Err(EvalError::Type),
        },
        _=>return Err(EvalError::Unsupported)
    })
}
enum Flow { Next,Return(Value),Break,Continue }
fn statements(ss:&[SirStmt],env:&mut [Option<Value>],p:&CompiledProgram,fuel:&mut usize,depth:usize,obs:&mut Vec<Observation>,heap:&mut HeapState)->Result<Flow,EvalError> {
    // D2 (Agent-4): statement-nesting ceiling aligned to
    // canon (if-nesting boundary 255 ok / 256 exceeds =
    // verifier). Was >=64 (boundary 62).
    if depth>=256 { return Err(EvalError::ResourceLimit); }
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
                // End evaluated exactly once, after start, before the loop
                // (cached) -- audit finding 4. Re-evaluating per iteration
                // would observe body mutations of the end expression.
                let e=int(expression(end,env,p,fuel,depth,obs,heap)?)?;
                loop {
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

/// Evaluate one expression against a caller-supplied slot environment
/// (the expression-level sibling of `evaluate_region`). The environment
/// length must cover every slot the expression reads; slots it writes
/// (ParReduce iterator) must exist. Used by the F2 parity grid to pin
/// `expression` against the capsule oracle (`trust::eval_expr`).
pub fn evaluate_expression(p:&CompiledProgram,e:&SirExpr,env:&mut [Option<Value>],fuel:&mut usize)->ExecutionRecord {
    let budget=*fuel;
    let mut observations=Vec::new();
    let mut heap=HeapState::new(p.strings.len());
    let outcome=expression(e,env,p,fuel,0,&mut observations,&mut heap);
    ExecutionRecord { outcome, observations, fuel_used:budget.saturating_sub(*fuel) }
}

#[cfg(test)]
mod parity_tests {
    use super::*;
    use crate::trust::InterpVal;
    use std::collections::HashMap;

    const POOL: [i64; 22] = [
        0, 1, -1, 2, -2, 3, 7, -8, 16, 63, 64, 100, -100, 255, 4096, 1 << 40,
        i64::MAX, i64::MIN, i64::MAX - 1, 0x5555_5555_5555_5555, -987_654_321, 123_456_789,
    ];
    const ARR: [i64; 5] = [10, -20, 30, -40, 50];

    fn bx(e: SirExpr) -> Box<SirExpr> { Box::new(e) }
    fn v(s: usize) -> SirExpr { SirExpr::Var(s) }
    fn i(n: i64) -> SirExpr { SirExpr::Int(n) }
    fn bin(op: BinOp, l: SirExpr, r: SirExpr) -> SirExpr {
        SirExpr::Binary { op, lhs: bx(l), rhs: bx(r), lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64() }
    }

    fn prog() -> CompiledProgram {
        let inc = SirFunc {
            name: "inc".into(),
            params: vec![("x".into(), Type::int(), 0)],
            ret_ty: Type::int(),
            is_pure: true,
            is_async: false,
            locals: vec![LocalSlot { name: "x".into(), ty: Type::int(), qword_count: 1 }],
            body: vec![SirStmt::Return(Some(bin(BinOp::Add, v(0), i(1))))],
            span: crate::span::Span::new(0, 0),
        };
        CompiledProgram { funcs: vec![inc], strings: vec![], structs: vec![], enums: vec![], report: SuperoptReport::default() }
    }

    fn templates() -> Vec<(&'static str, SirExpr)> {
        use SirExpr::*;
        vec![
            ("popcnt", Popcnt(bx(v(0)))),
            ("tzcnt", Tzcnt(bx(v(0)))),
            ("lzcnt", Lzcnt(bx(v(0)))),
            ("bswap", Bswap(bx(v(0)))),
            ("blsr", Blsr(bx(v(0)))),
            ("blsi", Blsi(bx(v(0)))),
            ("abs", Abs(bx(v(0)))),
            ("rotl", Rotl(bx(v(0)), bx(v(1)))),
            ("rotr", Rotr(bx(v(0)), bx(v(1)))),
            ("andnot", AndNot(bx(v(0)), bx(v(1)))),
            ("min", Min(bx(v(0)), bx(v(1)))),
            ("max", Max(bx(v(0)), bx(v(1)))),
            ("clamp", Clamp(bx(v(0)), bx(v(1)), bx(v(2)))),
            ("lea_base", Lea { base: Some(bx(v(0))), index: bx(v(1)), scale: 4, disp: -8 }),
            ("lea_nobase", Lea { base: None, index: bx(v(0)), scale: 8, disp: 16 }),
            ("lea_const_base", Lea { base: Some(bx(i(3))), index: bx(v(2)), scale: 1, disp: 0 }),
            ("divmagic", RuntimeDivMagic { dividend: bx(v(0)), divisor: bx(v(1)), mul_slot: 90, shift_slot: 91 }),
            ("cf_linear", ClosedFormLinearSum { start: bx(v(1)), end: bx(v(0)), coeff_a: 3, coeff_b: -2 }),
            ("cf_square", ClosedFormSquareSum { end: bx(v(0)) }),
            ("cf_xor", ClosedFormXorZeroToN { end: bx(v(0)) }),
            ("fieldload_arr", FieldLoad { base_slot: 3, offset_slots: 2 }),
            ("fieldload_scalar", FieldLoad { base_slot: 0, offset_slots: 5 }),
            ("index_arr", Index { base_slot: 3, idx: bx(v(1)), elem_size: 8 }),
            ("safebet", SafeGetOr { base_slot: 3, len: 5, idx: bx(v(1)), fallback: bx(i(-777)) }),
            ("call_inc", Call { func_name: "inc".into(), args: vec![v(0)] }),
            ("select_cmp", Select { cond: bx(bin(BinOp::Lt, v(0), v(1))), then_val: bx(Popcnt(bx(v(0)))), else_val: bx(Bswap(bx(v(1)))) }),
            ("comp_xor_popcnt", Popcnt(bx(bin(BinOp::BitXor, v(0), v(1))))),
            ("comp_rot_min_abs", Min(bx(Rotl(bx(v(0)), bx(v(1)))), bx(Abs(bx(v(2)))))),
            ("sub_wrap", bin(BinOp::Sub, v(0), v(1))),
            ("parreduce_add", ParReduce { iter_slot: 2, start: bx(i(0)), end: bx(i(6)), init: bx(v(0)), op: ReduceOp::Add, body_expr: bx(bin(BinOp::Add, v(2), v(1))) }),
            ("parreduce_mul_bswap", ParReduce { iter_slot: 2, start: bx(i(1)), end: bx(i(5)), init: bx(i(1)), op: ReduceOp::Mul, body_expr: bx(Bswap(bx(v(2)))) }),
            ("parreduce_xor_min", ParReduce { iter_slot: 2, start: bx(i(-2)), end: bx(i(4)), init: bx(v(1)), op: ReduceOp::BitXor, body_expr: bx(Min(bx(v(2)), bx(v(0)))) }),
        ]
    }

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 11
        }
        fn pick(&mut self) -> i64 { POOL[(self.next() % POOL.len() as u64) as usize] }
    }

    /// One parity case. Returns Some(reference value) when the reference
    /// oracle produced a scalar (the case is then fully checked against
    /// `trust::eval_expr`); None when the reference is inconclusive
    /// (fuel/bounds/type) and no agreement is claimed.
    fn run_case(p: &CompiledProgram, fmap: &HashMap<&str, &SirFunc>, name: &str, e: &SirExpr, vals: [i64; 3]) -> Option<i64> {
        let mut env: Vec<Option<Value>> = vec![
            Some(Value::Int(vals[0])),
            Some(Value::Int(vals[1])),
            Some(Value::Int(vals[2])),
            Some(Value::Array(ARR.iter().map(|&x| Value::Int(x)).collect())),
        ];
        let rec = evaluate_expression(p, e, &mut env, &mut 1_000_000);
        let want = match &rec.outcome {
            Ok(Value::Int(x)) => *x,
            Ok(Value::Bool(b)) => i64::from(*b),
            _ => return None,
        };
        let mut slots: Vec<InterpVal> = vec![
            InterpVal::Scalar(vals[0]),
            InterpVal::Scalar(vals[1]),
            InterpVal::Scalar(vals[2]),
            InterpVal::Array(ARR.to_vec()),
        ];
        let mut steps = 1_000_000usize;
        let mut stdout = String::new();
        // Evaluator slice 1: trust::eval_expr now errors on trapping
        // forms instead of totalizing to 0. This helper only runs when
        // the reference produced a scalar, so a trust error here is a
        // genuine parity break, not an inconclusive case.
        let got = crate::trust::eval_expr(e, &mut slots, fmap, &p.strings, &mut stdout, &mut steps)
            .unwrap_or_else(|e| panic!("trust eval error {e:?} on {name} with env {vals:?} (reference gave {want})"));
        assert_eq!(got, want, "parity mismatch on {name} with env {vals:?}");
        Some(want)
    }

    #[test]
    fn f2_parity_grid() {
        let p = prog();
        let fmap: HashMap<&str, &SirFunc> = p.funcs.iter().map(|f| (f.name.as_str(), f)).collect();
        let mut lcg = Lcg(0x9E37_79B9_7F4A_7C15);
        let mut total_compared = 0usize;
        for (name, e) in templates() {
            let mut ok = 0usize;
            for _ in 0..300 {
                let vals = [lcg.pick(), lcg.pick(), lcg.pick()];
                if run_case(&p, &fmap, name, &e, vals).is_some() { ok += 1; }
            }
            assert!(ok >= 30, "template {name} produced only {ok} comparable cases (arm dead?)");
            total_compared += ok;
        }
        assert!(total_compared >= 4000, "parity grid compared only {total_compared} cases");
    }

    #[test]
    fn f2_parity_dedicated_edges() {
        let p = prog();
        let fmap: HashMap<&str, &SirFunc> = p.funcs.iter().map(|f| (f.name.as_str(), f)).collect();
        let owned = templates();
        let by_name: HashMap<&str, &SirExpr> = owned.iter().map(|(n, e)| (*n, e)).collect();
        // RuntimeDivMagic totalization edges: (MIN,-1) wraps, d==0 yields 0.
        let dm = by_name["divmagic"];
        assert_eq!(run_case(&p, &fmap, "divmagic-min-neg1", dm, [i64::MIN, -1, 0]), Some(i64::MIN));
        assert_eq!(run_case(&p, &fmap, "divmagic-zero", dm, [42, 0, 0]), Some(0));
        assert_eq!(run_case(&p, &fmap, "divmagic-neg", dm, [-100, 3, 0]), Some(-33));
        // ClosedFormLinearSum across the full i64 span (i128 count).
        let cf = by_name["cf_linear"];
        assert!(run_case(&p, &fmap, "cf_linear-full-span", cf, [i64::MAX, i64::MIN, 0]).is_some());
        // Variable-bound ParReduce over small dedicated ranges.
        let pr = SirExpr::ParReduce {
            iter_slot: 2, start: bx(i(0)), end: bx(v(1)), init: bx(v(0)),
            op: ReduceOp::Add, body_expr: bx(bin(BinOp::Add, v(2), v(1))),
        };
        for &end in &[0i64, 1, 2, 5, 17, -4] {
            for &v0 in &[0i64, 3, -7] {
                assert_eq!(run_case(&p, &fmap, "parreduce_var_end", &pr, [v0, end, 0]).is_some(), true,
                    "parreduce end={end} v0={v0} must be comparable");
            }
        }
        // Oversized ParReduce range: reference must refuse with Fuel.
        let big = SirExpr::ParReduce {
            iter_slot: 2, start: bx(i(0)), end: bx(i(200_000)), init: bx(i(0)),
            op: ReduceOp::Add, body_expr: bx(v(2)),
        };
        let mut env: Vec<Option<Value>> = vec![Some(Value::Int(0)), Some(Value::Int(0)), Some(Value::Int(0)), Some(Value::Array(vec![Value::Int(1)]))];
        let rec = evaluate_expression(&p, &big, &mut env, &mut 1_000_000);
        assert_eq!(rec.outcome, Err(EvalError::Fuel));
    }
}
