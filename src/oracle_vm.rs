//! Independent, prepared scalar oracle. No production optimizer, CTFE, register
//! allocator or machine emitter is used. Preparation and execution use explicit
//! work/value/frame stacks. Unsupported operations are errors, never zero values.
//!
//! Fuel unit: one entered function, statement or expression, matching the tree
//! oracle's supported subset (now including fixed arrays, Switch, ForRange and
//! CfgGraph). Administrative bytecode instructions cost no fuel.
//! Memory effects (IndexAssign writes) are recorded as Observations on the
//! Scratch and reported by execute_observed/replay_record.
//! A prepared program is an owned snapshot; later source SIR edits cannot alter it.
use crate::ast::{BinOp, CompiledProgram, SirExpr, SirStmt, StructDef, Type, UnaryOp};
use crate::reference_eval::{scalar_word, slice_get_value, Comparison, EvalError, ExecutionRecord, HeapKind, HeapState, Observation, ObservedComparison, Value};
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
            // D2 (Agent-4): frames aligned to canon 256 (was 64);
            // nesting 257 so expr/stmt prepare boundaries land
            // at 256 (add-chain) -- was 256 (boundary 255).
            // live_locals scales with frames as before.
            nesting: 257, locals_per_frame: 4096, frames: 256,
            live_locals: 256 * 4096, values: 65_536, symbol_bytes: 1024 * 1024,
        }
    }
}
#[derive(Debug, Clone)]
enum Ty { Int, Bool, Float, Void, Unsupported, Array(Box<Ty>, usize), Heap, Slice, Struct(Vec<Ty>), Sret(String) }
impl Ty {
    fn from_sir(t: &Type, structs: &[StructDef]) -> Self {
        match t { Type::Int(_) => Self::Int, Type::BitInt { bits: 1..=64, .. } => Self::Int, Type::Bool => Self::Bool,Type::Float(_) => Self::Float, Type::Void => Self::Void,
            Type::Array(elem, len) => Self::Array(Box::new(Self::from_sir(elem, structs)), *len),
            Type::OwnedBuf|Type::DmaBuf|Type::DmaInFlight => Self::Heap,
            Type::Struct(name) => match structs.iter().find(|d| &d.name == name) {
                Some(def) => Self::Struct(def.fields.iter().map(|(_, ft)| Self::from_sir(ft, structs)).collect()),
                None => Self::Unsupported,
            },
            Type::Sret(name) => Self::Sret(name.clone()),
            Type::Slice { .. } => Self::Slice, _ => Self::Unsupported }
    }
    fn check(&self, v: &Value) -> Result<(), EvalError> {
        match (self, v) {
            (Self::Int, Value::Int(_)) | (Self::Bool, Value::Bool(_)) | (Self::Float,Value::FloatBits(_)) | (Self::Void, Value::Void) => Ok(()),
            (Self::Heap, Value::Heap(_)) | (Self::Slice, Value::Slice { .. }) => Ok(()),
            (Self::Struct(fields), Value::Array(elems)) => {
                if elems.len() != fields.len() { return Err(EvalError::Type); }
                for (t, el) in fields.iter().zip(elems.iter()) { t.check(el)?; }
                Ok(())
            }
            (Self::Sret(_), Value::Heap(_)) => Ok(()),
            (Self::Unsupported, _) => Err(EvalError::Unsupported),
            (Self::Array(elem, len), Value::Array(elems)) => {
                if elems.len() != *len { return Err(EvalError::Type); }
                for el in elems { elem.check(el)?; }
                Ok(())
            }
            _ => Err(EvalError::Type),
        }
    }
}
#[derive(Debug)]
enum Op {
    Tick, Nop, Const(Value), Load(usize), Store(usize), Drop, Dup,
    MakeArray(usize), MakeArrayRepeat(usize), IndexLoad(usize), IndexLoadOr { slot: usize, len: usize, target: usize }, IndexStore(usize),
    Unary(UnaryOp), Binary(BinOp), FloatBinary(BinOp), Fma, FpIntrinsic(crate::stdlib::StdFn,usize), CheckBool,
    Jump(usize), BranchFalse(usize), ShortCircuit { is_or: bool, target: usize },
    Call { function: usize, arguments: usize }, Return, Fail(EvalError),
    BufAlloc { kind:u8 }, BufFree { kind:u8 }, BufWrite, BufReadOr { target:usize }, SliceFromBuf,
    SliceGet { elem_size:u8, signed:bool, bits:u8, is_f32:bool }, SliceSet { elem_size:u8, is_f32:bool },
    SliceSubslice { elem_size:u8 }, BufLen, StrByteAt { string: usize },
    SretBorrow { slot: usize }, SretStore { field: usize }, FieldLoad { slot: usize, offset: usize },
    TryResizeBuf, SliceFromArray { slot: usize },
}
#[derive(Debug)]
struct Instruction { fuel: usize, op: Op }
#[derive(Debug)]
struct Function {
    code: Vec<Instruction>, params: Vec<(Ty, usize)>, ret: Ty, locals: usize,
    /// Extra frame slots past the SIR locals (VM-internal temporaries,
    /// e.g. DivOr's parked divisor). Frame sizing counts them; heap
    /// ordinal reservation and SIR-slot validation do not (parity
    /// with reference_eval's reserve(SIR locals) ordinal scheme).
    hidden: usize,
}
#[derive(Debug)]
pub struct PreparedProgram {
    functions: Vec<Function>, names: HashMap<String, usize>, limits: Limits,
    /// Number of program strings; seeds the shared allocation-ordinal
    /// scheme (memory_oracle pre-allocates one object per string).
    string_count: usize,
    /// Program string bytes by id: the scalar zone holds no string
    /// values, so StrByteAt compiles only for StrId-literal bases and
    /// reads this table at run time (total: OOB idx -> -1).
    strings: Vec<Vec<u8>>,
    /// Nominal struct schemas (name -> field types) for SretStore field
    /// validation; replay-encoded after the function table.
    structs: Vec<(String, Vec<Ty>)>,
}
#[derive(Default)]
pub struct Scratch {
    values: Vec<Value>, locals: Vec<Option<Value>>, frames: Vec<Frame>, observations: Vec<Observation>,
    heap: HeapState,
}
struct Frame { function: usize, pc: usize, locals_base: usize, values_base: usize, sret_pending: Vec<(usize, u64)>, slice_pending: Vec<(usize, u64)> }

