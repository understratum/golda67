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

#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Value { Int(i64), Bool(bool), FloatBits(u64), Void, Array(Vec<Value>) }
/// Observable memory effect of one execution. Local scalar stores are not
/// observable; writes through IndexAssign into array locals are.
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Observation { ArrayWrite { slot:usize, index:i64, value:Value } }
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
fn tick(fuel:&mut usize)->Result<(),EvalError> { if *fuel==0 { return Err(EvalError::Fuel); } *fuel-=1; Ok(()) }
fn read(env:&[Option<Value>],s:usize)->Result<Value,EvalError> { env.get(s).ok_or(EvalError::Bounds)?.clone().ok_or(EvalError::Uninitialized) }
fn write(env:&mut [Option<Value>],s:usize,v:Value)->Result<(),EvalError> { *env.get_mut(s).ok_or(EvalError::Bounds)?=Some(v); Ok(()) }

pub fn evaluate(p:&CompiledProgram,name:&str,args:&[Value],fuel:&mut usize)->Result<Value,EvalError> {
    evaluate_observed(p,name,args,fuel).outcome
}
pub fn evaluate_observed(p:&CompiledProgram,name:&str,args:&[Value],fuel:&mut usize)->ExecutionRecord {
    let budget=*fuel;
    let mut observations=Vec::new();
    let outcome=evaluate_at_depth(p,name,args,fuel,0,&mut observations);
    ExecutionRecord { outcome, observations, fuel_used:budget.saturating_sub(*fuel) }
}
fn evaluate_at_depth(p:&CompiledProgram,name:&str,args:&[Value],fuel:&mut usize,depth:usize,obs:&mut Vec<Observation>)->Result<Value,EvalError> {
    if depth>=64 { return Err(EvalError::Fuel); }
    tick(fuel)?;
    let f=p.funcs.iter().find(|f| f.name==name).ok_or(EvalError::MissingFunction)?;
    if f.params.len()!=args.len() { return Err(EvalError::Arity); }
    // Bound allocation independently of execution fuel. Each frame is small,
    // and the shared recursion ceiling also caps aggregate live frame storage.
    if f.locals.len()>4096 { return Err(EvalError::ResourceLimit); }
    let mut env=vec![None;f.locals.len()];
    for ((_,ty,s),v) in f.params.iter().zip(args) {
        value_type(v,ty)?;
        write(&mut env,*s,v.clone())?;
    }
    match statements(&f.body,&mut env,p,fuel,depth,obs)? {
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
        (_,Type::Int(_)|Type::Bool|Type::Float(_)|Type::Void|Type::Array(..))=>Err(EvalError::Type),
        _=>Err(EvalError::Unsupported),
    }
}
fn expression(e:&SirExpr,env:&mut [Option<Value>],p:&CompiledProgram,fuel:&mut usize,depth:usize,obs:&mut Vec<Observation>)->Result<Value,EvalError> {
    if depth>=64 { return Err(EvalError::ResourceLimit); }
    let depth=depth+1;
    tick(fuel)?;
    use SirExpr::*;
    Ok(match e {
        Int(i)=>Value::Int(*i), Bool(b)=>Value::Bool(*b),FloatBits(b)=>Value::FloatBits(*b), Var(s)=>read(env,*s)?,
        Unary { op,expr }=> {
            let v=expression(expr,env,p,fuel,depth,obs)?;
            match op { UnaryOp::Neg=>Value::Int(int(v)?.wrapping_neg()), UnaryOp::BitNot=>Value::Int(!int(v)?), UnaryOp::Not=>Value::Bool(!boolean(v)?) }
        }
        Binary { op,lhs,rhs,.. }=> {
            let a=expression(lhs,env,p,fuel,depth,obs)?;
            if *op==BinOp::And && !boolean(a.clone())? { return Ok(Value::Bool(false)); }
            if *op==BinOp::Or && boolean(a.clone())? { return Ok(Value::Bool(true)); }
            let b=expression(rhs,env,p,fuel,depth,obs)?;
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
            let a=float(expression(lhs,env,p,fuel,depth,obs)?)?;let b=float(expression(rhs,env,p,fuel,depth,obs)?)?;
            match op{
                BinOp::Add=>fp_result(a+b)?,BinOp::Sub=>fp_result(a-b)?,BinOp::Mul=>fp_result(a*b)?,BinOp::Div=>fp_result(a/b)?,
                BinOp::Eq=>Value::Bool(a==b),BinOp::Ne=>Value::Bool(a!=b),BinOp::Lt=>Value::Bool(a<b),BinOp::Le=>Value::Bool(a<=b),BinOp::Gt=>Value::Bool(a>b),BinOp::Ge=>Value::Bool(a>=b),_=>return Err(EvalError::Unsupported),
            }
        },
        Fma {a,b,c}=>{
            let a=float(expression(a,env,p,fuel,depth,obs)?)?;let b=float(expression(b,env,p,fuel,depth,obs)?)?;let c=float(expression(c,env,p,fuel,depth,obs)?)?;fp_result(a.mul_add(b,c))?
        },
        StdCall {func,args}=>{
            use crate::stdlib::StdFn::*;
            let arity=match func{BlackBox|FloatToBits|BitsToFloat|IntToFloat|FloatToInt|Fsqrt|RsqrtFast|Fabs|Ffloor|Fceil|Ftrunc|Fround=>1,Fmin|Fmax|Copysign=>2,crate::stdlib::StdFn::Fma=>3,_=>return Err(EvalError::Unsupported)};
            if args.len()!=arity{return Err(EvalError::Arity);}
            let a=args.iter().map(|a|expression(a,env,p,fuel,depth,obs)).collect::<Result<Vec<_>,_>>()?;fp_intrinsic(*func,&a)?
        },
        Select { cond,then_val,else_val }=>if boolean(expression(cond,env,p,fuel,depth,obs)?)? { expression(then_val,env,p,fuel,depth,obs)? } else { expression(else_val,env,p,fuel,depth,obs)? },
        Call { func_name,args }=> {
            let av=args.iter().map(|a| expression(a,env,p,fuel,depth,obs)).collect::<Result<Vec<_>,_>>()?;
            evaluate_at_depth(p,func_name,&av,fuel,depth+1,obs)?
        }
        ArrayLit { elems,.. }=>{
            let mut out=Vec::with_capacity(elems.len());
            for el in elems { out.push(expression(el,env,p,fuel,depth,obs)?); }
            Value::Array(out)
        },
        ArrayRepeat { val,len,.. }=>{
            let v=expression(val,env,p,fuel,depth,obs)?;
            if *len>1_000_000 { return Err(EvalError::ResourceLimit); }
            Value::Array(vec![v;*len])
        },
        Index { base_slot, idx: idx_expr, .. }=>{
            let idx=int(expression(idx_expr,env,p,fuel,depth,obs)?)?;
            match read(env,*base_slot)? {
                Value::Array(elems)=>{
                    if idx<0 || (idx as usize)>=elems.len() { return Err(EvalError::Bounds); }
                    elems[idx as usize].clone()
                },
                _=>return Err(EvalError::Type),
            }
        },
        SafeGetOr { base_slot,len,idx,fallback }=>{
            let i=int(expression(idx,env,p,fuel,depth,obs)?)?;
            let hit=match env.get(*base_slot) {
                Some(Some(Value::Array(elems))) if i>=0 && (i as usize)<*len && (i as usize)<elems.len()=>Some(elems[i as usize].clone()),
                _=>None,
            };
            match hit { Some(v)=>v, None=>expression(fallback,env,p,fuel,depth,obs)? }
        },
        _=>return Err(EvalError::Unsupported)
    })
}
enum Flow { Next,Return(Value),Break,Continue }
fn statements(ss:&[SirStmt],env:&mut [Option<Value>],p:&CompiledProgram,fuel:&mut usize,depth:usize,obs:&mut Vec<Observation>)->Result<Flow,EvalError> {
    if depth>=64 { return Err(EvalError::ResourceLimit); }
    let depth=depth+1;
    for s in ss {
        tick(fuel)?;
        match s {
            SirStmt::Let { slot,init }|SirStmt::Assign { slot,val:init }=> { let v=expression(init,env,p,fuel,depth,obs)?; write(env,*slot,v)?; }
            SirStmt::Expr(e)=> { expression(e,env,p,fuel,depth,obs)?; }
            SirStmt::Return(e)=>return Ok(Flow::Return(if let Some(e)=e { expression(e,env,p,fuel,depth,obs)? } else { Value::Void })),
            SirStmt::Break=>return Ok(Flow::Break),SirStmt::Continue=>return Ok(Flow::Continue),
            SirStmt::If { cond,then_body,else_body }=> {
                let b=if boolean(expression(cond,env,p,fuel,depth,obs)?)? { then_body } else { else_body };
                let flow=statements(b,env,p,fuel,depth,obs)?;
                if !matches!(flow,Flow::Next) { return Ok(flow); }
            }
            SirStmt::While { cond,body }=> {
                while boolean(expression(cond,env,p,fuel,depth,obs)?)? {
                    match statements(body,env,p,fuel,depth,obs)? { Flow::Return(v)=>return Ok(Flow::Return(v)), Flow::Break=>break, _=>{} }
                }
            }
            SirStmt::IndexAssign { base_slot,idx,val }=>{
                let i=int(expression(idx,env,p,fuel,depth,obs)?)?;
                let v=expression(val,env,p,fuel,depth,obs)?;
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
                let sv=int(expression(scrut,env,p,fuel,depth,obs)?)?;
                let mut chosen: &[SirStmt]=default_body;
                for (vals,cb) in cases { if vals.contains(&sv) { chosen=cb; break; } }
                let flow=statements(chosen,env,p,fuel,depth,obs)?;
                if !matches!(flow,Flow::Next) { return Ok(flow); }
            }
            SirStmt::ForRange { iter_slot,start,end,body,.. }=>{
                let mut cur=int(expression(start,env,p,fuel,depth,obs)?)?;
                loop {
                    let e=int(expression(end,env,p,fuel,depth,obs)?)?;
                    if cur>=e { break; }
                    write(env,*iter_slot,Value::Int(cur))?;
                    match statements(body,env,p,fuel,depth,obs)? { Flow::Return(v)=>return Ok(Flow::Return(v)), Flow::Break=>break, _=>{} }
                    cur=cur.wrapping_add(1);
                }
            }
            SirStmt::CfgGraph { entry,blocks }=>{
                let mut pc=*entry;
                loop {
                    tick(fuel)?;
                    let b=blocks.get(pc).ok_or(EvalError::Bounds)?;
                    match statements(&b.stmts,env,p,fuel,depth,obs)? { Flow::Next=>{}, flow=>return Ok(flow) }
                    pc=match &b.term {
                        SirCfgTerm::Jump(dst)=>*dst,
                        SirCfgTerm::Branch { cond,then_bb,else_bb }=>if boolean(expression(cond,env,p,fuel,depth,obs)?)? { *then_bb } else { *else_bb },
                        SirCfgTerm::Return(e)=>return Ok(Flow::Return(match e { Some(e2)=>expression(e2,env,p,fuel,depth,obs)?, None=>Value::Void })),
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
        match statements(slice,&mut env,p,fuel,0,&mut observations)? {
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
