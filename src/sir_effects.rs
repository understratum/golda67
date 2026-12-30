//! Body-derived transitive may-write summaries and bounded parameter snapshot
//! plans. Neither is a purity/termination or byte-validity proof.
//! No frontend `is_pure` bit or cross-revision cache is trusted.
use crate::{ast::*,diag::Diagnostic,sir_verify::expr_children,stdlib::StdFn,verifier_budget as vb};
use std::collections::{HashMap,HashSet,VecDeque};
use crate::sir_param_contracts::Contract;
pub(crate) struct Summary { pub may_write:bool,pub may_allocate:bool, pub contract:Option<Contract> }
#[derive(Default)]
pub(crate) struct Summaries<'a> { functions:HashMap<&'a str,Summary>, pub(crate) memory:crate::sir_memory_contracts::Contracts<'a> }
impl Summaries<'_> {
    pub(crate) fn may_write(&self,name:&str)->bool {self.functions.get(name).map_or(true,|s|s.may_write)}
    pub(crate) fn may_allocate(&self,name:&str)->bool{self.functions.get(name).is_some_and(|s|s.may_allocate)}
    pub(crate) fn contract(&self,name:&str)->Option<&Contract>{self.functions.get(name)?.contract.as_ref()}
}
fn error(msg:&str)->Diagnostic {Diagnostic::error("E0901",format!("memory effects: {msg}"),crate::span::Span::new(0,0),"unproved interprocedural memory effects")}
// Exhaustive classification: new StdFn variants require an explicit decision.
// Deliberately separate from is_pure(): ArraySort/ArrayReverse are mutating.
fn intrinsic_may_write(func:StdFn)->bool {
    use StdFn::*;
    match func {
        EmptyBuf|TryResizeBuf|HostCreateNew|HostRenameNew|HostClockRead|HostClockRes|HostMkdir|HostRemove|HostRename|HostOpenDir|HostSeek|HostTruncate|HostFstat|HostSocketLocal|HostSocketPeer|HostLstat|HostReadDir|HostRun|HostPollOne|HostPollMany|HostSocketOpen|HostSocketOpen6|HostSocketError|HostSocketDisconnect|HostSocketConnect|HostSocketBind|HostSocketConnect6|HostSocketMulticast|HostSocketBind6|HostSocketListen|HostSocketShutdown|HostSocketNonblocking|HostSocketAccept|HostSocketPair|HostXattrGet|HostXattrSet|HostXattrList|HostXattrRemove|HostInotifyOpen|HostInotifyAdd|HostInotifyRemove|HostTimerfdCreate|HostTimerfdSettime|HostTimerfdGettime|HostEpollOpen|HostEpollCtl|HostEpollWait|HostEpollPwait|HostEpollPwait2|HostMemfdCreate|HostReadv2|HostWritev2|HostPread|HostPwrite|HostPreadv|HostPwritev|HostPreadv2|HostPwritev2|HostVmsplice|HostFdDup3|HostFdPipe|HostFdDup|HostFdSync|HostFdDataSync|HostMemfdGetSeals|HostMemfdAddSeal|HostEventfdOpen|HostPidfdOpen|HostPidfdSendSignal|HostSocketOption|HostSocketTimeout|HostSocketMulticastInterface|HostSocketIpOption|HostSocketSend|HostSocketSendTo|HostSocketRecvFrom|HostSocketRecv|HostChmod|HostReadlink|HostSymlink|HostLinkat|HostGetcwd|HostUname|HostGetrandom|HostGetcpu|HostSysinfo|HostTimes|HostGetpriority|HostIoprioGet|HostSchedGetscheduler|HostSchedGetparam|HostSchedGetPriorityMin|HostSchedGetPriorityMax|HostSchedRrGetInterval|HostSchedGetattr|HostCapget|HostResIds|HostGroups|HostRlimit|HostRusage|HostRead|HostWrite|HostOpen|HostReadByte|HostWriteByte|HostClose|SretStore {..}|ArraySort|ArrayReverse|AllocBuf|BufWrite|FreeBuf|MapPages|ProtectPages|UnmapPages|MappedWrite|AdvisePages|Msync|Mincore|Mlock|Munlock|SliceSet {..}|        AtomicStore|AtomicFetchAdd|AtomicCas|BufCopy|BufFill|WriteFile|HostXattrPathGet|HostXattrPathSet|HostXattrPathList|HostXattrPathRemove|HostXattrLpathGet|HostXattrLpathSet|HostXattrLpathList|HostXattrLpathRemove|HostSocketSendMsg|HostSocketRecvMsg|HostSocketSendMmsg|HostSocketRecvMmsg|Mlock2|HostStatx|HostFstatat|HostStatfs|HostFstatfs|HostSetpgid|HostSetsid|HostSetpriority|HostSetrlimit|HostReadahead|HostOpenat2|HostPidfdGetfd|HostUtime|HostUtimes|HostFutimesat|HostUtimensat|HostRunAt|FutexWaitv|FutexWake|HostSigProcmask|HostSigpending|HostPselect|HostWaitid|HostSchedYield|HostSchedSetparam|HostSchedSetscheduler|HostSchedSetaffinity|HostSchedSetattr|
        DeviceClaim|DeviceRelease|MmioWrite|DmaAlloc|DmaWrite|DmaSubmit|DmaComplete|DmaFree|
        IrqClaim|IrqRelease|IrqEnable|IrqDisable|IrqAck=>true,
        SchedSpawn|SchedPoll|SchedValue|SchedYield|SchedSelect2|SchedSelect3|SchedRun|SchedFree|SchedCancel=>true,
        ChanCreate|ChanSend|ChanReceive|ChanClose|ChanFree=>true,
        IoFuture|IrqFuture|SchedIoPoll=>true,
        SchedMmap|SchedFork|SchedWait|SchedStore=>true,
        ScopedExecute {..}|ScopedRun {..}|ScopedWordCreate|ScopedWordDrop|ScopedWordLoad|ScopedWordStore|ScopedWordCas|ScopedWordWait|ScopedWordWake=>true,
        LinuxOsFileGuard|HostSignal|HostAccess|HostFaccessat|HostFaccessat2|HostFchmod|HostFchmodat|HostFchown|HostFchownat|HostLchown|HostMkdirat|HostTruncatePath|HostIdentity|HostSessionQuery|HostGroupsCount|HostEnvCount|HostEnvAt|HostArgCount|HostArgAt|Print|Println|Eprintln|PrintInt|PrintHex|PrintBool|Abs|Min|Max|Clamp|Pow|
        Isqrt|Gcd|Lcm|DivOr|ModOr|DivCeil|ModPow|Fib|Factorial|Binom|IsPrime|
        SinFixed|CosFixed|Lerp|WrappingAdd|WrappingMul|SaturatingAdd|SaturatingSub|
        Popcnt|Clz|Ctz|Bswap|Rotl|Rotr|BitGet|BitSet|BitClear|BitToggle|ReverseBits|
        Parity|IsPowerOfTwo|NextPow2|PackU32|UnpackLo|UnpackHi|Len|GetOr|ArraySum|
        ArrayMin|ArrayMax|DotProduct|ArrayContains|ArrayCount|BinarySearch|BufRead|BufLen|DropEmptyMappedPages|MappedLen|MappedRead|
        StrLen|StrEq|StrStartsWith|StrEndsWith|StrContains|StrFind|StrByteAt|StrParseInt|
        StrCountByte|StrIsAscii|Fnv1a64|Wyhash64|Splitmix64|SiphashRound|Crc32Int|Crc32c|
        ChaChaQuarter|ConstantTimeEq|XorCipher64|RandNext|RandRange|HexNibble|Base64EncodedLen|
        PrintJsonKvInt|PrintJsonKvStr|ClockNs|Rdtsc|BlackBox|Exit|Fence|Assert|AssertEq|AssertNe|
        Fma|Fsqrt|RsqrtFast|FloatToBits|BitsToFloat|IntToFloat|FloatToInt|SwissMatchMask|
        SretBorrow|SharedBorrow|SharedRead {..}|EytzingerSearch|Utf8IsValid|StrParseFloat|SliceFromArray|SliceFromBuf|SliceLen|
        SliceGet {..}|SliceSum {..}|Fabs|Ffloor|Fceil|Ftrunc|Fround|Fmin|Fmax|Copysign|
        SpinLoopHint|AtomicLoad|GetPid|FileExists|FileSize|BytesAsStr|StrSlice|StrTrim|StrEqIgnoreCase|
        StrHash64|FatPtrRawPtr|FatPtrRawLen|FatPtrMake|SliceSubslice {..}|MulHi64|UMulHi64|
        HostFallocate|HostFadvise64|HostSyncFileRange|HostSyncfs|HostFlock|HostSendfile|HostCopyFileRange|HostSplice|HostTee|HostClockSleep|HostSigsuspend|HostSigtimedwait|HostSigqueue|HostTgSigqueue|HostSignalfd|HostTgkill|HostNanosleep|HostMembarrier|MmioRead|DmaRead|IrqPending|SchedLoad|SchedWorkers=>false,
    }
}
// A scoped call can allocate a temporary shared mapping or invoke a worker.
// Until worker effects and lifecycle are proved, do not infer that these
// operations preserve allocation-generation facts across a call.
fn intrinsic_may_allocate(func:StdFn)->bool {
    matches!(func,StdFn::EmptyBuf|StdFn::TryResizeBuf|StdFn::AllocBuf|StdFn::DmaAlloc|
        StdFn::ScopedWordCreate|StdFn::ScopedRun {..}|StdFn::ScopedExecute {..})
}
fn propagate(writes:&mut [bool],callers:&[Vec<usize>],mut fuel:usize)->Result<(),Diagnostic>{
    let mut queue:VecDeque<_>=writes.iter().enumerate().filter_map(|(i,&w)|w.then_some(i)).collect();
    while let Some(callee)=queue.pop_front(){for &caller in &callers[callee]{
        vb::charge_work(1,crate::span::Span::new(0,0))?;
        fuel=fuel.checked_sub(1).ok_or_else(||error("summary edge-work budget exceeded"))?;
        if !writes[caller]{writes[caller]=true;queue.push_back(caller);}
    }}Ok(())
}
/// Called only after structural/logical validation of the complete directory.
/// Unreachable operations remain in the may-effect summary deliberately.
pub(crate) fn analyze(p:&CompiledProgram,max_work:usize)->Result<Summaries<'_>,Diagnostic>{
    let directory:HashMap<_,_>=p.funcs.iter().enumerate().map(|(i,f)|(f.name.as_str(),i)).collect();
    // `writes` also counts stack-local aggregate materialization. Nested
    // expression replay needs the stricter caller-visible memory effect: local
    // struct/array updates are safe, but writes through slices/SRET and all
    // allocations remain effectful.
    let mut writes=vec![false;p.funcs.len()];let mut nested_writes=vec![false;p.funcs.len()];let mut allocations=vec![false;p.funcs.len()];let mut callers=vec![Vec::new();p.funcs.len()];let mut fuel=max_work;
    for (fi,f) in p.funcs.iter().enumerate(){
        let mut stmts:Vec<_>=f.body.iter().collect();let mut exprs=Vec::new();
        while let Some(s)=stmts.pop(){
            vb::charge_node(crate::span::Span::new(0,0))?;
            fuel=fuel.checked_sub(1).ok_or_else(||error("summary traversal budget exceeded"))?;
            match s {
                SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>{
                    writes[fi]|=matches!(f.locals[*slot].ty,Type::Array(..)|Type::Struct(_));exprs.push(init);
                }
                SirStmt::IndexAssign {base_slot,idx,val}=>{writes[fi]=true;nested_writes[fi]|=!matches!(f.locals[*base_slot].ty,Type::Array(..));exprs.extend([idx,val]);}
                SirStmt::FieldAssign {base_slot,val,..}=>{writes[fi]=true;nested_writes[fi]|=matches!(f.locals[*base_slot].ty,Type::Sret(_));exprs.push(val);}
                SirStmt::Expr(e)|SirStmt::Return(Some(e))=>exprs.push(e),
                SirStmt::If {cond,then_body,else_body}=>{exprs.push(cond);stmts.extend(then_body);stmts.extend(else_body);}
                SirStmt::While {cond,body}=>{exprs.push(cond);stmts.extend(body);}
                SirStmt::ForRange {start,end,body,..}=>{exprs.extend([start,end]);stmts.extend(body);}
                SirStmt::Switch {scrut,cases,default_body}=>{exprs.push(scrut);for (_,body) in cases{stmts.extend(body);}stmts.extend(default_body);}
                SirStmt::CfgGraph {blocks,..}=>for b in blocks{stmts.extend(&b.stmts);match &b.term{SirCfgTerm::Branch {cond,..}|SirCfgTerm::Return(Some(cond))=>exprs.push(cond),_=>{}}},
                SirStmt::TailCallSelf {args}=>exprs.extend(args), // A self edge cannot introduce a new write site.
                SirStmt::SimdVecLoop {len,..}=>{writes[fi]|=*len!=0;nested_writes[fi]|=*len!=0;}
                SirStmt::Prefetch {idx,..}=>exprs.push(idx),
                SirStmt::Return(None)|SirStmt::Break|SirStmt::Continue=>{},
            }
        }
        while let Some(e)=exprs.pop(){
            vb::charge_node(crate::span::Span::new(0,0))?;
            fuel=fuel.checked_sub(1).ok_or_else(||error("summary traversal budget exceeded"))?;
            match e {
                SirExpr::Call {func_name,..}=>{
                    let callee=*directory.get(func_name.as_str()).ok_or_else(||error("unknown callee"))?;callers[callee].push(fi);
                }
                SirExpr::StdCall {func,..}=>{let effect=intrinsic_may_write(*func);writes[fi]|=effect;nested_writes[fi]|=effect;allocations[fi]|=intrinsic_may_allocate(*func);},
                SirExpr::ArrayLit {..}|SirExpr::ArrayRepeat {..}|SirExpr::StructLit {..}=>writes[fi]=true,
                _=>{},
            }
            exprs.extend(expr_children(e));
        }
    }
    propagate(&mut writes,&callers,max_work)?;propagate(&mut allocations,&callers,max_work)?;propagate(&mut nested_writes,&callers,max_work)?;
    let readonly=p.funcs.iter().zip(&nested_writes).zip(&allocations).filter_map(|((f,may_write),may_allocate)|(!*may_write&&!*may_allocate).then_some(f.name.as_str())).collect();
    vb::set_pass("parameter_contracts");
    let mut contracts=crate::sir_param_contracts::analyze(p,max_work,&callers)?;
    vb::set_pass("effects");
    let functions=p.funcs.iter().zip(writes).zip(allocations).map(|((f,may_write),may_allocate)|(f.name.as_str(),Summary {may_write,may_allocate,contract:contracts.remove(f.name.as_str())})).collect();
    vb::set_pass("memory_contracts");
    let memory=crate::sir_memory_contracts::Contracts::analyze_with_readonly(p,max_work,readonly)?;
    vb::set_pass("effects");
    Ok(Summaries {functions,memory})
}