enum Task<'a> {
    Expr(&'a SirExpr, usize),
    Stmt(&'a SirStmt, usize, Option<(usize, usize)>), // break, continue labels
    Emit(Op), Label(usize),
}
struct Builder<'a> {
    tasks: Vec<Task<'a>>, code: Vec<Instruction>, pending_fuel: usize, labels: Vec<Option<usize>>,
    names: &'a HashMap<String, usize>, strings: &'a [String], sir_locals: usize, hidden_locals: usize, limits: Limits, remaining: &'a mut usize,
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
    fn build(mut self, body: &'a [SirStmt]) -> Result<(Vec<Instruction>, usize), EvalError> {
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
                            use crate::stdlib::StdFn::*;
                            match func {
                                SretBorrow=>{
                                    if args.len()!=1{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    let slot=match &args[0]{SirExpr::Var(s)=>*s,_=>usize::MAX};
                                    self.emit(Op::SretBorrow{slot})?;
                                },
                                SretStore{field}=>{
                                    if args.len()!=2{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::SretStore{field:*field}))?;
                                    for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                                },
                                EmptyBuf=>{
                                    if !args.is_empty(){self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::BufAlloc{kind:0}))?;
                                    self.task(Task::Emit(Op::Const(Value::Int(0))))?;
                                },
                                TryResizeBuf=>{
                                    if args.len()!=3{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::TryResizeBuf))?;
                                    for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                                },
                                SliceFromArray=>{
                                    if args.len()!=2{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    let slot=match &args[0]{SirExpr::Var(s)=>*s,_=>usize::MAX};
                                    self.task(Task::Emit(Op::SliceFromArray{slot}))?;
                                    for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                                },
                                AllocBuf|DmaAlloc=>{
                                    if args.len()!=1{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::BufAlloc{kind:if matches!(func,AllocBuf){0}else{1}}))?;
                                    self.task(Task::Expr(&args[0],next))?;
                                },
                                BufWrite=>{
                                    if args.len()!=3{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::BufWrite))?;
                                    for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                                },
                                BufRead=>{
                                    if args.len()!=3{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    let fallback=self.label()?; let end=self.label()?;
                                    self.task(Task::Label(end))?;
                                    self.task(Task::Expr(&args[2],next))?;
                                    self.task(Task::Label(fallback))?;
                                    self.task(Task::Emit(Op::Jump(end)))?;
                                    self.task(Task::Emit(Op::BufReadOr{target:fallback}))?;
                                    self.task(Task::Expr(&args[1],next))?;
                                    self.task(Task::Expr(&args[0],next))?;
                                },
                                FreeBuf|DmaFree=>{
                                    if args.len()!=1{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::BufFree{kind:if matches!(func,FreeBuf){0}else{1}}))?;
                                    self.task(Task::Expr(&args[0],next))?;
                                },
                                SliceFromBuf=>{
                                    if args.len()!=2{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::SliceFromBuf))?;
                                    for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                                },
                                SliceGet{elem_size,signed,bits,is_f32}=>{
                                    if args.len()!=2{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::SliceGet{elem_size:*elem_size,signed:*signed,bits:*bits,is_f32:*is_f32}))?;
                                    for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                                },
                                SliceSet{elem_size,is_f32}=>{
                                    if args.len()!=3{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::SliceSet{elem_size:*elem_size,is_f32:*is_f32}))?;
                                    for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                                },
                                SliceSubslice{elem_size}=>{
                                    if args.len()!=3{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::SliceSubslice{elem_size:*elem_size}))?;
                                    for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                                },
                                BufLen|SliceLen|Len=>{
                                    if args.len()!=1{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    self.task(Task::Emit(Op::BufLen))?;
                                    self.task(Task::Expr(&args[0],next))?;
                                },
                                StrByteAt=>{
                                    // Total form (-1 out of bounds). The VM scalar zone
                                    // holds no string values, so only a StrId-literal
                                    // base compiles; any other base stays Unsupported
                                    // (distinguishable from a -1 result, never 0).
                                    let string=match args.first() { Some(SirExpr::StrId(i)) if *i<self.strings.len()=>*i, _=>usize::MAX };
                                    if args.len()!=2||string==usize::MAX{self.emit(Op::Fail(EvalError::Unsupported))?;continue;}
                                    self.task(Task::Emit(Op::StrByteAt{string}))?;
                                    self.task(Task::Expr(&args[1],next))?;
                                },
                                DivOr|ModOr=>{
                                    // Total with lazy fallback (evaluator slice 2,
                                    // audit finding 5): evaluate a, then b; the
                                    // fallback executes only on b==0 or
                                    // (a==MIN && b==-1), never on a valid
                                    // divisor. b is parked in a hidden local
                                    // (past the SIR slots) so both edge tests
                                    // can read it without consuming a.
                                    if args.len()!=3{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                    let hidden=self.sir_locals+self.hidden_locals; self.hidden_locals+=1;
                                    let l_nonzero=self.label()?; let l_div=self.label()?; let l_div2=self.label()?; let l_end=self.label()?;
                                    let op=if matches!(func,crate::stdlib::StdFn::DivOr){BinOp::Div}else{BinOp::Rem};
                                    self.task(Task::Label(l_end))?;
                                    self.task(Task::Emit(Op::Binary(op)))?;
                                    self.task(Task::Label(l_div))?;
                                    self.task(Task::Emit(Op::Load(hidden)))?;
                                    self.task(Task::Label(l_div2))?;
                                    self.task(Task::Emit(Op::Jump(l_end)))?;
                                    self.task(Task::Expr(&args[2],next))?;
                                    self.task(Task::Emit(Op::Drop))?;
                                    self.task(Task::Emit(Op::BranchFalse(l_div2)))?;
                                    self.task(Task::Emit(Op::Binary(BinOp::Eq)))?;
                                    self.task(Task::Emit(Op::Const(Value::Int(i64::MIN))))?;
                                    self.task(Task::Emit(Op::Dup))?;
                                    self.task(Task::Emit(Op::Drop))?;
                                    self.task(Task::Emit(Op::BranchFalse(l_div)))?;
                                    self.task(Task::Emit(Op::Binary(BinOp::Eq)))?;
                                    self.task(Task::Emit(Op::Const(Value::Int(-1))))?;
                                    self.task(Task::Emit(Op::Dup))?;
                                    self.task(Task::Emit(Op::Load(hidden)))?;
                                    self.task(Task::Label(l_nonzero))?;
                                    self.task(Task::Emit(Op::Jump(l_end)))?;
                                    self.task(Task::Expr(&args[2],next))?;
                                    self.task(Task::Emit(Op::Drop))?;
                                    self.task(Task::Emit(Op::BranchFalse(l_nonzero)))?;
                                    self.task(Task::Emit(Op::Binary(BinOp::Eq)))?;
                                    self.task(Task::Emit(Op::Const(Value::Int(0))))?;
                                    self.task(Task::Emit(Op::Store(hidden)))?;
                                    self.task(Task::Emit(Op::Dup))?;
                                    self.task(Task::Expr(&args[1],next))?;
                                    self.task(Task::Expr(&args[0],next))?;
                                },
                                _=>{
                                    if let Some(arity)=fp_arity(*func){
                                        if args.len()!=arity{self.emit(Op::Fail(EvalError::Arity))?;continue;}
                                        self.task(Task::Emit(Op::FpIntrinsic(*func,arity)))?;
                                        for arg in args.iter().rev(){self.task(Task::Expr(arg,next))?;}
                                    }else{self.emit(Op::Fail(EvalError::Unsupported))?;}
                                }
                            }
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
                        SirExpr::ArrayLit { elems, .. } => {
                            self.task(Task::Emit(Op::MakeArray(elems.len())))?;
                            for el in elems.iter().rev() { self.task(Task::Expr(el, next))?; }
                        }
                        SirExpr::ArrayRepeat { len, val, .. } => {
                            self.task(Task::Emit(Op::MakeArrayRepeat(*len)))?;
                            self.task(Task::Expr(val, next))?;
                        }
                        SirExpr::Index { base_slot, idx, .. } => {
                            self.task(Task::Emit(Op::IndexLoad(*base_slot)))?;
                            self.task(Task::Expr(idx, next))?;
                        }
                        SirExpr::SafeGetOr { base_slot, len, idx, fallback } => {
                            let else_label = self.label()?;
                            let end = self.label()?;
                            self.task(Task::Label(end))?;
                            self.task(Task::Expr(fallback, next))?;
                            self.task(Task::Label(else_label))?;
                            self.task(Task::Emit(Op::Jump(end)))?;
                            self.task(Task::Emit(Op::IndexLoadOr { slot: *base_slot, len: *len, target: else_label }))?;
                            self.task(Task::Expr(idx, next))?;
                        }
                        SirExpr::StructLit { fields,.. } => {
                            self.task(Task::Emit(Op::MakeArray(fields.len())))?;
                            for f in fields.iter().rev() { self.task(Task::Expr(f, next))?; }
                        }
                        SirExpr::FieldLoad { base_slot, offset_slots } => {
                            self.emit(Op::FieldLoad{slot:*base_slot, offset:*offset_slots})?;
                        }
                        _ => self.emit(Op::Fail(EvalError::Unsupported))?,
                    }
                }
                Task::Stmt(s, depth, loops) => {
                    if depth + 1 >= self.limits.nesting { return Err(EvalError::ResourceLimit); }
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
                        SirStmt::IndexAssign { base_slot, idx, val } => {
                            self.task(Task::Emit(Op::IndexStore(*base_slot)))?;
                            self.task(Task::Expr(val, next))?;
                            self.task(Task::Expr(idx, next))?;
                        }
                        SirStmt::Switch { scrut, cases, default_body } => {
                            let end = self.label()?;
                            let body_labels: Vec<usize> = cases.iter().map(|_| self.label()).collect::<Result<Vec<_>, _>>()?;
                            // Flattened (case_index, value) tests in execution order.
                            let tests: Vec<(usize, i64)> = cases.iter().enumerate().flat_map(|(i, (vals, _))| vals.iter().map(move |v| (i, *v))).collect();
                            let next_labels: Vec<usize> = tests.iter().map(|_| self.label()).collect::<Result<Vec<_>, _>>()?;
                            self.task(Task::Label(end))?;
                            for (idx, bl) in body_labels.iter().enumerate().rev() {
                                // Execution order in this segment: Label(body)
                                // (lands here), Drop(scrut), body, Jump(end).
                                // Tasks are LIFO, so queue in exact reverse:
                                self.task(Task::Emit(Op::Jump(end)))?;
                                let (_, body) = &cases[idx];
                                self.body(body, next, loops)?;
                                self.task(Task::Emit(Op::Drop))?;
                                self.task(Task::Label(*bl))?;
                            }
                            self.task(Task::Emit(Op::Jump(end)))?;
                            self.body(default_body, next, loops)?;
                            self.task(Task::Emit(Op::Drop))?;
                            for (ti, (ci, v)) in tests.iter().enumerate().rev() {
                                self.task(Task::Label(next_labels[ti]))?;
                                self.task(Task::Emit(Op::Jump(body_labels[*ci])))?;
                                self.task(Task::Emit(Op::BranchFalse(next_labels[ti])))?;
                                self.task(Task::Emit(Op::Binary(BinOp::Eq)))?;
                                self.task(Task::Emit(Op::Const(Value::Int(*v))))?;
                                self.task(Task::Emit(Op::Dup))?;
                            }
                            self.task(Task::Expr(scrut, next))?;
                        }
                        SirStmt::ForRange { iter_slot, start, end, body, .. } => {
                            // Layout: start-expr, end-expr -> Store(hidden
                            // end slot), Store(iter); head: Load(iter),
                            // Load(hidden end), Lt, BranchFalse(end); body
                            // (Break->end, Continue->incr); incr: iter+=1
                            // (admin fuel, matching the tree oracle's
                            // internal increment); Jump(head); end:. The end
                            // is evaluated exactly once, after start and
                            // before the iterator is written -- the same
                            // order as the tree evaluators (audit finding 4,
                            // slice 1); re-evaluating per iteration would
                            // observe body mutations of the end expression.
                            let head = self.label()?;
                            let incr = self.label()?;
                            let end_label = self.label()?;
                            let end_slot = self.sir_locals + self.hidden_locals;
                            self.hidden_locals += 1;
                            self.task(Task::Label(end_label))?;
                            self.task(Task::Emit(Op::Jump(head)))?;
                            self.task(Task::Emit(Op::Store(*iter_slot)))?;
                            self.task(Task::Emit(Op::Binary(BinOp::Add)))?;
                            self.task(Task::Emit(Op::Const(Value::Int(1))))?;
                            self.task(Task::Emit(Op::Load(*iter_slot)))?;
                            self.task(Task::Label(incr))?;
                            self.body(body, next, Some((end_label, incr)))?;
                            self.task(Task::Emit(Op::BranchFalse(end_label)))?;
                            self.task(Task::Emit(Op::Binary(BinOp::Lt)))?;
                            self.task(Task::Emit(Op::Load(end_slot)))?;
                            self.task(Task::Emit(Op::Load(*iter_slot)))?;
                            self.task(Task::Label(head))?;
                            self.task(Task::Emit(Op::Store(*iter_slot)))?;
                            self.task(Task::Emit(Op::Store(end_slot)))?;
                            self.task(Task::Expr(end, next))?;
                            self.task(Task::Expr(start, next))?;
                        }
                        SirStmt::CfgGraph { entry, blocks } => {
                            let graph_end = self.label()?;
                            let block_labels: Vec<usize> = blocks.iter().map(|_| self.label()).collect::<Result<Vec<_>, _>>()?;
                            self.task(Task::Label(graph_end))?;
                            for (bi, b) in blocks.iter().enumerate().rev() {
                                match &b.term {
                                    crate::ast::SirCfgTerm::Jump(dst) => {
                                        if *dst < blocks.len() { self.task(Task::Emit(Op::Jump(block_labels[*dst])))?; }
                                        else { self.task(Task::Emit(Op::Fail(EvalError::Bounds)))?; }
                                    }
                                    crate::ast::SirCfgTerm::Branch { cond, then_bb, else_bb } => {
                                        if *then_bb < blocks.len() && *else_bb < blocks.len() {
                                            self.task(Task::Emit(Op::Jump(block_labels[*then_bb])))?;
                                            self.task(Task::Emit(Op::BranchFalse(block_labels[*else_bb])))?;
                                            self.task(Task::Expr(cond, next))?;
                                        } else { self.task(Task::Emit(Op::Fail(EvalError::Bounds)))?; }
                                    }
                                    crate::ast::SirCfgTerm::Return(e) => {
                                        self.task(Task::Emit(Op::Return))?;
                                        match e {
                                            Some(e2) => self.task(Task::Expr(e2, next))?,
                                            None => self.task(Task::Emit(Op::Const(Value::Void)))?,
                                        }
                                    }
                                    crate::ast::SirCfgTerm::ExitCfg => { self.task(Task::Emit(Op::Jump(graph_end)))?; }
                                }
                                self.body(&b.stmts, next, loops)?;
                                self.task(Task::Emit(Op::Tick))?;
                                self.task(Task::Label(block_labels[bi]))?;
                            }
                            if *entry < blocks.len() {
                                self.task(Task::Emit(Op::Jump(block_labels[*entry])))?;
                            } else {
                                self.task(Task::Emit(Op::Fail(EvalError::Bounds)))?;
                            }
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
                Op::Jump(t) | Op::BranchFalse(t) | Op::ShortCircuit { target: t, .. } | Op::IndexLoadOr { target: t, .. } | Op::BufReadOr { target: t } => t,
                _ => continue,
            };
            *target = self.labels.get(*target).and_then(|x| *x).ok_or(EvalError::Unsupported)?;
        }
        Ok((self.code, self.hidden_locals))
    }
}
/// A region slice is closed when no Return/Break/Continue escapes it and
/// it contains no CfgGraph/TailCallSelf (mirrors the capsule checker's
/// predicate in trust.rs).
fn region_slice_closed(stmts: &[SirStmt]) -> bool {
    stmts.iter().all(|s| match s {
        SirStmt::Return(_) | SirStmt::Break | SirStmt::Continue | SirStmt::CfgGraph { .. } | SirStmt::TailCallSelf { .. } => false,
        SirStmt::If { then_body, else_body, .. } => region_slice_closed(then_body) && region_slice_closed(else_body),
        SirStmt::While { body, .. } | SirStmt::ForRange { body, .. } => region_slice_closed(body),
        SirStmt::Switch { cases, default_body, .. } =>
            cases.iter().all(|(_, b)| region_slice_closed(b)) && region_slice_closed(default_body),
        _ => true,
    })
}

