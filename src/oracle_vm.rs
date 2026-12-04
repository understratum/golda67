//! Independent, prepared scalar oracle. No production optimizer, CTFE, register
//! allocator or machine emitter is used. Preparation and execution use explicit
//! work/value/frame stacks. Unsupported operations are errors, never zero values.
//!
//! Fuel unit: one entered function, statement or expression, matching the tree
//! oracle's supported subset. Administrative bytecode instructions cost no fuel.
//! A prepared program is an owned snapshot; later source SIR edits cannot alter it.
use crate::ast::{BinOp, CompiledProgram, SirExpr, SirStmt, Type, UnaryOp};
use crate::reference_eval::{Comparison, EvalError, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub functions: usize,
    pub instructions: usize,
    pub preparation_tasks: usize,
    pub nesting: usize,
    pub locals_per_frame: usize,
    pub frames: usize,
    pub live_locals: usize,
    pub values: usize,
    pub symbol_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            functions: 4096, instructions: 1_000_000, preparation_tasks: 1_000_000,
            nesting: 256, locals_per_frame: 4096, frames: 64,
            live_locals: 64 * 4096, values: 65_536, symbol_bytes: 1024 * 1024,
        }
    }
}
#[derive(Debug, Clone, Copy)]
enum Ty { Int, Bool, Float, Void, Unsupported }
impl Ty {
    fn from_sir(t: &Type) -> Self {
        match t { Type::Int(_) => Self::Int, Type::Bool => Self::Bool,Type::Float(_) => Self::Float, Type::Void => Self::Void, _ => Self::Unsupported }
    }
    fn check(self, v: &Value) -> Result<(), EvalError> {
        match (self, v) {
            (Self::Int, Value::Int(_)) | (Self::Bool, Value::Bool(_)) | (Self::Float,Value::FloatBits(_)) | (Self::Void, Value::Void) => Ok(()),
            (Self::Unsupported, _) => Err(EvalError::Unsupported),
            _ => Err(EvalError::Type),
        }
    }
}
#[derive(Debug)]
enum Op {
    Tick, Nop, Const(Value), Load(usize), Store(usize), Drop,
    Unary(UnaryOp), Binary(BinOp), FloatBinary(BinOp), Fma, FpIntrinsic(crate::stdlib::StdFn,usize), CheckBool,
    Jump(usize), BranchFalse(usize), ShortCircuit { is_or: bool, target: usize },
    Call { function: usize, arguments: usize }, Return, Fail(EvalError),
}
#[derive(Debug)]
struct Instruction { fuel: usize, op: Op }
#[derive(Debug)]
struct Function {
    code: Vec<Instruction>, params: Vec<(Ty, usize)>, ret: Ty, locals: usize,
}
#[derive(Debug)]
pub struct PreparedProgram {
    functions: Vec<Function>, names: HashMap<String, usize>, limits: Limits,
}
#[derive(Default)]
pub struct Scratch {
    values: Vec<Value>, locals: Vec<Option<Value>>, frames: Vec<Frame>,
}
struct Frame { function: usize, pc: usize, locals_base: usize, values_base: usize }