// Final-SIR admission for compiler-lowered parallel workers. This is separate
// from `StdFn::is_pure` and from the frontend's source-level checks: raw SIR
// can be supplied by an embedding application without those checks. The
// allowlist is deliberately explicit; new intrinsics fail closed.
fn intrinsic_restricted_pure(func: StdFn) -> bool {
    use StdFn::*;
    matches!(func,
        Abs | Min | Max | Clamp | Pow | Isqrt | Gcd | Lcm | DivOr | ModOr |
        DivCeil | ModPow | Fib | Factorial | Binom | IsPrime | SinFixed |
        CosFixed | Lerp | WrappingAdd | WrappingMul | SaturatingAdd |
        SaturatingSub | Popcnt | Clz | Ctz | Bswap | Rotl | Rotr | BitGet |
        BitSet | BitClear | BitToggle | ReverseBits | Parity | IsPowerOfTwo |
        NextPow2 | PackU32 | UnpackLo | UnpackHi | Len | GetOr | ArraySum |
        ArrayMin | ArrayMax | DotProduct | ArrayContains | ArrayCount |
        BinarySearch | BufRead | BufLen | StrLen | StrEq | StrStartsWith |
        StrEndsWith | StrContains | StrFind | StrByteAt | StrParseInt |
        StrCountByte | StrIsAscii | Fnv1a64 | Wyhash64 | Splitmix64 |
        SiphashRound | Crc32Int | Crc32c | ChaChaQuarter | ConstantTimeEq |
        XorCipher64 | HexNibble | Base64EncodedLen | Fma | Fsqrt |
        RsqrtFast | FloatToBits | BitsToFloat | IntToFloat | FloatToInt |
        SwissMatchMask | EytzingerSearch | Utf8IsValid | StrParseFloat |
        SliceFromArray | SliceLen | SliceGet { .. } | SliceSum { .. } |
        Fabs | Ffloor | Fceil | Ftrunc | Fround | Fmin | Fmax | Copysign |
        BytesAsStr | StrSlice | StrTrim | StrEqIgnoreCase | StrHash64 |
        FatPtrRawPtr | FatPtrRawLen | FatPtrMake | SliceSubslice { .. } |
        MulHi64 | UMulHi64
    )
}

