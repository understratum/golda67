//! Body-derived transitive may-write summaries and bounded parameter snapshot
//! plans. Neither is a purity/termination or byte-validity proof.
//! No frontend `is_pure` bit or cross-revision cache is trusted.
use crate::{ast::*,diag::Diagnostic,sir_verify::expr_children,stdlib::StdFn};
use std::collections::{HashMap,VecDeque};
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
    let mut contracts=crate::sir_param_contracts::analyze(p,max_work,&callers)?;
    let functions=p.funcs.iter().zip(writes).zip(allocations).map(|((f,may_write),may_allocate)|(f.name.as_str(),Summary {may_write,may_allocate,contract:contracts.remove(f.name.as_str())})).collect();
    let memory=crate::sir_memory_contracts::Contracts::analyze_with_readonly(p,max_work,readonly)?;
    Ok(Summaries {functions,memory})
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