enum Task<'a> {
    Expr(&'a SirExpr, usize),
    Stmt(&'a SirStmt, usize, Option<(usize, usize)>), // break, continue labels
    Emit(Op), Label(usize),
}
struct Builder<'a> {
    tasks: Vec<Task<'a>>, code: Vec<Instruction>, pending_fuel: usize, labels: Vec<Option<usize>>,
    names: &'a HashMap<String, usize>, limits: Limits, remaining: &'a mut usize,
}
impl<'a> Builder<'a> {
    fn label(&mut self) -> Result<usize, EvalError> {
        if self.labels.len() >= self.limits.instructions { return Err(EvalError::ResourceLimit); }
        let id = self.labels.len(); self.labels.push(None); Ok(id)
    }
    fn emit(&mut self, op: Op) -> Result<(), EvalError> {
        if *self.remaining == 0 { return Err(EvalError::ResourceLimit); }
        *self.remaining -= 1;
        if matches!(op, Op::Tick) {
            self.pending_fuel = self.pending_fuel.checked_add(1).ok_or(EvalError::ResourceLimit)?;
        } else {
            self.code.push(Instruction { fuel: self.pending_fuel, op });
            self.pending_fuel = 0;
        }
        Ok(())
    }
    fn body(&mut self, ss: &'a [SirStmt], depth: usize, loops: Option<(usize, usize)>) -> Result<(), EvalError> {
        self.room(ss.len())?;
        self.tasks.extend(ss.iter().rev().map(|s| Task::Stmt(s, depth, loops))); Ok(())
    }
    fn task(&mut self, task: Task<'a>) -> Result<(), EvalError> {
        self.room(1)?; self.tasks.push(task); Ok(())
    }
    fn room(&self, n: usize) -> Result<(), EvalError> {
        if n > self.limits.preparation_tasks.saturating_sub(self.tasks.len()) { Err(EvalError::ResourceLimit) } else { Ok(()) }
    }
    fn build(mut self, body: &'a [SirStmt]) -> Result<Vec<Instruction>, EvalError> {
        self.body(body, 0, None)?;
        while let Some(task) = self.tasks.pop() {
            // Every expansion is bounded before allocating its children.
            match task {
                Task::Emit(op) => self.emit(op)?,
                Task::Label(id) => {
                    // Charge work preceding a label only on fallthrough, not
                    // again on a backedge that lands on this label.
                    if self.pending_fuel != 0 { self.emit(Op::Nop)?; }
                    self.labels[id] = Some(self.code.len());
                }
                Task::Expr(e, depth) => {
                    if depth > self.limits.nesting { return Err(EvalError::ResourceLimit); }
                    self.emit(Op::Tick)?;
                    let next = depth + 1;
                    match e {
                        SirExpr::Int(v) => self.emit(Op::Const(Value::Int(*v)))?,
                        SirExpr::FloatBits(v) => self.emit(Op::Const(Value::FloatBits(*v)))?,
                        SirExpr::Bool(v) => self.emit(Op::Const(Value::Bool(*v)))?,
                        SirExpr::Var(s) => self.emit(Op::Load(*s))?,
                        SirExpr::Unary { op, expr } => {
                            self.task(Task::Emit(Op::Unary(*op)))?;
                            self.task(Task::Expr(expr, next))?;
                        }
                        SirExpr::Binary { op, lhs, rhs, .. } => {
                            if matches!(op, BinOp::And | BinOp::Or) {
                                let end = self.label()?;
                                self.task(Task::Label(end))?;
                                self.task(Task::Emit(Op::CheckBool))?;
                                self.task(Task::Expr(rhs, next))?;
                                self.task(Task::Emit(Op::ShortCircuit { is_or: *op == BinOp::Or, target: end }))?;
                                self.task(Task::Expr(lhs, next))?;
                            } else {
                                self.task(Task::Emit(Op::Binary(*op)))?;
                                self.task(Task::Expr(rhs, next))?;
                                self.task(Task::Expr(lhs, next))?;
                            }
                        }
                        SirExpr::FloatBin {op,lhs,rhs,..}=>{
                            self.task(Task::Emit(Op::FloatBinary(*op)))?;self.task(Task::Expr(rhs,next))?;self.task(Task::Expr(lhs,next))?;
                        },
                        SirExpr::Fma {a,b,c}=>{self.task(Task::Emit(Op::Fma))?;self.task(Task::Expr(c,next))?;self.task(Task::Expr(b,next))?;self.task(Task::Expr(a,next))?;},
                        SirExpr::StdCall {func,args}=>{
                            if let Some(arity)=fp_arity(*func){
                                if args.len()!=arity{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                self.task(Task::Emit(Op::FpIntrinsic(*func,arity)))?;for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                            }else{self.emit(Op::Fail(EvalError::Unsupported))?;}
                        },
                        SirExpr::Select { cond, then_val, else_val } => {
                            let other = self.label()?; let end = self.label()?;
                            self.task(Task::Label(end))?;
                            self.task(Task::Expr(else_val, next))?;
                            self.task(Task::Label(other))?;
                            self.task(Task::Emit(Op::Jump(end)))?;
                            self.task(Task::Expr(then_val, next))?;
                            self.task(Task::Emit(Op::BranchFalse(other)))?;
                            self.task(Task::Expr(cond, next))?;
                        }
                        SirExpr::Call { func_name, args } => {
                            self.room(args.len().saturating_add(1))?;
                            self.task(Task::Emit(match self.names.get(func_name) {
                                Some(&function) => Op::Call { function, arguments: args.len() },
                                None => Op::Fail(EvalError::MissingFunction),
                            }))?;
                            if !self.names.contains_key(func_name) { self.task(Task::Emit(Op::Tick))?; }
                            self.room(args.len())?;
                            self.tasks.extend(args.iter().rev().map(|e| Task::Expr(e, next)));
                        }
                        _ => self.emit(Op::Fail(EvalError::Unsupported))?,
                    }
                }
                Task::Stmt(s, depth, loops) => {
                    if depth > self.limits.nesting { return Err(EvalError::ResourceLimit); }
                    self.emit(Op::Tick)?;
                    let next = depth + 1;
                    match s {
                        SirStmt::Let { slot, init } | SirStmt::Assign { slot, val: init } => {
                            self.task(Task::Emit(Op::Store(*slot)))?;
                            self.task(Task::Expr(init, next))?;
                        }
                        SirStmt::Expr(e) => {
                            self.task(Task::Emit(Op::Drop))?; self.task(Task::Expr(e, next))?;
                        }
                        SirStmt::Return(e) => {
                            self.task(Task::Emit(Op::Return))?;
                            match e {
                                Some(e) => self.task(Task::Expr(e, next))?,
                                None => self.task(Task::Emit(Op::Const(Value::Void)))?,
                            }
                        }
                        SirStmt::If { cond, then_body, else_body } => {
                            let other = self.label()?; let end = self.label()?;
                            self.task(Task::Label(end))?;
                            self.body(else_body, next, loops)?;
                            self.task(Task::Label(other))?;
                            self.task(Task::Emit(Op::Jump(end)))?;
                            self.body(then_body, next, loops)?;
                            self.task(Task::Emit(Op::BranchFalse(other)))?;
                            self.task(Task::Expr(cond, next))?;
                        }
                        SirStmt::While { cond, body } => {
                            let head = self.label()?; let end = self.label()?;
                            self.task(Task::Label(end))?;
                            self.task(Task::Emit(Op::Jump(head)))?;
                            self.body(body, next, Some((end, head)))?;
                            self.task(Task::Emit(Op::BranchFalse(end)))?;
                            self.task(Task::Expr(cond, next))?;
                            self.task(Task::Label(head))?;
                        }
                        SirStmt::Break | SirStmt::Continue => {
                            self.emit(match loops {
                                Some((end, head)) => Op::Jump(if matches!(s, SirStmt::Break) { end } else { head }),
                                None => Op::Fail(EvalError::Unsupported),
                            })?;
                        }
                        _ => self.emit(Op::Fail(EvalError::Unsupported))?,
                    }
                }
            }
        }
        self.emit(Op::Fail(EvalError::Unsupported))?; // falling off a function
        for instruction in &mut self.code {
            let target = match &mut instruction.op {
                Op::Jump(t) | Op::BranchFalse(t) | Op::ShortCircuit { target: t, .. } => t,
                _ => continue,
            };
            *target = self.labels.get(*target).and_then(|x| *x).ok_or(EvalError::Unsupported)?;
        }
        Ok(self.code)
    }
}
impl PreparedProgram {
    pub fn new(p: &CompiledProgram) -> Result<Self, EvalError> { Self::with_limits(p, Limits::default()) }
    pub fn with_limits(p: &CompiledProgram, limits: Limits) -> Result<Self, EvalError> {
        if p.funcs.len() > limits.functions { return Err(EvalError::ResourceLimit); }
        let mut names = HashMap::new();
        let mut bytes = limits.symbol_bytes;
        for (index, f) in p.funcs.iter().enumerate() {
            bytes = bytes.checked_sub(f.name.len()).ok_or(EvalError::ResourceLimit)?;
            if names.insert(f.name.clone(), index).is_some() { return Err(EvalError::Unsupported); }
        }
        let mut remaining = limits.instructions;
        let mut functions = Vec::new();
        for f in &p.funcs {
            if f.locals.len() > limits.locals_per_frame || f.params.len() > limits.locals_per_frame {
                return Err(EvalError::ResourceLimit);
            }
            let code = Builder { tasks: Vec::new(), code: Vec::new(), pending_fuel: 0, labels: Vec::new(), names: &names, limits, remaining: &mut remaining }.build(&f.body)?;
            functions.push(Function { code, params: f.params.iter().map(|(_, t, s)| (Ty::from_sir(t), *s)).collect(), ret: Ty::from_sir(&f.ret_ty), locals: f.locals.len() });
        }
        Ok(Self { functions, names, limits })
    }
    pub fn execute(&self, name: &str, args: &[Value], fuel: &mut usize, scratch: &mut Scratch) -> Result<Value, EvalError> {
        // Clear even after a previous failed execution: no inherited initialized
        // locals, operand values, PCs or frames can survive scratch reuse.
        scratch.values.clear(); scratch.locals.clear(); scratch.frames.clear();
        let result = self.run(name, args, fuel, scratch);
        scratch.values.clear(); scratch.locals.clear(); scratch.frames.clear();
        result
    }
    fn enter(&self, function: usize, count: usize, fuel: &mut usize, s: &mut Scratch) -> Result<(), EvalError> {
        tick(fuel)?;
        let f = self.functions.get(function).ok_or(EvalError::MissingFunction)?;
        if count != f.params.len() { return Err(EvalError::Arity); }
        if s.frames.len() >= self.limits.frames || f.locals > self.limits.live_locals.saturating_sub(s.locals.len()) {
            return Err(EvalError::ResourceLimit);
        }
        let base = s.locals.len();
        let values_base = s.values.len().checked_sub(count).ok_or(EvalError::Bounds)?;
        s.locals.resize(base + f.locals, None);
        for ((ty, slot), value) in f.params.iter().zip(&s.values[values_base..]) {
            ty.check(value)?;
            if *slot >= f.locals { return Err(EvalError::Bounds); }
            s.locals[base + slot] = Some(value.clone());
        }
        s.values.truncate(values_base);
        s.frames.push(Frame { function, pc: 0, locals_base: base, values_base });
        Ok(())
    }
    fn run(&self, name: &str, args: &[Value], fuel: &mut usize, s: &mut Scratch) -> Result<Value, EvalError> {
        let function = match self.names.get(name) {
            Some(&function) => function,
            None => { tick(fuel)?; return Err(EvalError::MissingFunction); }
        };
        if args.len() > self.limits.values { return Err(EvalError::ResourceLimit); }
        s.values.extend_from_slice(args);
        self.enter(function, args.len(), fuel, s)?;
        loop {
            let frame = s.frames.last_mut().ok_or(EvalError::Bounds)?;
            let f = &self.functions[frame.function];
            let instruction = f.code.get(frame.pc).ok_or(EvalError::Bounds)?;
            if *fuel < instruction.fuel { *fuel = 0; return Err(EvalError::Fuel); }
            *fuel -= instruction.fuel;
            frame.pc += 1;
            match &instruction.op {
                Op::Nop => {},
                Op::Tick => return Err(EvalError::Unsupported), // eliminated during preparation
                Op::Const(v) => push(&mut s.values, v.clone(), self.limits.values)?,
                Op::Load(slot) => {
                    if *slot >= f.locals { return Err(EvalError::Bounds); }
                    let v = s.locals[frame.locals_base + slot].clone().ok_or(EvalError::Uninitialized)?;
                    push(&mut s.values, v, self.limits.values)?;
                }
                Op::Store(slot) => {
                    if *slot >= f.locals { return Err(EvalError::Bounds); }
                    s.locals[frame.locals_base + slot] = Some(pop(&mut s.values, frame.values_base)?);
                }
                Op::Drop => { pop(&mut s.values, frame.values_base)?; }
                Op::Unary(op) => {
                    let v = pop(&mut s.values, frame.values_base)?;
                    let out = match op {
                        UnaryOp::Not => Value::Bool(!bool_value(v)?),
                        UnaryOp::Neg => Value::Int(int_value(v)?.wrapping_neg()),
                        UnaryOp::BitNot => Value::Int(!int_value(v)?),
                    };
                    push(&mut s.values, out, self.limits.values)?;
                }
                Op::Binary(op) => {
                    let b = pop(&mut s.values, frame.values_base)?;
                    let a = pop(&mut s.values, frame.values_base)?;
                    push(&mut s.values, binary(*op, a, b)?, self.limits.values)?;
                }
                Op::FloatBinary(op)=>{
                    let b=float_bits(pop(&mut s.values,frame.values_base)?)?;let a=float_bits(pop(&mut s.values,frame.values_base)?)?;
                    push(&mut s.values,fp_binary(*op,a,b)?,self.limits.values)?;
                },
                Op::Fma=>{
                    let c=f64::from_bits(float_bits(pop(&mut s.values,frame.values_base)?)?);let b=f64::from_bits(float_bits(pop(&mut s.values,frame.values_base)?)?);let a=f64::from_bits(float_bits(pop(&mut s.values,frame.values_base)?)?);
                    push(&mut s.values,fp_checked(a.mul_add(b,c))?,self.limits.values)?;
                },
                Op::FpIntrinsic(op,n)=>{
                    if s.values.len().saturating_sub(frame.values_base)<*n{return Err(EvalError::Bounds);}
                    let start=s.values.len()-n;let result=fp_intrinsic(*op,&s.values[start..])?;s.values.truncate(start);push(&mut s.values,result,self.limits.values)?;
                },
                Op::CheckBool => { bool_value(s.values.last().cloned().ok_or(EvalError::Bounds)?)?; }
                Op::Jump(target) => frame.pc = *target,
                Op::BranchFalse(target) => {
                    if !bool_value(pop(&mut s.values, frame.values_base)?)? { frame.pc = *target; }
                }
                Op::ShortCircuit { is_or, target } => {
                    let v = bool_value(s.values.last().cloned().ok_or(EvalError::Bounds)?)?;
                    if v == *is_or { frame.pc = *target; } else { pop(&mut s.values, frame.values_base)?; }
                }
                Op::Call { function, arguments } => {
                    if *arguments > s.values.len().saturating_sub(frame.values_base) { return Err(EvalError::Bounds); }
                    self.enter(*function, *arguments, fuel, s)?;
                }
                Op::Return => {
                    let value = pop(&mut s.values, frame.values_base)?;
                    f.ret.check(&value)?;
                    let base = frame.locals_base; let values_base = frame.values_base;
                    s.locals.truncate(base); s.values.truncate(values_base); s.frames.pop();
                    if s.frames.is_empty() { return Ok(value); }
                    push(&mut s.values, value, self.limits.values)?;
                }
                Op::Fail(e) => return Err(e.clone()),
            }
        }
    }
}
fn push(values: &mut Vec<Value>, value: Value, limit: usize) -> Result<(), EvalError> {
    if values.len() >= limit { return Err(EvalError::ResourceLimit); }
    values.push(value); Ok(())
}
fn pop(values: &mut Vec<Value>, base: usize) -> Result<Value, EvalError> {
    if values.len() <= base { return Err(EvalError::Bounds); }
    values.pop().ok_or(EvalError::Bounds)
}
fn tick(fuel: &mut usize) -> Result<(), EvalError> {
    *fuel = fuel.checked_sub(1).ok_or(EvalError::Fuel)?; Ok(())
}
fn int_value(v: Value) -> Result<i64, EvalError> { match v { Value::Int(n) => Ok(n), _ => Err(EvalError::Type) } }
fn bool_value(v: Value) -> Result<bool, EvalError> { match v { Value::Bool(b) => Ok(b), _ => Err(EvalError::Type) } }

// Deliberately independent from tree interpreter and production arithmetic.
fn binary(op: BinOp, a: Value, b: Value) -> Result<Value, EvalError> {
    if let (Value::Bool(a), Value::Bool(b)) = (&a, &b) {
        return Ok(Value::Bool(match op { BinOp::Eq => a == b, BinOp::Ne => a != b, _ => return Err(EvalError::Type) }));
    }
    let a = int_value(a)?; let b = int_value(b)?;
    let boolean = match op {
        BinOp::Eq => Some(a == b), BinOp::Ne => Some(a != b), BinOp::Lt => Some(a < b),
        BinOp::Le => Some(a <= b), BinOp::Gt => Some(a > b), BinOp::Ge => Some(a >= b), _ => None,
    };
    if let Some(v) = boolean { return Ok(Value::Bool(v)); }
    Ok(Value::Int(match op {
        BinOp::Add => (a as u64).wrapping_add(b as u64) as i64,
        BinOp::Sub => (a as u64).wrapping_sub(b as u64) as i64,
        BinOp::Mul => (a as u64).wrapping_mul(b as u64) as i64,
        BinOp::BitAnd => a & b, BinOp::BitOr => a | b, BinOp::BitXor => a ^ b,
        BinOp::Shl => ((a as u64) << ((b as u64) % 64)) as i64,
        BinOp::Shr => a >> ((b as u64) % 64),
        BinOp::SafeDiv if b == 0 || (a == i64::MIN && b == -1) => 0,
        BinOp::Div | BinOp::Rem | BinOp::SafeDiv => {
            if b == 0 { return Err(EvalError::ZeroDivisor); }
            if a == i64::MIN && b == -1 { return Err(EvalError::Overflow); }
            if op == BinOp::Rem { a % b } else { a / b }
        }
        _ => return Err(EvalError::Type),
    }))
}

/// Bytecode execution errors, including two identical ones, remain inconclusive.
/// This is evidence for one case, not proof of equivalence for all inputs.
pub fn compare_call(baseline: &PreparedProgram, candidate: &PreparedProgram, name: &str, args: &[Value], fuel: usize) -> Comparison {
    let a = baseline.execute(name, args, &mut {fuel}, &mut Scratch::default());
    let b = candidate.execute(name, args, &mut {fuel}, &mut Scratch::default());
    match (a, b) {
        (Ok(a), Ok(b)) if a == b => Comparison::AgreeOnCase { value: a },
        (Ok(a), Ok(b)) => Comparison::Mismatch { baseline: a, candidate: b },
        (a, b) => Comparison::Inconclusive { baseline: a, candidate: b },
    }
}

fn fp_arity(op:crate::stdlib::StdFn)->Option<usize>{
    use crate::stdlib::StdFn::*;Some(match op{BlackBox|FloatToBits|BitsToFloat|IntToFloat|FloatToInt|Fsqrt|RsqrtFast|Fabs|Ffloor|Fceil|Ftrunc|Fround=>1,Fmin|Fmax|Copysign=>2,Fma=>3,_=>return None})
}
fn float_bits(v:Value)->Result<u64,EvalError>{match v{Value::FloatBits(b)=>Ok(b),_=>Err(EvalError::Type)}}
fn fp_checked(x:f64)->Result<Value,EvalError>{if x.is_nan(){Err(EvalError::Unsupported)}else{Ok(Value::FloatBits(x.to_bits()))}}
fn fp_binary(op:BinOp,a:u64,b:u64)->Result<Value,EvalError>{
    let (x,y)=(f64::from_bits(a),f64::from_bits(b));
    Ok(match op{
        BinOp::Add=>return fp_checked(x+y),BinOp::Sub=>return fp_checked(x-y),BinOp::Mul=>return fp_checked(x*y),BinOp::Div=>return fp_checked(x/y),
        BinOp::Eq=>Value::Bool(x==y),BinOp::Ne=>Value::Bool(x!=y),BinOp::Lt=>Value::Bool(x<y),BinOp::Le=>Value::Bool(x<=y),BinOp::Gt=>Value::Bool(x>y),BinOp::Ge=>Value::Bool(x>=y),_=>return Err(EvalError::Unsupported),
    })
}
// Independent VM implementation: no calls into CTFE, fp_policy, tree evaluator
// or production optimization/lowering. NaN arithmetic payloads stay unknown.
fn fp_intrinsic(op:crate::stdlib::StdFn,a:&[Value])->Result<Value,EvalError>{
    use crate::stdlib::StdFn::*;
    if op==BlackBox{return Ok(a[0].clone());}
    if op==BitsToFloat{return Ok(Value::FloatBits(int_value(a[0].clone())? as u64));}
    if op==IntToFloat{return Ok(Value::FloatBits((int_value(a[0].clone())? as f64).to_bits()));}
    let bits=float_bits(a[0].clone())?;let x=f64::from_bits(bits);
    if op==FloatToBits{return Ok(Value::Int(bits as i64));}
    if op==FloatToInt{
        let n=if x.is_nan(){0}else if x>=9223372036854775808.0{i64::MAX}else if x<=-9223372036854775808.0{i64::MIN}else{x.trunc() as i64};return Ok(Value::Int(n));
    }
    let out=match op{
        Fsqrt=>return fp_checked(x.sqrt()),RsqrtFast=>return fp_checked(x.sqrt().recip()),Fma=>return fp_checked(x.mul_add(f64::from_bits(float_bits(a[1].clone())?),f64::from_bits(float_bits(a[2].clone())?))),
        Fabs=>bits&0x7fff_ffff_ffff_ffff,
        Copysign=>(bits&0x7fff_ffff_ffff_ffff)|(float_bits(a[1].clone())?&0x8000_0000_0000_0000),
        Ffloor|Fceil|Ftrunc|Fround=>{
            if bits&0x7fff_ffff_ffff_ffff>=0x4330_0000_0000_0000{bits}else{
                // Integer mantissa rounding, independent of host floor/ceil.
                let abs=bits&0x7fff_ffff_ffff_ffff;let sign=bits&0x8000_0000_0000_0000;let exp=(abs>>52) as i32-1023;
                if exp<0{
                    let up=match op{Ffloor=>sign!=0&&abs!=0,Fceil=>sign==0&&abs!=0,Ftrunc=>false,_=>abs>0x3fe0_0000_0000_0000};
                    sign|if up{1.0f64.to_bits()}else{0}
                }else{
                    let shift=(52-exp) as u32;let unit=1u64<<shift;let discarded=abs&(unit-1);let base=abs&!(unit-1);
                    let up=match op{Ffloor=>sign!=0&&discarded!=0,Fceil=>sign==0&&discarded!=0,Ftrunc=>false,_=>discarded>unit/2||(discarded==unit/2&&base&unit!=0)};
                    sign|if up{base+unit}else{base}
                }
            }
        },
        Fmin|Fmax=>{
            let ybits=float_bits(a[1].clone())?;let y=f64::from_bits(ybits);let nan_a=(bits&0x7fff_ffff_ffff_ffff)>0x7ff0_0000_0000_0000;let nan_b=(ybits&0x7fff_ffff_ffff_ffff)>0x7ff0_0000_0000_0000;
            match(nan_a,nan_b){(true,true)=>bits|0x0008_0000_0000_0000,(true,false)=>ybits,(false,true)=>bits,(false,false)=>{
                if x==y{if op==Fmin{bits|ybits}else{bits&ybits}}else{if op==Fmin{x.min(y)}else{x.max(y)}.to_bits()}
            }}
        },
        _=>return Err(EvalError::Unsupported),
    };Ok(Value::FloatBits(out))
}