fn collect_declared_slots(statements: &[SirStmt], slots: &mut HashSet<usize>) -> Result<(),Diagnostic> {
    let mut pending: Vec<&SirStmt> = statements.iter().collect();
    while let Some(statement) = pending.pop() {
        vb::charge_node(crate::span::Span::new(0,0))?;
        match statement {
            SirStmt::Let { slot, .. } => { slots.insert(*slot); }
            SirStmt::If { then_body, else_body, .. } => {
                pending.extend(else_body);
                pending.extend(then_body);
            }
            SirStmt::While { body, .. } => pending.extend(body),
            SirStmt::ForRange { iter_slot, body, .. } => {
                slots.insert(*iter_slot);
                pending.extend(body);
            }
            SirStmt::Switch { cases, default_body, .. } => {
                pending.extend(default_body);
                for (_, body) in cases { pending.extend(body); }
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for block in blocks { pending.extend(&block.stmts); }
            }
            SirStmt::Assign { .. } | SirStmt::IndexAssign { .. } |
            SirStmt::FieldAssign { .. } | SirStmt::Expr(_) | SirStmt::Return(_) |
            SirStmt::Break | SirStmt::Continue | SirStmt::TailCallSelf { .. } |
            SirStmt::SimdVecLoop { .. } | SirStmt::Prefetch { .. } => {}
        }
    }
    Ok(())
}

