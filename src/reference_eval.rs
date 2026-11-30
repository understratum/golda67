//! Independent scalar SIR oracle for differential migration tests. Deliberately
//! excludes heap, I/O, floats, intrinsics and aggregates: unsupported is an error.
use crate::ast::*;

#[derive(Debug,Clone,PartialEq,Eq)]
pub enum Value { Int(i64), Bool(bool), Void }
#[derive(Debug,Clone,PartialEq,Eq)]
pub enum EvalError { Unsupported, Uninitialized, Type, Bounds, ZeroDivisor, Overflow, Fuel, MissingFunction, Arity }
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
    evaluate_at_depth(p,name,args,fuel,0)
}
fn evaluate_at_depth(p:&CompiledProgram,name:&str,args:&[Value],fuel:&mut usize,depth:usize)->Result<Value,EvalError> {
    if depth>=64 { return Err(EvalError::Fuel); }
    tick(fuel)?;
    let f=p.funcs.iter().find(|f| f.name==name).ok_or(EvalError::MissingFunction)?;
    if f.params.len()!=args.len() { return Err(EvalError::Arity); }
    let mut env=vec![None;f.locals.len()];
    for ((_,ty,s),v) in f.params.iter().zip(args) {
        value_type(v,ty)?;
        write(&mut env,*s,v.clone())?;
    }
    match statements(&f.body,&mut env,p,fuel,depth)? {
        Flow::Return(v)=> { value_type(&v,&f.ret_ty)?; Ok(v) },
        _=>Err(EvalError::Unsupported)
    }
}
fn value_type(v:&Value,t:&Type)->Result<(),EvalError> {
    match (v,t) {
        (Value::Int(_),Type::Int(_))|(Value::Bool(_),Type::Bool)|(Value::Void,Type::Void)=>Ok(()),
        (_,Type::Int(_)|Type::Bool|Type::Void)=>Err(EvalError::Type),
        _=>Err(EvalError::Unsupported),
    }
}
fn expression(e:&SirExpr,env:&mut [Option<Value>],p:&CompiledProgram,fuel:&mut usize,depth:usize)->Result<Value,EvalError> {
    tick(fuel)?;
    use SirExpr::*;
    Ok(match e {
        Int(i)=>Value::Int(*i), Bool(b)=>Value::Bool(*b), Var(s)=>read(env,*s)?,
        Unary { op,expr }=> {
            let v=expression(expr,env,p,fuel,depth)?;
            match op { UnaryOp::Neg=>Value::Int(int(v)?.wrapping_neg()), UnaryOp::BitNot=>Value::Int(!int(v)?), UnaryOp::Not=>Value::Bool(!boolean(v)?) }
        }
        Binary { op,lhs,rhs,.. }=> {
            let a=expression(lhs,env,p,fuel,depth)?;
            if *op==BinOp::And && !boolean(a.clone())? { return Ok(Value::Bool(false)); }
            if *op==BinOp::Or && boolean(a.clone())? { return Ok(Value::Bool(true)); }
            let b=expression(rhs,env,p,fuel,depth)?;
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
        Select { cond,then_val,else_val }=>if boolean(expression(cond,env,p,fuel,depth)?)? { expression(then_val,env,p,fuel,depth)? } else { expression(else_val,env,p,fuel,depth)? },
        Call { func_name,args }=> {
            let av=args.iter().map(|a| expression(a,env,p,fuel,depth)).collect::<Result<Vec<_>,_>>()?;
            evaluate_at_depth(p,func_name,&av,fuel,depth+1)?
        }
        _=>return Err(EvalError::Unsupported)
    })
}
enum Flow { Next,Return(Value),Break,Continue }
fn statements(ss:&[SirStmt],env:&mut [Option<Value>],p:&CompiledProgram,fuel:&mut usize,depth:usize)->Result<Flow,EvalError> {
    for s in ss {
        tick(fuel)?;
        match s {
            SirStmt::Let { slot,init }|SirStmt::Assign { slot,val:init }=> { let v=expression(init,env,p,fuel,depth)?; write(env,*slot,v)?; }
            SirStmt::Expr(e)=> { expression(e,env,p,fuel,depth)?; }
            SirStmt::Return(e)=>return Ok(Flow::Return(if let Some(e)=e { expression(e,env,p,fuel,depth)? } else { Value::Void })),
            SirStmt::Break=>return Ok(Flow::Break),SirStmt::Continue=>return Ok(Flow::Continue),
            SirStmt::If { cond,then_body,else_body }=> {
                let b=if boolean(expression(cond,env,p,fuel,depth)?)? { then_body } else { else_body };
                let flow=statements(b,env,p,fuel,depth)?;
                if !matches!(flow,Flow::Next) { return Ok(flow); }
            }
            SirStmt::While { cond,body }=> {
                while boolean(expression(cond,env,p,fuel,depth)?)? {
                    match statements(body,env,p,fuel,depth)? { Flow::Return(v)=>return Ok(Flow::Return(v)), Flow::Break=>break, _=>{} }
                }
            }
            _=>return Err(EvalError::Unsupported)
        }
    }
    Ok(Flow::Next)
}