impl PreparedProgram {
    pub fn new(p: &CompiledProgram) -> Result<Self, EvalError> { Self::with_limits(p, Limits::default()) }
    pub fn with_limits(p: &CompiledProgram, limits: Limits) -> Result<Self, EvalError> {
        Self::build_program(p, limits, None)
    }
    /// Prepare `p` with one function's body replaced by a straight-line
    /// region slice (the region-capsule VM leg): the target function keeps
    /// its locals and name, its parameters become the declared live-in
    /// slots (same slot numbers), its body is the slice followed by a
    /// synthetic `Void` return, and its return type is `Void`. Other
    /// functions compile normally so calls inside the region resolve.
    /// The slice must be closed (no escaping Return/Break/Continue, no
    /// CfgGraph/TailCallSelf — enforced here and by the capsule checker);
    /// `execute_region` then binds live-in values and captures live-out
    /// slots, mirroring `reference_eval::evaluate_region`.
    pub fn with_region(p: &CompiledProgram, target: &str, range: (usize, usize), live_in_slots: &[usize]) -> Result<Self, EvalError> {
        Self::build_program(p, Limits::default(), Some((target, range, live_in_slots)))
    }
    fn build_program(p: &CompiledProgram, limits: Limits, region: Option<(&str, (usize, usize), &[usize])>) -> Result<Self, EvalError> {
        if p.funcs.len() > limits.functions { return Err(EvalError::ResourceLimit); }
        let mut names = HashMap::new();
        let mut bytes = limits.symbol_bytes;
        for (index, f) in p.funcs.iter().enumerate() {
            bytes = bytes.checked_sub(f.name.len()).ok_or(EvalError::ResourceLimit)?;
            if names.insert(f.name.clone(), index).is_some() { return Err(EvalError::Unsupported); }
        }
        let mut remaining = limits.instructions;
        let mut functions = Vec::new();
        let mut region_used = false;
        for f in &p.funcs {
            if f.locals.len() > limits.locals_per_frame || f.params.len() > limits.locals_per_frame {
                return Err(EvalError::ResourceLimit);
            }
            if let Some((_, range, live_in_slots)) = region.filter(|(name, _, _)| *name == f.name) {
                region_used = true;
                let slice = f.body.get(range.0..range.1).ok_or(EvalError::Bounds)?;
                if !region_slice_closed(slice) { return Err(EvalError::Unsupported); }
                let (mut code, hidden) = Builder { tasks: Vec::new(), code: Vec::new(), pending_fuel: 0, labels: Vec::new(), names: &names, strings: &p.strings, sir_locals: f.locals.len(), hidden_locals: 0, limits, remaining: &mut remaining }.build(slice)?;
                // build() appends a fall-off-the-end Fail; drop exactly that
                // terminal instruction and end the slice with our own return.
                if matches!(code.last().map(|i| &i.op), Some(Op::Fail(EvalError::Unsupported))) { code.pop(); }
                code.push(Instruction { fuel: 0, op: Op::Const(Value::Void) });
                code.push(Instruction { fuel: 0, op: Op::Return });
                let mut params = Vec::new();
                for slot in live_in_slots {
                    let local = f.locals.get(*slot).ok_or(EvalError::Bounds)?;
                    params.push((Ty::from_sir(&local.ty, &p.structs), *slot));
                }
                functions.push(Function { code, params, ret: Ty::Void, locals: f.locals.len(), hidden });
            } else {
                let (code, hidden) = Builder { tasks: Vec::new(), code: Vec::new(), pending_fuel: 0, labels: Vec::new(), names: &names, strings: &p.strings, sir_locals: f.locals.len(), hidden_locals: 0, limits, remaining: &mut remaining }.build(&f.body)?;
                functions.push(Function { code, params: f.params.iter().map(|(_, t, s)| (Ty::from_sir(t, &p.structs), *s)).collect(), ret: Ty::from_sir(&f.ret_ty, &p.structs), locals: f.locals.len(), hidden });
            }
        }
        if region.is_some() && !region_used { return Err(EvalError::MissingFunction); }
        Ok(Self { functions, names, limits, string_count: p.strings.len(), strings: p.strings.iter().map(|s| s.as_bytes().to_vec()).collect(), structs: p.structs.iter().map(|d| (d.name.clone(), d.fields.iter().map(|(_, t)| Ty::from_sir(t, &p.structs)).collect())).collect() })
    }
    pub fn execute(&self, name: &str, args: &[Value], fuel: &mut usize, scratch: &mut Scratch) -> Result<Value, EvalError> {
        self.execute_observed(name, args, fuel, scratch).0
    }
    /// Execute and report the observable memory effects (array writes) in
    /// order. Scratch is fully cleared before and after, as in execute().
    pub fn execute_observed(&self, name: &str, args: &[Value], fuel: &mut usize, scratch: &mut Scratch) -> (Result<Value, EvalError>, Vec<Observation>) {
        scratch.values.clear(); scratch.locals.clear(); scratch.frames.clear(); scratch.observations.clear();
        scratch.heap = HeapState::new(self.string_count);
        let result = self.run(name, args, fuel, scratch);
        let observations = std::mem::take(&mut scratch.observations);
        scratch.values.clear(); scratch.locals.clear(); scratch.frames.clear();
        (result, observations)
    }
    /// Deterministic replay record: outcome, observations and exact fuel
    /// consumed, as plain owned data (see also to_bytes/from_bytes).
    pub fn replay_record(&self, name: &str, args: &[Value], fuel: usize, scratch: &mut Scratch) -> ExecutionRecord {
        let mut remaining = fuel;
        let (outcome, observations) = self.execute_observed(name, args, &mut remaining, scratch);
        ExecutionRecord { outcome, observations, fuel_used: fuel.saturating_sub(remaining) }
    }
    /// Execute a region function prepared by `with_region`: `live_in`
    /// values bind to the wrapper parameters (the declared live-in slots),
    /// and `live_out` slot values are captured at the outermost return
    /// before the frame's locals are truncated — the VM counterpart of
    /// `reference_eval::evaluate_region`. Scratch (including the heap
    /// ordinal table) is reset exactly as in `execute_observed`, so heap
    /// ordinals inside the region align with the tree oracle.
    pub fn execute_region(&self, name: &str, live_in: &[Value], live_out: &[usize], fuel: &mut usize, scratch: &mut Scratch) -> (Result<Vec<Value>, EvalError>, Vec<Observation>) {
        scratch.values.clear(); scratch.locals.clear(); scratch.frames.clear(); scratch.observations.clear();
        scratch.heap = HeapState::new(self.string_count);
        let mut captured: Option<Vec<Value>> = None;
        let result = self.run_inner(name, live_in, fuel, scratch, Some(live_out), &mut captured);
        let observations = std::mem::take(&mut scratch.observations);
        scratch.values.clear(); scratch.locals.clear(); scratch.frames.clear();
        let outcome = match (result, captured) {
            (Ok(_), Some(vals)) => Ok(vals),
            (Err(e), _) => Err(e),
            (Ok(_), None) => Err(EvalError::Type),
        };
        (outcome, observations)
    }
    fn enter(&self, function: usize, count: usize, fuel: &mut usize, s: &mut Scratch) -> Result<(), EvalError> {
        tick(fuel)?;
        let f = self.functions.get(function).ok_or(EvalError::MissingFunction)?;
        if count != f.params.len() { return Err(EvalError::Arity); }
        if s.frames.len() >= self.limits.frames || f.locals.saturating_add(f.hidden) > self.limits.live_locals.saturating_sub(s.locals.len()) {
            return Err(EvalError::ResourceLimit);
        }
        let base = s.locals.len();
        let values_base = s.values.len().checked_sub(count).ok_or(EvalError::Bounds)?;
        // Frame includes hidden temporaries; heap ordinal reservation
        // stays at the SIR local count (allocation-ordinal parity).
        s.locals.resize(base + f.locals + f.hidden, None);
        s.heap.reserve(f.locals);
        for ((ty, slot), value) in f.params.iter().zip(&s.values[values_base..]) {
            ty.check(value)?;
            if let Ty::Sret(name) = ty { let Value::Heap(id) = value else { return Err(EvalError::Type) }; s.heap.sret_bind(*id, name)?; }
            if *slot >= f.locals { return Err(EvalError::Bounds); }
            s.locals[base + slot] = Some(value.clone());
        }
        s.values.truncate(values_base);
        s.frames.push(Frame { function, pc: 0, locals_base: base, values_base, sret_pending: Vec::new(), slice_pending: Vec::new() });
        Ok(())
    }
    fn run(&self, name: &str, args: &[Value], fuel: &mut usize, s: &mut Scratch) -> Result<Value, EvalError> {
        self.run_inner(name, args, fuel, s, None, &mut None)
    }
    fn run_inner(&self, name: &str, args: &[Value], fuel: &mut usize, s: &mut Scratch, capture: Option<&[usize]>, captured: &mut Option<Vec<Value>>) -> Result<Value, EvalError> {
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
            // Fuel unit (VM): instruction.fuel is a pre-charged bundle of
            // tree ticks (see reference_eval::tick); charged lump-sum before
            // execution. Exhaustion zeroes the budget => EvalError::Fuel.
            if *fuel < instruction.fuel { *fuel = 0; return Err(EvalError::Fuel); }
            *fuel -= instruction.fuel;
            frame.pc += 1;
            match &instruction.op {
                Op::Nop => {},
                Op::Tick => return Err(EvalError::Unsupported), // eliminated during preparation
                Op::Const(v) => push(&mut s.values, v.clone(), self.limits.values)?,
                Op::Load(slot) => {
                    if *slot >= f.locals + f.hidden { return Err(EvalError::Bounds); }
                    let v = s.locals[frame.locals_base + slot].clone().ok_or(EvalError::Uninitialized)?;
                    push(&mut s.values, v, self.limits.values)?;
                }
                Op::Store(slot) => {
                    if *slot >= f.locals + f.hidden { return Err(EvalError::Bounds); }
                    s.locals[frame.locals_base + slot] = Some(pop(&mut s.values, frame.values_base)?);
                }
                Op::FieldLoad { slot, offset } => {
                    if *slot >= f.locals + f.hidden { return Err(EvalError::Bounds); }
                    let v = s.locals[frame.locals_base + slot].clone().ok_or(EvalError::Uninitialized)?;
                    let out = match v {
                        Value::Array(elems) => elems.get(*offset).cloned().ok_or(EvalError::Bounds)?,
                        Value::Int(n) => Value::Int(n),
                        _ => return Err(EvalError::Type),
                    };
                    push(&mut s.values, out, self.limits.values)?;
                }
                Op::SliceFromArray { slot } => {
                    let count = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let base = pop(&mut s.values, frame.values_base)?;
                    let Value::Array(elems) = base else { return Err(EvalError::Type) };
                    if count < 0 { return Err(EvalError::Type); }
                    let mut words: Vec<Value> = Vec::with_capacity(count as usize);
                    for el in elems.iter().take(count as usize) { words.push(Value::Int(scalar_word(el)?)); }
                    while words.len() < (count as usize) { words.push(Value::Int(0)); }
                    let id = s.heap.alloc_values(words, HeapKind::Buffer)?;
                    if *slot != usize::MAX { frame.slice_pending.push((*slot, id)); }
                    push(&mut s.values, Value::Slice { buffer: id, offset: 0, len: count as usize }, self.limits.values)?;
                }
                Op::TryResizeBuf => {
                    let status = pop(&mut s.values, frame.values_base)?;
                    let words = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let buf = pop(&mut s.values, frame.values_base)?;
                    let Value::Heap(old) = buf else { return Err(EvalError::Type) };
                    let Value::Slice { buffer: sbuf, offset: soff, len: slen } = status else { return Err(EvalError::Type) };
                    if slen == 0 { return Err(EvalError::Bounds); }
                    if s.heap.heap_kind(old)? != HeapKind::Buffer { return Err(EvalError::Type); }
                    let (status_val, result_id) = if words <= 0 { (-22, old) }
                        else if words > 0x0FFF_FFFF_FFFF_FFFE { (-75, old) }
                        else { match s.heap.resize_try(old, words as usize) { Ok(nid) => (0, nid), Err(_) => (-12, old) } };
                    let canon = s.heap.write_bytes(sbuf, soff, 8, status_val)?;
                    s.observations.push(Observation::HeapWrite { buffer: sbuf, offset: soff, value: canon });
                    // Immediate copy-back for SliceFromArray status slices.
                    if let Some(pos) = frame.slice_pending.iter().position(|&(_, b)| b == sbuf) {
                        let (slot, _) = frame.slice_pending.remove(pos);
                        let cbase = frame.locals_base;
                        if cbase + slot >= s.locals.len() { return Err(EvalError::Bounds); }
                        let cur = s.locals[cbase + slot].clone().ok_or(EvalError::Uninitialized)?;
                        let Value::Array(old_elems) = cur else { return Err(EvalError::Type) };
                        let words_now = s.heap.words_snapshot(sbuf)?;
                        let mut elems = old_elems;
                        for i in 0..elems.len().min(words_now.len()) { elems[i] = words_now[i].clone(); }
                        s.locals[cbase + slot] = Some(Value::Array(elems));
                    }
                    push(&mut s.values, Value::Heap(result_id), self.limits.values)?;
                }
                Op::SretBorrow { slot } => {
                    let id = s.heap.sret_alloc()?;
                    if *slot != usize::MAX { frame.sret_pending.push((*slot, id)); }
                    push(&mut s.values, Value::Heap(id), self.limits.values)?;
                }
                Op::SretStore { field } => {
                    let value = pop(&mut s.values, frame.values_base)?;
                    let handle = pop(&mut s.values, frame.values_base)?;
                    let Value::Heap(id) = handle else { return Err(EvalError::Type) };
                    let name = s.heap.sret_name(id)?;
                    let fields = self.structs.iter().find(|(n, _)| n == &name).map(|(_, f)| f).ok_or(EvalError::Unsupported)?;
                    let fty = fields.get(*field).ok_or(EvalError::Bounds)?;
                    fty.check(&value)?;
                    s.heap.sret_store(id, *field, value)?;
                    push(&mut s.values, Value::Void, self.limits.values)?;
                }
                Op::Drop => { pop(&mut s.values, frame.values_base)?; }
                Op::Dup => {
                    let v = s.values.last().cloned().ok_or(EvalError::Bounds)?;
                    if s.values.len() <= frame.values_base { return Err(EvalError::Bounds); }
                    push(&mut s.values, v, self.limits.values)?;
                }
                Op::MakeArray(n) => {
                    if s.values.len().saturating_sub(frame.values_base) < *n { return Err(EvalError::Bounds); }
                    let at = s.values.len() - n;
                    let elems: Vec<Value> = s.values.drain(at..).collect();
                    push(&mut s.values, Value::Array(elems), self.limits.values)?;
                }
                Op::MakeArrayRepeat(len) => {
                    let v = pop(&mut s.values, frame.values_base)?;
                    if *len > 1_000_000 { return Err(EvalError::ResourceLimit); }
                    push(&mut s.values, Value::Array(vec![v; *len]), self.limits.values)?;
                }
                Op::IndexLoad(slot) => {
                    let idx = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let v = index_load(&s.locals, frame.locals_base, *slot, idx)?;
                    push(&mut s.values, v, self.limits.values)?;
                }
                Op::IndexLoadOr { slot, len, target } => {
                    let idx = int_value(pop(&mut s.values, frame.values_base)?)?;
                    match index_load_or(&s.locals, frame.locals_base, *slot, *len, idx) {
                        Some(v) => push(&mut s.values, v, self.limits.values)?,
                        None => frame.pc = *target,
                    }
                }
                Op::IndexStore(slot) => {
                    let v = pop(&mut s.values, frame.values_base)?;
                    let idx = int_value(pop(&mut s.values, frame.values_base)?)?;
                    index_store(&mut s.locals, frame.locals_base, *slot, idx, v.clone())?;
                    s.observations.push(Observation::ArrayWrite { slot: *slot, index: idx, value: v });
                }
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
                    if s.frames.len() == 1 {
                        if let Some(slots) = capture {
                            let mut out = Vec::with_capacity(slots.len());
                            for slot in slots {
                                match s.locals.get(base + slot).and_then(|o| o.clone()) {
                                    Some(v) => out.push(v),
                                    None => return Err(EvalError::Type),
                                }
                            }
                            *captured = Some(out);
                        }
                    }
                    s.locals.truncate(base); s.values.truncate(values_base); s.frames.pop();
                    if s.frames.is_empty() { return Ok(value); }
                    // SRET: materialize callee-written fields into the
                    // caller frame's pending backing slots (mirrors the
                    // reference_eval Call arm).
                    if let Some(caller) = s.frames.last_mut() {
                        if !caller.sret_pending.is_empty() {
                            let pending = std::mem::take(&mut caller.sret_pending);
                            let cbase = caller.locals_base;
                            for (slot, id) in pending {
                                let words = s.heap.sret_take(id)?;
                                if cbase + slot >= s.locals.len() { return Err(EvalError::Bounds); }
                                s.locals[cbase + slot] = Some(Value::Array(words));
                            }
                        }
                        if !caller.slice_pending.is_empty() {
                            let pending = std::mem::take(&mut caller.slice_pending);
                            let cbase = caller.locals_base;
                            for (slot, buffer) in pending {
                                let words = s.heap.words_snapshot(buffer)?;
                                if cbase + slot >= s.locals.len() { return Err(EvalError::Bounds); }
                                let cur = s.locals[cbase + slot].clone().ok_or(EvalError::Uninitialized)?;
                                let Value::Array(old_elems) = cur else { return Err(EvalError::Type) };
                                let mut elems = old_elems;
                                for i in 0..elems.len().min(words.len()) { elems[i] = words[i].clone(); }
                                s.locals[cbase + slot] = Some(Value::Array(elems));
                            }
                        }
                    }
                    push(&mut s.values, value, self.limits.values)?;
                }
                Op::BufAlloc { kind } => {
                    let n = int_value(pop(&mut s.values, frame.values_base)?)?;
                    if n < 0 { return Err(EvalError::Type); }
                    let ordinal = s.heap.alloc(n as usize, if *kind == 0 { HeapKind::Buffer } else { HeapKind::Dma })?;
                    push(&mut s.values, Value::Heap(ordinal), self.limits.values)?;
                }
                Op::BufWrite => {
                    let val = pop(&mut s.values, frame.values_base)?;
                    let idx = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let buf = pop(&mut s.values, frame.values_base)?;
                    let Value::Heap(b) = buf else { return Err(EvalError::Type) };
                    let word = scalar_word(&val)?;
                    if let Some(canon) = s.heap.write_word(b, idx, word)? {
                        s.observations.push(Observation::HeapWrite { buffer: b, offset: (idx as usize) * 8, value: canon });
                    }
                    push(&mut s.values, Value::Void, self.limits.values)?;
                }
                Op::BufReadOr { target } => {
                    let idx = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let buf = pop(&mut s.values, frame.values_base)?;
                    let Value::Heap(b) = buf else { return Err(EvalError::Type) };
                    match s.heap.read_word(b, idx)? {
                        Some(v) => push(&mut s.values, v, self.limits.values)?,
                        None => frame.pc = *target,
                    }
                }
                Op::BufFree { kind } => {
                    let buf = pop(&mut s.values, frame.values_base)?;
                    let Value::Heap(b) = buf else { return Err(EvalError::Type) };
                    s.heap.free(b, if *kind == 0 { HeapKind::Buffer } else { HeapKind::Dma })?;
                    push(&mut s.values, Value::Void, self.limits.values)?;
                }
                Op::SliceFromBuf => {
                    let count = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let buf = pop(&mut s.values, frame.values_base)?;
                    let Value::Heap(b) = buf else { return Err(EvalError::Type) };
                    if count < 0 { return Err(EvalError::Type); }
                    let view = s.heap.make_view(b, count as usize)?;
                    push(&mut s.values, view, self.limits.values)?;
                }
                Op::SliceGet { elem_size, signed, bits, is_f32 } => {
                    let idx = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let view = pop(&mut s.values, frame.values_base)?;
                    let Value::Slice { buffer, offset, len } = view else { return Err(EvalError::Type) };
                    if idx < 0 || (idx as usize) >= len { return Err(EvalError::Bounds); }
                    let raw = s.heap.read_bytes(buffer, offset + (idx as usize) * (*elem_size as usize), *elem_size as usize)?;
                    let v = slice_get_value(raw, *signed, *bits, *is_f32);
                    push(&mut s.values, v, self.limits.values)?;
                }
                Op::SliceSet { elem_size, is_f32 } => {
                    let val = pop(&mut s.values, frame.values_base)?;
                    let idx = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let view = pop(&mut s.values, frame.values_base)?;
                    let Value::Slice { buffer, offset, len } = view else { return Err(EvalError::Type) };
                    if idx < 0 || (idx as usize) >= len { return Err(EvalError::Bounds); }
                    let mut word = scalar_word(&val)?;
                    if *is_f32 { word = (f64::from_bits(word as u64) as f32).to_bits() as i64; }
                    let byte_offset = offset + (idx as usize) * (*elem_size as usize);
                    let canon = s.heap.write_bytes(buffer, byte_offset, *elem_size as usize, word)?;
                    s.observations.push(Observation::HeapWrite { buffer, offset: byte_offset, value: canon });
                    push(&mut s.values, Value::Void, self.limits.values)?;
                }
                Op::SliceSubslice { elem_size } => {
                    let end = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let start = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let view = pop(&mut s.values, frame.values_base)?;
                    let Value::Slice { buffer, offset, len } = view else { return Err(EvalError::Type) };
                    // P8 defense-in-depth: subslicing a view whose
                    // owner was freed/resized is use-after-free
                    // even though it reads no memory -- reject
                    // like every deref (mirrors reference_eval).
                    s.heap.word_len(buffer)?;
                    if start < 0 || end < start || (end as usize) > len { return Err(EvalError::Type); }
                    push(&mut s.values, Value::Slice { buffer, offset: offset + (start as usize) * (*elem_size as usize), len: (end - start) as usize }, self.limits.values)?;
                }
                Op::BufLen => {
                    let v = pop(&mut s.values, frame.values_base)?;
                    let n = match v {
                        Value::Heap(b) => s.heap.word_len(b)?,
                        Value::Slice { len, .. } => len,
                        _ => return Err(EvalError::Type),
                    };
                    push(&mut s.values, Value::Int(n as i64), self.limits.values)?;
                }
                Op::StrByteAt { string } => {
                    let idx = int_value(pop(&mut s.values, frame.values_base)?)?;
                    let byte = self.strings.get(*string)
                        .and_then(|s| if idx >= 0 && (idx as usize) < s.len() { Some(s[idx as usize] as i64) } else { None })
                        .unwrap_or(-1);
                    push(&mut s.values, Value::Int(byte), self.limits.values)?;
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

fn index_load(locals: &[Option<Value>], base: usize, slot: usize, idx: i64) -> Result<Value, EvalError> {
    let cell = locals.get(base + slot).ok_or(EvalError::Bounds)?;
    match cell.as_ref().ok_or(EvalError::Uninitialized)? {
        Value::Array(elems) => {
            if idx < 0 || (idx as usize) >= elems.len() { return Err(EvalError::Bounds); }
            Ok(elems[idx as usize].clone())
        }
        _ => Err(EvalError::Type),
    }
}
fn index_load_or(locals: &[Option<Value>], base: usize, slot: usize, len: usize, idx: i64) -> Option<Value> {
    match locals.get(base + slot) {
        Some(Some(Value::Array(elems))) if idx >= 0 && (idx as usize) < len && (idx as usize) < elems.len() => Some(elems[idx as usize].clone()),
        _ => None,
    }
}
fn index_store(locals: &mut [Option<Value>], base: usize, slot: usize, idx: i64, v: Value) -> Result<(), EvalError> {
    let cell = locals.get_mut(base + slot).ok_or(EvalError::Bounds)?;
    match cell.as_mut().ok_or(EvalError::Uninitialized)? {
        Value::Array(elems) => {
            if idx < 0 || (idx as usize) >= elems.len() { return Err(EvalError::Bounds); }
            elems[idx as usize] = v; Ok(())
        }
        _ => Err(EvalError::Type),
    }
}
/// Bytecode-to-bytecode observed comparison (outcome + memory effects).
pub fn compare_call_observed(baseline: &PreparedProgram, candidate: &PreparedProgram, name: &str, args: &[Value], fuel: usize) -> ObservedComparison {
    let left = baseline.replay_record(name, args, fuel, &mut Scratch::default());
    let right = candidate.replay_record(name, args, fuel, &mut Scratch::default());
    match (&left.outcome, &right.outcome) {
        (Ok(a), Ok(b)) if a == b && left.observations == right.observations => ObservedComparison::AgreeOnCase { value: a.clone(), observations: left.observations },
        (Ok(_), Ok(_)) => ObservedComparison::Mismatch { baseline: left, candidate: right },
        _ => ObservedComparison::Inconclusive { baseline: left, candidate: right },
    }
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
    use crate::stdlib::StdFn::*;Some(match op{BlackBox|FloatToBits|BitsToFloat|IntToFloat|FloatToInt|Fsqrt|RsqrtFast|Fabs|Ffloor|Fceil|Ftrunc|Fround=>1,Fmin|Fmax|Copysign|MulHi64|UMulHi64|WrappingAdd|WrappingMul|SaturatingAdd|SaturatingSub=>2,Fma=>3,_=>return None})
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
    if op==MulHi64{let x=int_value(a[0].clone())?;let y=int_value(a[1].clone())?;return Ok(Value::Int(((x as i128*y as i128)>>64) as i64));}
    if op==UMulHi64{let x=int_value(a[0].clone())?;let y=int_value(a[1].clone())?;return Ok(Value::Int((((x as u64 as u128)*(y as u64 as u128))>>64) as u64 as i64));}
    // R2/D-R2-ARITH-2: wrapping/saturating i64 forms (tag 18-21 below).
    if op==WrappingAdd{let x=int_value(a[0].clone())?;let y=int_value(a[1].clone())?;return Ok(Value::Int(x.wrapping_add(y)));}
    if op==WrappingMul{let x=int_value(a[0].clone())?;let y=int_value(a[1].clone())?;return Ok(Value::Int(x.wrapping_mul(y)));}
    if op==SaturatingAdd{let x=int_value(a[0].clone())?;let y=int_value(a[1].clone())?;return Ok(Value::Int(x.saturating_add(y)));}
    if op==SaturatingSub{let x=int_value(a[0].clone())?;let y=int_value(a[1].clone())?;return Ok(Value::Int(x.saturating_sub(y)));}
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

// --- Portable replay: versioned byte serialization of a prepared program ---
// Untrusted input on decode: every count is bounded by the stored limits
// (themselves capped at the default ceilings) and by the remaining input
// length before allocation; jump/call/local references are validated.
// Decoding never panics on malformed input, it returns Err.
const REPLAY_MAGIC: &[u8; 4] = b"GVMP";
const REPLAY_VERSION: u8 = 5; // v5: TryResizeBuf (37) + SliceFromArray (38) ops; v4: struct schemas + SretBorrow/SretStore/FieldLoad ops (34/35/36), Ty::Struct/Sret tags (8/9); v3: per-function hidden-local count (DivOr temporaries); v2 added string table + Op::StrByteAt(33)

fn w_u8(out: &mut Vec<u8>, v: u8) { out.push(v); }
fn w_u64(out: &mut Vec<u8>, v: u64) { out.extend_from_slice(&v.to_le_bytes()); }
fn w_usize(out: &mut Vec<u8>, v: usize) { w_u64(out, v as u64); }
fn w_value(out: &mut Vec<u8>, v: &Value) {
    match v {
        Value::Int(i) => { w_u8(out, 0); w_u64(out, *i as u64); }
        Value::Bool(b) => { w_u8(out, 1); w_u8(out, *b as u8); }
        Value::FloatBits(b) => { w_u8(out, 2); w_u64(out, *b); }
        Value::Void => w_u8(out, 3),
        Value::Array(elems) => { w_u8(out, 4); w_usize(out, elems.len()); for e in elems { w_value(out, e); } }
        Value::Heap(b) => { w_u8(out, 5); w_u64(out, *b); }
        Value::Slice { buffer, offset, len } => { w_u8(out, 6); w_u64(out, *buffer); w_usize(out, *offset); w_usize(out, *len); }
    }
}
fn w_ty(out: &mut Vec<u8>, t: &Ty) {
    match t {
        Ty::Int => w_u8(out, 0), Ty::Bool => w_u8(out, 1), Ty::Float => w_u8(out, 2),
        Ty::Void => w_u8(out, 3), Ty::Unsupported => w_u8(out, 4),
        Ty::Array(elem, len) => { w_u8(out, 5); w_ty(out, elem); w_usize(out, *len); }
        Ty::Heap => w_u8(out, 6), Ty::Slice => w_u8(out, 7),
        Ty::Struct(fields) => { w_u8(out, 8); w_usize(out, fields.len()); for t in fields { w_ty(out, t); } }
        Ty::Sret(name) => { w_u8(out, 9); w_usize(out, name.len()); out.extend_from_slice(name.as_bytes()); }
    }
}
fn binop_tag(op: BinOp) -> u8 {
    use BinOp::*;
    match op { Add=>0, Sub=>1, Mul=>2, Div=>3, SafeDiv=>4, Rem=>5, BitAnd=>6, BitOr=>7, BitXor=>8,
        Shl=>9, Shr=>10, Eq=>11, Ne=>12, Lt=>13, Le=>14, Gt=>15, Ge=>16, And=>17, Or=>18 }
}
fn binop_from_tag(t: u8) -> Result<BinOp, EvalError> {
    use BinOp::*;
    Ok(match t { 0=>Add,1=>Sub,2=>Mul,3=>Div,4=>SafeDiv,5=>Rem,6=>BitAnd,7=>BitOr,8=>BitXor,
        9=>Shl,10=>Shr,11=>Eq,12=>Ne,13=>Lt,14=>Le,15=>Gt,16=>Ge,17=>And,18=>Or, _=>return Err(EvalError::Unsupported) })
}
fn unaryop_tag(op: UnaryOp) -> u8 { match op { UnaryOp::Neg=>0, UnaryOp::Not=>1, UnaryOp::BitNot=>2 } }
fn unaryop_from_tag(t: u8) -> Result<UnaryOp, EvalError> {
    Ok(match t { 0=>UnaryOp::Neg, 1=>UnaryOp::Not, 2=>UnaryOp::BitNot, _=>return Err(EvalError::Unsupported) })
}
fn fp_tag(op: crate::stdlib::StdFn) -> u8 {
    use crate::stdlib::StdFn::*;
    match op { BlackBox=>0, FloatToBits=>1, BitsToFloat=>2, IntToFloat=>3, FloatToInt=>4, Fsqrt=>5,
        RsqrtFast=>6, Fabs=>7, Ffloor=>8, Fceil=>9, Ftrunc=>10, Fround=>11, Fmin=>12, Fmax=>13,
        Copysign=>14, Fma=>15, MulHi64=>16, UMulHi64=>17, WrappingAdd=>18, WrappingMul=>19,
        SaturatingAdd=>20, SaturatingSub=>21, _=>255 }
}
fn fp_from_tag(t: u8) -> Result<crate::stdlib::StdFn, EvalError> {
    use crate::stdlib::StdFn::*;
    Ok(match t { 0=>BlackBox,1=>FloatToBits,2=>BitsToFloat,3=>IntToFloat,4=>FloatToInt,5=>Fsqrt,
        6=>RsqrtFast,7=>Fabs,8=>Ffloor,9=>Fceil,10=>Ftrunc,11=>Fround,12=>Fmin,13=>Fmax,
        14=>Copysign,15=>Fma,16=>MulHi64,17=>UMulHi64,18=>WrappingAdd,19=>WrappingMul,
        20=>SaturatingAdd,21=>SaturatingSub, _=>return Err(EvalError::Unsupported) })
}
fn err_tag(e: &EvalError) -> u8 {
    match e { EvalError::Unsupported=>0, EvalError::Uninitialized=>1, EvalError::Type=>2, EvalError::Bounds=>3,
        EvalError::ZeroDivisor=>4, EvalError::Overflow=>5, EvalError::Fuel=>6, EvalError::MissingFunction=>7,
        EvalError::Arity=>8, EvalError::ResourceLimit=>9 }
}
fn err_from_tag(t: u8) -> Result<EvalError, EvalError> {
    Ok(match t { 0=>EvalError::Unsupported,1=>EvalError::Uninitialized,2=>EvalError::Type,3=>EvalError::Bounds,
        4=>EvalError::ZeroDivisor,5=>EvalError::Overflow,6=>EvalError::Fuel,7=>EvalError::MissingFunction,
        8=>EvalError::Arity,9=>EvalError::ResourceLimit, _=>return Err(EvalError::Unsupported) })
}
fn w_op(out: &mut Vec<u8>, op: &Op) {
    match op {
        Op::Tick => w_u8(out, 0),
        Op::Nop => w_u8(out, 1),
        Op::Const(v) => { w_u8(out, 2); w_value(out, v); }
        Op::Load(s) => { w_u8(out, 3); w_usize(out, *s); }
        Op::Store(s) => { w_u8(out, 4); w_usize(out, *s); }
        Op::Drop => w_u8(out, 5),
        Op::Dup => w_u8(out, 6),
        Op::MakeArray(n) => { w_u8(out, 7); w_usize(out, *n); }
        Op::MakeArrayRepeat(n) => { w_u8(out, 8); w_usize(out, *n); }
        Op::IndexLoad(s) => { w_u8(out, 9); w_usize(out, *s); }
        Op::IndexLoadOr { slot, len, target } => { w_u8(out, 10); w_usize(out, *slot); w_usize(out, *len); w_usize(out, *target); }
        Op::IndexStore(s) => { w_u8(out, 11); w_usize(out, *s); }
        Op::Unary(u) => { w_u8(out, 12); w_u8(out, unaryop_tag(*u)); }
        Op::Binary(b) => { w_u8(out, 13); w_u8(out, binop_tag(*b)); }
        Op::FloatBinary(b) => { w_u8(out, 14); w_u8(out, binop_tag(*b)); }
        Op::Fma => w_u8(out, 15),
        Op::FpIntrinsic(f, n) => { w_u8(out, 16); w_u8(out, fp_tag(*f)); w_usize(out, *n); }
        Op::CheckBool => w_u8(out, 17),
        Op::Jump(t) => { w_u8(out, 18); w_usize(out, *t); }
        Op::BranchFalse(t) => { w_u8(out, 19); w_usize(out, *t); }
        Op::ShortCircuit { is_or, target } => { w_u8(out, 20); w_u8(out, *is_or as u8); w_usize(out, *target); }
        Op::Call { function, arguments } => { w_u8(out, 21); w_usize(out, *function); w_usize(out, *arguments); }
        Op::Return => w_u8(out, 22),
        Op::Fail(e) => { w_u8(out, 23); w_u8(out, err_tag(e)); }
        Op::BufAlloc { kind } => { w_u8(out, 24); w_u8(out, *kind); }
        Op::BufFree { kind } => { w_u8(out, 25); w_u8(out, *kind); }
        Op::BufWrite => w_u8(out, 26),
        Op::BufReadOr { target } => { w_u8(out, 27); w_usize(out, *target); }
        Op::SliceFromBuf => w_u8(out, 28),
        Op::SliceGet { elem_size, signed, bits, is_f32 } => { w_u8(out, 29); w_u8(out, *elem_size); w_u8(out, *signed as u8); w_u8(out, *bits); w_u8(out, *is_f32 as u8); }
        Op::SliceSet { elem_size, is_f32 } => { w_u8(out, 30); w_u8(out, *elem_size); w_u8(out, *is_f32 as u8); }
        Op::SliceSubslice { elem_size } => { w_u8(out, 31); w_u8(out, *elem_size); }
        Op::BufLen => w_u8(out, 32),
        Op::StrByteAt { string } => { w_u8(out, 33); w_usize(out, *string); }
        Op::SretBorrow { slot } => { w_u8(out, 34); w_usize(out, *slot); }
        Op::SretStore { field } => { w_u8(out, 35); w_usize(out, *field); }
        Op::FieldLoad { slot, offset } => { w_u8(out, 36); w_usize(out, *slot); w_usize(out, *offset); }
        Op::TryResizeBuf => w_u8(out, 37),
        Op::SliceFromArray { slot } => { w_u8(out, 38); w_usize(out, *slot); }
    }
}

struct Cursor<'a> { bytes: &'a [u8], pos: usize }
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], EvalError> {
        let end = self.pos.checked_add(n).ok_or(EvalError::ResourceLimit)?;
        let out = self.bytes.get(self.pos..end).ok_or(EvalError::Unsupported)?;
        self.pos = end; Ok(out)
    }
    fn u8(&mut self) -> Result<u8, EvalError> { Ok(self.take(1)?[0]) }
    fn u64(&mut self) -> Result<u64, EvalError> { Ok(u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| EvalError::Unsupported)?)) }
    fn usize(&mut self) -> Result<usize, EvalError> { usize::try_from(self.u64()?).map_err(|_| EvalError::ResourceLimit) }
    fn bounded(&self, count: usize, cap: usize) -> Result<(), EvalError> {
        // Each encoded item costs at least one byte; reject absurd counts
        // before allocating based on them.
        if count > cap || count > self.bytes.len() - self.pos { return Err(EvalError::ResourceLimit); }
        Ok(())
    }
    fn value(&mut self, depth: usize) -> Result<Value, EvalError> {
        if depth > 64 { return Err(EvalError::ResourceLimit); }
        Ok(match self.u8()? {
            0 => Value::Int(self.u64()? as i64),
            1 => { let b = self.u8()?; if b > 1 { return Err(EvalError::Unsupported); } Value::Bool(b == 1) }
            2 => Value::FloatBits(self.u64()?),
            3 => Value::Void,
            4 => {
                let n = self.usize()?;
                self.bounded(n, 1_000_000)?;
                let mut elems = Vec::new();
                for _ in 0..n { elems.push(self.value(depth + 1)?); }
                Value::Array(elems)
            }
            5 => Value::Heap(self.u64()?),
            6 => { let buffer = self.u64()?; let offset = self.usize()?; let len = self.usize()?; Value::Slice { buffer, offset, len } }
            _ => return Err(EvalError::Unsupported),
        })
    }
    fn ty(&mut self, depth: usize) -> Result<Ty, EvalError> {
        if depth > 64 { return Err(EvalError::ResourceLimit); }
        Ok(match self.u8()? {
            0 => Ty::Int, 1 => Ty::Bool, 2 => Ty::Float, 3 => Ty::Void, 4 => Ty::Unsupported,
            5 => { let elem = Box::new(self.ty(depth + 1)?); let len = self.usize()?; Ty::Array(elem, len) }
            6 => Ty::Heap, 7 => Ty::Slice,
            8 => { let n = self.usize()?; self.bounded(n, 1_000_000)?; let mut fields = Vec::new(); for _ in 0..n { fields.push(self.ty(depth + 1)?); } Ty::Struct(fields) }
            9 => { let n = self.usize()?; self.bounded(n, 1_000_000)?; let name = String::from_utf8(self.take(n)?.to_vec()).map_err(|_| EvalError::Unsupported)?; Ty::Sret(name) }
            _ => return Err(EvalError::Unsupported),
        })
    }
    fn op(&mut self) -> Result<Op, EvalError> {
        Ok(match self.u8()? {
            0 => Op::Tick, 1 => Op::Nop,
            2 => Op::Const(self.value(0)?),
            3 => Op::Load(self.usize()?),
            4 => Op::Store(self.usize()?),
            5 => Op::Drop, 6 => Op::Dup,
            7 => Op::MakeArray(self.usize()?),
            8 => Op::MakeArrayRepeat(self.usize()?),
            9 => Op::IndexLoad(self.usize()?),
            10 => { let slot = self.usize()?; let len = self.usize()?; let target = self.usize()?; Op::IndexLoadOr { slot, len, target } }
            11 => Op::IndexStore(self.usize()?),
            12 => Op::Unary(unaryop_from_tag(self.u8()?)?),
            13 => Op::Binary(binop_from_tag(self.u8()?)?),
            14 => Op::FloatBinary(binop_from_tag(self.u8()?)?),
            15 => Op::Fma,
            16 => { let f = fp_from_tag(self.u8()?)?; let n = self.usize()?; Op::FpIntrinsic(f, n) }
            17 => Op::CheckBool,
            18 => Op::Jump(self.usize()?),
            19 => Op::BranchFalse(self.usize()?),
            20 => { let b = self.u8()?; if b > 1 { return Err(EvalError::Unsupported); } let target = self.usize()?; Op::ShortCircuit { is_or: b == 1, target } }
            21 => { let function = self.usize()?; let arguments = self.usize()?; Op::Call { function, arguments } }
            22 => Op::Return,
            24 => { let kind = self.u8()?; if kind > 1 { return Err(EvalError::Unsupported); } Op::BufAlloc { kind } }
            25 => { let kind = self.u8()?; if kind > 1 { return Err(EvalError::Unsupported); } Op::BufFree { kind } }
            26 => Op::BufWrite,
            27 => Op::BufReadOr { target: self.usize()? },
            28 => Op::SliceFromBuf,
            29 => { let elem_size = self.u8()?; let signed = self.u8()?; let bits = self.u8()?; let is_f32 = self.u8()?;
                  if !matches!(elem_size, 1|2|4|8) || bits == 0 || bits > 64 || signed > 1 || is_f32 > 1 { return Err(EvalError::Unsupported); }
                  Op::SliceGet { elem_size, signed: signed == 1, bits, is_f32: is_f32 == 1 } }
            30 => { let elem_size = self.u8()?; let is_f32 = self.u8()?;
                  if !matches!(elem_size, 1|2|4|8) || is_f32 > 1 { return Err(EvalError::Unsupported); }
                  Op::SliceSet { elem_size, is_f32: is_f32 == 1 } }
            31 => { let elem_size = self.u8()?; if !matches!(elem_size, 1|2|4|8) { return Err(EvalError::Unsupported); } Op::SliceSubslice { elem_size } }
            32 => Op::BufLen,
            33 => { let string = self.usize()?; Op::StrByteAt { string } }
            34 => { let slot = self.usize()?; Op::SretBorrow { slot } }
            35 => { let field = self.usize()?; Op::SretStore { field } }
            36 => { let slot = self.usize()?; let offset = self.usize()?; Op::FieldLoad { slot, offset } }
            37 => Op::TryResizeBuf,
            38 => { let slot = self.usize()?; Op::SliceFromArray { slot } }
            23 => Op::Fail(err_from_tag(self.u8()?)?),
            _ => return Err(EvalError::Unsupported),
        })
    }
}