struct ParallelAnalysis<'a> {
    program: &'a CompiledProgram,
    directory: HashMap<&'a str, usize>,
    effects: Vec<bool>,
    callers: Vec<Vec<usize>>,
    let_slots: Vec<HashSet<usize>>,
    parameter_slots: Vec<HashSet<usize>>,
    structs: HashMap<&'a str, &'a StructDef>,
    enums: HashSet<&'a str>,
    fuel: usize,
}

impl<'a> ParallelAnalysis<'a> {
    fn new(program: &'a CompiledProgram, effects: Vec<bool>, fuel: usize) -> Result<Self,Diagnostic> {
        let directory = program.funcs.iter().enumerate()
            .map(|(index, function)| (function.name.as_str(), index)).collect();
        let callers = vec![Vec::new(); program.funcs.len()];
        let mut let_slots = Vec::with_capacity(program.funcs.len());
        for function in &program.funcs {
            let mut slots = HashSet::new();
            collect_declared_slots(&function.body, &mut slots)?;
            let_slots.push(slots);
        }
        let parameter_slots = program.funcs.iter().map(|function| {
            function.params.iter().map(|(_, _, slot)| *slot).collect()
        }).collect();
        let structs = program.structs.iter().map(|definition| (definition.name.as_str(), definition)).collect();
        let enums = program.enums.iter().map(|definition| definition.name.as_str()).collect();
        Ok(Self { program, directory, effects, callers, let_slots, parameter_slots, structs, enums, fuel })
    }

    fn plain_type(&self, ty: &Type, depth: usize) -> bool {
        if depth > 64 { return false; }
        match ty {
            Type::Int(_) | Type::BitInt { .. } | Type::Float(_) | Type::F32 |
            Type::Bool | Type::I64x4 | Type::F64x4 | Type::Str => true,
            Type::Array(element, _) => self.plain_type(element, depth + 1),
            Type::Struct(name) => {
                let Some(definition) = self.structs.get(name.as_str()) else { return false; };
                for (_, field) in &definition.fields {
                    if !self.plain_type(field, depth + 1) { return false; }
                }
                true
            }
            Type::Enum(name) => self.enums.contains(name.as_str()),
            _ => false,
        }
    }

    fn plain_scalar_type(&self, ty: &Type, depth: usize) -> bool {
        self.plain_type(ty, depth) && !matches!(ty, Type::Array(..) | Type::Struct(_))
    }

    // A called function has a private stack frame. Scalar parameter writes and
    // writes to aggregates declared by that function are private; writes via
    // parameters, references, slices, or resource owners are not admitted.
    fn private_assignment(&self, function: usize, slot: usize) -> bool {
        let Some(local) = self.program.funcs[function].locals.get(slot) else { return false; };
        if matches!(local.ty, Type::Sret(_)) { return false; }
        if self.parameter_slots[function].contains(&slot) {
            self.plain_scalar_type(&local.ty, 0)
        } else {
            self.let_slots[function].contains(&slot) && self.plain_type(&local.ty, 0)
        }
    }

    fn private_aggregate(&self, function: usize, slot: usize) -> bool {
        let Some(local) = self.program.funcs[function].locals.get(slot) else { return false; };
        !self.parameter_slots[function].contains(&slot)
            && self.let_slots[function].contains(&slot)
            && self.plain_type(&local.ty, 0)
    }

    fn worker_private_aggregate(&self, function: usize, slot: usize, locals: &HashSet<usize>) -> bool {
        locals.contains(&slot) && self.private_aggregate(function, slot)
    }

    fn type_may_escape(&self, ty: &Type, depth: usize) -> bool {
        if depth > 64 { return true; }
        match ty {
            Type::Int(_) | Type::BitInt { .. } | Type::Float(_) | Type::F32 |
            Type::Bool | Type::I64x4 | Type::F64x4 | Type::Str | Type::Void => false,
            Type::Array(element, _) => self.type_may_escape(element, depth + 1),
            Type::Slice { elem, mutable } => *mutable || self.type_may_escape(elem, depth + 1),
            Type::Ref(inner) => self.type_may_escape(inner, depth + 1),
            Type::Struct(name) => {
                let Some(definition) = self.structs.get(name.as_str()) else { return true; };
                definition.fields.iter().any(|(_, field)| self.type_may_escape(field, depth + 1))
            }
            Type::Enum(name) => !self.enums.contains(name.as_str()),
            // Linear owners, futures, channels, internal addresses, and
            // hardware capabilities can have cleanup or external effects.
            _ => true,
        }
    }

    fn signature_may_escape(&self, function: usize) -> bool {
        let function = &self.program.funcs[function];
        function.params.iter().any(|(_, ty, _)| self.type_may_escape(ty, 0))
            || self.type_may_escape(&function.ret_ty, 0)
    }
}

fn parallel_error(span: crate::span::Span, message: &str) -> Diagnostic {
    Diagnostic::error(
        "E0902",
        format!("final-SIR parallel admission: {message}"),
        span,
        "parallel worker body is not restricted-pure",
    ).with_fix(
        "move I/O, mutation of captured state, mutable aliases, external-state operations, or nested parallel execution outside the worker body"
    )
}

fn parallel_tick(analysis: &mut ParallelAnalysis<'_>, span: crate::span::Span, depth: usize) -> Result<(), Diagnostic> {
    if depth > 256 || analysis.fuel == 0 {
        return Err(parallel_error(span, "purity analysis work/depth limit exceeded"));
    }
    vb::charge_node(span)?;
    analysis.fuel -= 1;
    Ok(())
}

// Summary construction must not short-circuit: even after finding an effect,
// later expressions can contain calls needed for transitive propagation.
fn summary_expr(
    funcs: &[SirFunc],
    analysis: &mut ParallelAnalysis<'_>,
    function_index: usize,
    expression: &SirExpr,
    depth: usize,
) -> Result<bool, Diagnostic> {
    parallel_tick(analysis, funcs[function_index].span, depth)?;
    let mut effect = false;
    match expression {
        SirExpr::Call { func_name, args } => {
            let Some(&callee) = analysis.directory.get(func_name.as_str()) else {
                effect = true;
                for argument in args {
                    effect |= summary_expr(funcs, analysis, function_index, argument, depth + 1)?;
                }
                return Ok(effect);
            };
            analysis.callers[callee].push(function_index);
            for argument in args {
                effect |= summary_expr(funcs, analysis, function_index, argument, depth + 1)?;
            }
        }
        SirExpr::StdCall { func, args } => {
            effect |= !intrinsic_restricted_pure(*func);
            for argument in args {
                effect |= summary_expr(funcs, analysis, function_index, argument, depth + 1)?;
            }
        }
        SirExpr::ParReduce { .. } | SirExpr::Await { .. } => {
            effect = true;
            for child in expr_children(expression) {
                effect |= summary_expr(funcs, analysis, function_index, child, depth + 1)?;
            }
        }
        SirExpr::ArrayLit { slot, .. } | SirExpr::ArrayRepeat { slot, .. } |
        SirExpr::StructLit { slot, .. } => {
            effect |= !analysis.private_aggregate(function_index, *slot);
            for child in expr_children(expression) {
                effect |= summary_expr(funcs, analysis, function_index, child, depth + 1)?;
            }
        }
        _ => {
            for child in expr_children(expression) {
                effect |= summary_expr(funcs, analysis, function_index, child, depth + 1)?;
            }
        }
    }
    Ok(effect)
}

fn summary_stmts(
    funcs: &[SirFunc],
    analysis: &mut ParallelAnalysis<'_>,
    function_index: usize,
    statements: &[SirStmt],
    depth: usize,
) -> Result<bool, Diagnostic> {
    let mut effect = analysis.signature_may_escape(function_index);
    for statement in statements {
        parallel_tick(analysis, funcs[function_index].span, depth)?;
        match statement {
            SirStmt::Let { slot, init } => {
                effect |= !analysis.private_assignment(function_index, *slot);
                effect |= summary_expr(funcs, analysis, function_index, init, depth + 1)?;
            }
            SirStmt::Assign { slot, val } => {
                effect |= !analysis.private_assignment(function_index, *slot);
                effect |= summary_expr(funcs, analysis, function_index, val, depth + 1)?;
            }
            SirStmt::IndexAssign { base_slot, idx, val, .. } => {
                effect |= !analysis.private_aggregate(function_index, *base_slot);
                effect |= summary_expr(funcs, analysis, function_index, idx, depth + 1)?;
                effect |= summary_expr(funcs, analysis, function_index, val, depth + 1)?;
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                effect |= !analysis.private_aggregate(function_index, *base_slot);
                effect |= summary_expr(funcs, analysis, function_index, val, depth + 1)?;
            }
            SirStmt::Expr(expression) | SirStmt::Return(Some(expression)) => {
                effect |= summary_expr(funcs, analysis, function_index, expression, depth + 1)?;
            }
            SirStmt::Return(None) | SirStmt::Break | SirStmt::Continue => {}
            SirStmt::If { cond, then_body, else_body } => {
                effect |= summary_expr(funcs, analysis, function_index, cond, depth + 1)?;
                effect |= summary_stmts(funcs, analysis, function_index, then_body, depth + 1)?;
                effect |= summary_stmts(funcs, analysis, function_index, else_body, depth + 1)?;
            }
            SirStmt::While { cond, body } => {
                effect |= summary_expr(funcs, analysis, function_index, cond, depth + 1)?;
                effect |= summary_stmts(funcs, analysis, function_index, body, depth + 1)?;
            }
            SirStmt::ForRange { start, end, body, is_parallel, .. } => {
                effect |= *is_parallel;
                effect |= summary_expr(funcs, analysis, function_index, start, depth + 1)?;
                effect |= summary_expr(funcs, analysis, function_index, end, depth + 1)?;
                effect |= summary_stmts(funcs, analysis, function_index, body, depth + 1)?;
            }
            SirStmt::Switch { scrut, cases, default_body } => {
                effect |= summary_expr(funcs, analysis, function_index, scrut, depth + 1)?;
                for (_, body) in cases {
                    effect |= summary_stmts(funcs, analysis, function_index, body, depth + 1)?;
                }
                effect |= summary_stmts(funcs, analysis, function_index, default_body, depth + 1)?;
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for block in blocks {
                    effect |= summary_stmts(funcs, analysis, function_index, &block.stmts, depth + 1)?;
                    match &block.term {
                        SirCfgTerm::Branch { cond, .. } | SirCfgTerm::Return(Some(cond)) => {
                            effect |= summary_expr(funcs, analysis, function_index, cond, depth + 1)?;
                        }
                        SirCfgTerm::Jump(_) | SirCfgTerm::Return(None) | SirCfgTerm::ExitCfg => {}
                    }
                }
            }
            SirStmt::TailCallSelf { args } => {
                for argument in args {
                    effect |= summary_expr(funcs, analysis, function_index, argument, depth + 1)?;
                }
            }
            SirStmt::SimdVecLoop { dst_slot, .. } => {
                effect |= !analysis.private_aggregate(function_index, *dst_slot);
            }
            SirStmt::Prefetch { idx, .. } => {
                effect |= summary_expr(funcs, analysis, function_index, idx, depth + 1)?;
            }
        }
    }
    Ok(effect)
}