impl PreparedProgram {
    /// Serialize to the versioned portable format (deterministic: functions
    /// are stored in index order with their names, never in HashMap order).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(REPLAY_MAGIC);
        w_u8(&mut out, REPLAY_VERSION);
        for v in [self.limits.functions, self.limits.instructions, self.limits.preparation_tasks,
                  self.limits.nesting, self.limits.locals_per_frame, self.limits.frames,
                  self.limits.live_locals, self.limits.values, self.limits.symbol_bytes] {
            w_usize(&mut out, v);
        }
        w_usize(&mut out, self.string_count);
        for s in &self.strings { w_usize(&mut out, s.len()); out.extend_from_slice(s); }
        w_usize(&mut out, self.functions.len());
        for (index, f) in self.functions.iter().enumerate() {
            let name = self.names.iter().find(|(_, &i)| i == index).map(|(n, _)| n.as_str()).unwrap_or("");
            w_usize(&mut out, name.len());
            out.extend_from_slice(name.as_bytes());
            w_usize(&mut out, f.locals);
            w_usize(&mut out, f.hidden);
            w_ty(&mut out, &f.ret);
            w_usize(&mut out, f.params.len());
            for (t, slot) in &f.params { w_ty(&mut out, t); w_usize(&mut out, *slot); }
            w_usize(&mut out, f.code.len());
            for ins in &f.code { w_usize(&mut out, ins.fuel); w_op(&mut out, &ins.op); }
        }
        w_usize(&mut out, self.structs.len());
        for (name, fields) in &self.structs {
            w_usize(&mut out, name.len()); out.extend_from_slice(name.as_bytes());
            w_usize(&mut out, fields.len());
            for t in fields { w_ty(&mut out, t); }
        }
        out
    }
    /// Decode a prepared program from portable bytes. Malformed or
    /// out-of-bound input is an Err, never a panic; references (jump/call/
    /// local slots) and intrinsic arities are validated before use.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, EvalError> {
        let mut c = Cursor { bytes, pos: 0 };
        if c.take(4)? != REPLAY_MAGIC { return Err(EvalError::Unsupported); }
        if c.u8()? != REPLAY_VERSION { return Err(EvalError::Unsupported); }
        let d = Limits::default();
        let ceilings = [d.functions, d.instructions, d.preparation_tasks, d.nesting,
                        d.locals_per_frame, d.frames, d.live_locals, d.values, d.symbol_bytes];
        let mut stored = [0usize; 9];
        for (slot, ceil) in stored.iter_mut().zip(ceilings) {
            *slot = c.usize()?;
            if *slot > ceil { return Err(EvalError::ResourceLimit); }
        }
        let limits = Limits {
            functions: stored[0], instructions: stored[1], preparation_tasks: stored[2],
            nesting: stored[3], locals_per_frame: stored[4], frames: stored[5],
            live_locals: stored[6], values: stored[7], symbol_bytes: stored[8],
        };
        let string_count = c.usize()?;
        if string_count > 1_000_000 { return Err(EvalError::ResourceLimit); }
        let mut strings: Vec<Vec<u8>> = Vec::new();
        for _ in 0..string_count {
            let len = c.usize()?;
            strings.push(c.take(len)?.to_vec());
        }
        let n_functions = c.usize()?;
        c.bounded(n_functions, limits.functions)?;
        let mut names: HashMap<String, usize> = HashMap::new();
        let mut functions: Vec<Function> = Vec::new();
        let mut total_instructions = 0usize;
        let mut symbol_budget = limits.symbol_bytes;
        for index in 0..n_functions {
            let name_len = c.usize()?;
            c.bounded(name_len, limits.symbol_bytes)?;
            symbol_budget = symbol_budget.checked_sub(name_len).ok_or(EvalError::ResourceLimit)?;
            let name = String::from_utf8(c.take(name_len)?.to_vec()).map_err(|_| EvalError::Unsupported)?;
            if names.insert(name, index).is_some() { return Err(EvalError::Unsupported); }
            let locals = c.usize()?;
            if locals > limits.locals_per_frame { return Err(EvalError::ResourceLimit); }
            let hidden = c.usize()?;
            if locals.saturating_add(hidden) > limits.locals_per_frame { return Err(EvalError::ResourceLimit); }
            let ret = c.ty(0)?;
            let n_params = c.usize()?;
            c.bounded(n_params, limits.locals_per_frame)?;
            let mut params = Vec::new();
            for _ in 0..n_params {
                let t = c.ty(0)?;
                let slot = c.usize()?;
                if slot >= locals { return Err(EvalError::Bounds); }
                params.push((t, slot));
            }
            let n_code = c.usize()?;
            c.bounded(n_code, limits.instructions)?;
            total_instructions = total_instructions.checked_add(n_code).ok_or(EvalError::ResourceLimit)?;
            if total_instructions > limits.instructions { return Err(EvalError::ResourceLimit); }
            let mut code = Vec::new();
            for _ in 0..n_code {
                let fuel = c.usize()?;
                let op = c.op()?;
                code.push(Instruction { fuel, op });
            }
            functions.push(Function { code, params, ret, locals, hidden });
        }
        let struct_count = c.usize()?;
        c.bounded(struct_count, 1_000_000)?;
        let mut structs: Vec<(String, Vec<Ty>)> = Vec::new();
        for _ in 0..struct_count {
            let name_len = c.usize()?;
            c.bounded(name_len, 1_000_000)?;
            let name = String::from_utf8(c.take(name_len)?.to_vec()).map_err(|_| EvalError::Unsupported)?;
            let field_count = c.usize()?;
            c.bounded(field_count, 1_000_000)?;
            let mut fields = Vec::new();
            for _ in 0..field_count { fields.push(c.ty(0)?); }
            structs.push((name, fields));
        }
        if c.pos != bytes.len() { return Err(EvalError::Unsupported); }
        for f in &functions {
            for ins in &f.code {
                match &ins.op {
                    Op::Jump(t) | Op::BranchFalse(t) | Op::ShortCircuit { target: t, .. } => {
                        if *t >= f.code.len() { return Err(EvalError::Bounds); }
                    }
                    Op::Call { function, .. } => {
                        if *function >= functions.len() { return Err(EvalError::Bounds); }
                    }
                    Op::Load(s) | Op::Store(s) => {
                        if *s >= f.locals + f.hidden { return Err(EvalError::Bounds); }
                    }
                    Op::IndexLoad(s) | Op::IndexStore(s) => {
                        if *s >= f.locals { return Err(EvalError::Bounds); }
                    }
                    Op::IndexLoadOr { slot, target, .. } => {
                        if *slot >= f.locals || *target >= f.code.len() { return Err(EvalError::Bounds); }
                    }
                    Op::MakeArrayRepeat(n) => {
                        if *n > 1_000_000 { return Err(EvalError::ResourceLimit); }
                    }
                    Op::FpIntrinsic(op, n) => {
                        if fp_arity(*op) != Some(*n) { return Err(EvalError::Unsupported); }
                    }
                    Op::StrByteAt { string } => {
                        if *string >= strings.len() { return Err(EvalError::Bounds); }
                    }
                    Op::FieldLoad { slot, .. } => {
                        if *slot >= f.locals { return Err(EvalError::Bounds); }
                    }
                    Op::SretBorrow { slot } => {
                        if *slot != usize::MAX && *slot >= f.locals { return Err(EvalError::Bounds); }
                    }
                    Op::SliceFromArray { slot } => {
                        if *slot != usize::MAX && *slot >= f.locals { return Err(EvalError::Bounds); }
                    }
                    _ => {}
                }
            }
        }
        Ok(Self { functions, names, limits, string_count, strings, structs })
    }
}