fn compute_parallel_effects(program: &CompiledProgram, max_work: usize) -> Result<Vec<bool>, Diagnostic> {
    let funcs = &program.funcs;
    let mut analysis = ParallelAnalysis::new(program, vec![false; funcs.len()], max_work)?;
    for function_index in 0..funcs.len() {
        let effect = summary_stmts(funcs, &mut analysis, function_index, &funcs[function_index].body, 0)?;
        analysis.effects[function_index] = effect;
    }
    let callers = std::mem::take(&mut analysis.callers);
    if propagate(&mut analysis.effects, &callers, max_work).is_err() {
        return Err(parallel_error(crate::span::Span::new(0, 0), "effect summary work limit exceeded"));
    }
    Ok(analysis.effects)
}

// Check one expression in a worker region. Bounds of an outer parallel
// construct are not passed here; they execute in the parent and may be
// effectful. Nested parallel constructs are rejected in the worker itself.
fn check_worker_expr(
    funcs: &[SirFunc],
    analysis: &mut ParallelAnalysis<'_>,
    function_index: usize,
    expression: &SirExpr,
    locals: &HashSet<usize>,
    depth: usize,
) -> Result<(), Diagnostic> {
    let span = funcs[function_index].span;
    parallel_tick(analysis, span, depth)?;
    match expression {
        SirExpr::Call { func_name, args } => {
            let Some(&callee) = analysis.directory.get(func_name.as_str()) else {
                return Err(parallel_error(span, "unknown callee in worker body"));
            };
            if analysis.effects[callee] {
                return Err(parallel_error(span, "effectful user callee in worker body"));
            }
            for argument in args {
                check_worker_expr(funcs, analysis, function_index, argument, locals, depth + 1)?;
            }
        }
        SirExpr::StdCall { func, args } => {
            if !intrinsic_restricted_pure(*func) {
                return Err(parallel_error(span, "effectful intrinsic in worker body"));
            }
            for argument in args {
                check_worker_expr(funcs, analysis, function_index, argument, locals, depth + 1)?;
            }
        }
        SirExpr::ParReduce { .. } => {
            return Err(parallel_error(span, "nested par_reduce in worker body"));
        }
        SirExpr::Await { .. } => {
            return Err(parallel_error(span, "await in worker body"));
        }
        SirExpr::ArrayLit { slot, .. } | SirExpr::ArrayRepeat { slot, .. } |
        SirExpr::StructLit { slot, .. } => {
            if !analysis.worker_private_aggregate(function_index, *slot, locals) {
                return Err(parallel_error(span, "aggregate materialization is not worker-local"));
            }
            for child in expr_children(expression) {
                check_worker_expr(funcs, analysis, function_index, child, locals, depth + 1)?;
            }
        }
        _ => {
            for child in expr_children(expression) {
                check_worker_expr(funcs, analysis, function_index, child, locals, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn check_worker_stmts(
    funcs: &[SirFunc],
    analysis: &mut ParallelAnalysis<'_>,
    function_index: usize,
    statements: &[SirStmt],
    locals: &HashSet<usize>,
    depth: usize,
) -> Result<(), Diagnostic> {
    let span = funcs[function_index].span;
    for statement in statements {
        parallel_tick(analysis, span, depth)?;
        match statement {
            SirStmt::Let { slot, init } => {
                if analysis.parameter_slots[function_index].contains(slot) {
                    return Err(parallel_error(span, "worker initialization overwrites a parameter"));
                }
                check_worker_expr(funcs, analysis, function_index, init, locals, depth + 1)?;
            }
            SirStmt::Assign { slot, val } => {
                if !locals.contains(slot) || !analysis.private_assignment(function_index, *slot) {
                    return Err(parallel_error(span, "mutation of captured or non-plain storage"));
                }
                check_worker_expr(funcs, analysis, function_index, val, locals, depth + 1)?;
            }
            SirStmt::IndexAssign { base_slot, idx, val, .. } => {
                if !analysis.worker_private_aggregate(function_index, *base_slot, locals) {
                    return Err(parallel_error(span, "mutation through captured or aliased storage"));
                }
                check_worker_expr(funcs, analysis, function_index, idx, locals, depth + 1)?;
                check_worker_expr(funcs, analysis, function_index, val, locals, depth + 1)?;
            }
            SirStmt::FieldAssign { base_slot, val, .. } => {
                if !analysis.worker_private_aggregate(function_index, *base_slot, locals) {
                    return Err(parallel_error(span, "mutation through captured or aliased storage"));
                }
                check_worker_expr(funcs, analysis, function_index, val, locals, depth + 1)?;
            }
            SirStmt::Expr(expression) => {
                check_worker_expr(funcs, analysis, function_index, expression, locals, depth + 1)?;
            }
            SirStmt::Return(_) => {
                return Err(parallel_error(span, "return escapes worker body"));
            }
            SirStmt::If { cond, then_body, else_body } => {
                check_worker_expr(funcs, analysis, function_index, cond, locals, depth + 1)?;
                check_worker_stmts(funcs, analysis, function_index, then_body, locals, depth + 1)?;
                check_worker_stmts(funcs, analysis, function_index, else_body, locals, depth + 1)?;
            }
            SirStmt::While { cond, body } => {
                check_worker_expr(funcs, analysis, function_index, cond, locals, depth + 1)?;
                check_worker_stmts(funcs, analysis, function_index, body, locals, depth + 1)?;
            }
            SirStmt::ForRange { start, end, body, is_parallel, .. } => {
                if *is_parallel {
                    return Err(parallel_error(span, "nested par_for in worker body"));
                }
                check_worker_expr(funcs, analysis, function_index, start, locals, depth + 1)?;
                check_worker_expr(funcs, analysis, function_index, end, locals, depth + 1)?;
                check_worker_stmts(funcs, analysis, function_index, body, locals, depth + 1)?;
            }
            SirStmt::Switch { scrut, cases, default_body } => {
                check_worker_expr(funcs, analysis, function_index, scrut, locals, depth + 1)?;
                for (_, body) in cases {
                    check_worker_stmts(funcs, analysis, function_index, body, locals, depth + 1)?;
                }
                check_worker_stmts(funcs, analysis, function_index, default_body, locals, depth + 1)?;
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for block in blocks {
                    check_worker_stmts(funcs, analysis, function_index, &block.stmts, locals, depth + 1)?;
                    match &block.term {
                        SirCfgTerm::Branch { cond, .. } => {
                            check_worker_expr(funcs, analysis, function_index, cond, locals, depth + 1)?;
                        }
                        SirCfgTerm::Return(_) => {
                            return Err(parallel_error(span, "CFG return escapes worker body"));
                        }
                        SirCfgTerm::Jump(_) | SirCfgTerm::ExitCfg => {}
                    }
                }
            }
            SirStmt::TailCallSelf { .. } => {
                return Err(parallel_error(span, "tail call escapes worker body"));
            }
            SirStmt::SimdVecLoop { dst_slot, .. } => {
                if !analysis.worker_private_aggregate(function_index, *dst_slot, locals) {
                    return Err(parallel_error(span, "SIMD write is not worker-local"));
                }
            }
            SirStmt::Prefetch { idx, .. } => {
                check_worker_expr(funcs, analysis, function_index, idx, locals, depth + 1)?;
            }
            SirStmt::Break | SirStmt::Continue => {}
        }
    }
    Ok(())
}

// Find parallel constructs anywhere in the final SIR. At this outer level,
// ordinary expressions and bounds are allowed to be effectful. Only the
// worker region selected by a parallel node is subjected to check_worker_*.
fn check_parallel_expr(
    funcs: &[SirFunc],
    analysis: &mut ParallelAnalysis<'_>,
    function_index: usize,
    expression: &SirExpr,
    depth: usize,
) -> Result<(), Diagnostic> {
    let span = funcs[function_index].span;
    parallel_tick(analysis, span, depth)?;
    if let SirExpr::ParReduce { start, end, init, body_expr, .. } = expression {
        let locals = HashSet::new();
        check_worker_expr(funcs, analysis, function_index, body_expr, &locals, depth + 1)?;
        // These operands execute before the worker fork, not in its body.
        check_parallel_expr(funcs, analysis, function_index, start, depth + 1)?;
        check_parallel_expr(funcs, analysis, function_index, end, depth + 1)?;
        check_parallel_expr(funcs, analysis, function_index, init, depth + 1)?;
        return Ok(());
    }
    for child in expr_children(expression) {
        check_parallel_expr(funcs, analysis, function_index, child, depth + 1)?;
    }
    Ok(())
}

fn check_parallel_stmts(
    funcs: &[SirFunc],
    analysis: &mut ParallelAnalysis<'_>,
    function_index: usize,
    statements: &[SirStmt],
    depth: usize,
) -> Result<(), Diagnostic> {
    let span = funcs[function_index].span;
    for statement in statements {
        parallel_tick(analysis, span, depth)?;
        match statement {
            SirStmt::ForRange { start, end, body, is_parallel: true, .. } => {
                let mut locals = HashSet::new();
                collect_declared_slots(body, &mut locals)?;
                check_worker_stmts(funcs, analysis, function_index, body, &locals, depth + 1)?;
                check_parallel_expr(funcs, analysis, function_index, start, depth + 1)?;
                check_parallel_expr(funcs, analysis, function_index, end, depth + 1)?;
            }
            SirStmt::ForRange { start, end, body, .. } => {
                check_parallel_expr(funcs, analysis, function_index, start, depth + 1)?;
                check_parallel_expr(funcs, analysis, function_index, end, depth + 1)?;
                check_parallel_stmts(funcs, analysis, function_index, body, depth + 1)?;
            }
            SirStmt::Let { init, .. } | SirStmt::Assign { val: init, .. } |
            SirStmt::Expr(init) | SirStmt::Return(Some(init)) => {
                check_parallel_expr(funcs, analysis, function_index, init, depth + 1)?;
            }
            SirStmt::IndexAssign { idx, val, .. } => {
                check_parallel_expr(funcs, analysis, function_index, idx, depth + 1)?;
                check_parallel_expr(funcs, analysis, function_index, val, depth + 1)?;
            }
            SirStmt::FieldAssign { val, .. } => {
                check_parallel_expr(funcs, analysis, function_index, val, depth + 1)?;
            }
            SirStmt::If { cond, then_body, else_body } => {
                check_parallel_expr(funcs, analysis, function_index, cond, depth + 1)?;
                check_parallel_stmts(funcs, analysis, function_index, then_body, depth + 1)?;
                check_parallel_stmts(funcs, analysis, function_index, else_body, depth + 1)?;
            }
            SirStmt::While { cond, body } => {
                check_parallel_expr(funcs, analysis, function_index, cond, depth + 1)?;
                check_parallel_stmts(funcs, analysis, function_index, body, depth + 1)?;
            }
            SirStmt::Switch { scrut, cases, default_body } => {
                check_parallel_expr(funcs, analysis, function_index, scrut, depth + 1)?;
                for (_, body) in cases {
                    check_parallel_stmts(funcs, analysis, function_index, body, depth + 1)?;
                }
                check_parallel_stmts(funcs, analysis, function_index, default_body, depth + 1)?;
            }
            SirStmt::CfgGraph { blocks, .. } => {
                for block in blocks {
                    check_parallel_stmts(funcs, analysis, function_index, &block.stmts, depth + 1)?;
                    if let SirCfgTerm::Branch { cond, .. } | SirCfgTerm::Return(Some(cond)) = &block.term {
                        check_parallel_expr(funcs, analysis, function_index, cond, depth + 1)?;
                    }
                }
            }
            SirStmt::TailCallSelf { args } => {
                for argument in args {
                    check_parallel_expr(funcs, analysis, function_index, argument, depth + 1)?;
                }
            }
            SirStmt::Prefetch { idx, .. } => {
                check_parallel_expr(funcs, analysis, function_index, idx, depth + 1)?;
            }
            SirStmt::Return(None) | SirStmt::Break | SirStmt::Continue |
            SirStmt::SimdVecLoop { .. } => {}
        }
    }
    Ok(())
}

/// Validate restricted-pure admission on the exact final SIR snapshot.
/// Effectful operands outside a worker are intentionally not inspected for
/// purity; their evaluation order and exactly-once behavior are backend
/// contracts, not worker-body effects.
pub(crate) fn verify_parallel_purity(program: &CompiledProgram, max_work: usize) -> Result<(), Diagnostic> {
    let effects = compute_parallel_effects(program, max_work)?;
    let mut analysis = ParallelAnalysis::new(program, effects, max_work)?;
    let funcs = &program.funcs;
    for function_index in 0..funcs.len() {
        check_parallel_stmts(funcs, &mut analysis, function_index, &funcs[function_index].body, 0)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_four_node_call_graph_matches_a_separate_closure(){
        // All 65536 graphs, all four placements of one writer, and no writer.
        // Reference uses repeated full scans, production uses reverse worklist.
        for graph in 0..65536usize {
            let mut callers=vec![Vec::new();4];
            for caller in 0..4{for callee in 0..4{if graph&(1<<(4*caller+callee))!=0{callers[callee].push(caller);}}}
            for seed in 0..5 {
                let mut actual=vec![false;4];if seed<4{actual[seed]=true;}let mut expected=actual.clone();
                loop{let old=expected.clone();for caller in 0..4{for callee in 0..4{if graph&(1<<(4*caller+callee))!=0&&old[callee]{expected[caller]=true;}}}if expected==old{break;}}
                propagate(&mut actual,&callers,100).unwrap();assert_eq!(actual,expected,"graph={graph}, seed={seed}");
            }
        }
    }
    #[test]
    fn effect_classification_is_not_optimizer_purity(){
        assert!(StdFn::ArraySort.is_pure());assert!(intrinsic_may_write(StdFn::ArraySort));
        assert!(intrinsic_may_write(StdFn::ArrayReverse));assert!(!intrinsic_may_write(StdFn::AtomicLoad));
        assert!(intrinsic_may_write(StdFn::AtomicStore));
        for f in [StdFn::ScopedExecute {worker:0},StdFn::ScopedRun {worker:0},StdFn::ScopedWordCreate,StdFn::ScopedWordDrop,StdFn::ScopedWordLoad,StdFn::ScopedWordStore,StdFn::ScopedWordCas,StdFn::ScopedWordWait,StdFn::ScopedWordWake] {
            assert!(intrinsic_may_write(f),"{f:?} must block speculative memory reuse");
            assert!(!f.is_pure(),"{f:?} must not be folded or reordered as pure");
            let operation=SirStmt::Expr(SirExpr::StdCall {func:f,args:vec![]});
            assert!(crate::host_runtime_x86::may_read_memory(&[operation.clone()],&[]),"{f:?} must block speculative array execution");
            let callee=SirFunc {name:"worker".into(),params:vec![],ret_ty:Type::Void,is_pure:false,is_async:false,locals:vec![],body:vec![operation],span:crate::span::Span::new(0,0)};
            let caller=SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![SirStmt::Expr(SirExpr::Call {func_name:"worker".into(),args:vec![]})],else_body:vec![]};
            assert!(crate::host_runtime_x86::may_read_memory(&[caller],&[callee]),"transitive {f:?}");
        }
    }
    #[test]
    fn host_external_buffer_writers_block_speculative_execution() {
        // Helpers that write caller buffers through the kernel must be treated
        // as external-write barriers by every optimizer tier (may_read_memory
        // feeds Futamura/supercompile and the tier external-write analysis).
        for f in [StdFn::HostEpollWait, StdFn::HostEpollPwait, StdFn::HostTimerfdGettime] {
            let operation=SirStmt::Expr(SirExpr::StdCall {func:f,args:vec![]});
            assert!(crate::host_runtime_x86::may_read_memory(&[operation.clone()],&[]),"{f:?} must block speculative external writes");
            let callee=SirFunc {name:"external_writer".into(),params:vec![],ret_ty:Type::Void,is_pure:false,is_async:false,locals:vec![],body:vec![operation],span:crate::span::Span::new(0,0)};
            let caller=SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![SirStmt::Expr(SirExpr::Call {func_name:"external_writer".into(),args:vec![]})],else_body:vec![]};
            assert!(crate::host_runtime_x86::may_read_memory(&[caller],&[callee]),"transitive {f:?}");
        }
    }
    #[test]
    fn scoped_allocation_effects_propagate_through_callers() {
        for func in [StdFn::ScopedWordCreate,StdFn::ScopedRun {worker:0},StdFn::ScopedExecute {worker:0}] {
            assert!(intrinsic_may_allocate(func),"{func:?}");
        }
        let mut p=crate::compile_to_sir_with_tier("fn main()->int{return 0}",OptTier::O0).unwrap();
        let mut callee=p.funcs[0].clone();callee.name="scope_effect".into();
        callee.body=vec![SirStmt::Expr(SirExpr::StdCall {func:StdFn::ScopedExecute {worker:0},
            args:vec![SirExpr::Int(0),SirExpr::Int(0)]}),SirStmt::Return(Some(SirExpr::Int(0)))];
        p.funcs[0].body=vec![SirStmt::Expr(SirExpr::Call {func_name:"scope_effect".into(),args:vec![]}),
            SirStmt::Return(Some(SirExpr::Int(0)))];p.funcs.push(callee);
        // Deliberately invoke analysis in isolation; mandatory SIR validation
        // still rejects the synthetic internal operation before production use.
        let effects=analyze(&p,100_000).unwrap();
        assert!(effects.may_allocate("scope_effect") && effects.may_allocate("main"));
        assert!(effects.may_write("scope_effect") && effects.may_write("main"));
        assert_eq!(crate::sir_verify::verify_program(&p).unwrap_err().code,"E0901");
    }
    #[test]
    fn missing_summary_and_exhausted_traversal_fail_closed(){
        assert!(Summaries::default().may_write("missing"));
        let p=CompiledProgram {funcs:vec![SirFunc {name:"f".into(),params:vec![],ret_ty:Type::Void,is_pure:false,is_async:false,locals:vec![],body:vec![SirStmt::Return(None)],span:crate::span::Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()};
        assert!(analyze(&p,0).is_err());
        assert!(!analyze(&p,10).unwrap().may_write("f"));
    }
    #[test]
    fn exhausted_effect_solver_is_not_readonly(){
        assert!(propagate(&mut [false,true],&[vec![],vec![0]],0).is_err());
    }
}
