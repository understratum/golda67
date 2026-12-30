//! Conservative interprocedural origin analysis of lowered words/fat pointers.
//! Facts are monotone (flow-insensitive): aliasing writes never kill an origin.
//! A local-frame origin must not reach a return or an indirect-memory sink.
//! This is an escape check, not a complete ownership/loan or free/use proof.
use crate::{ast::*,diag::Diagnostic,sir_verify::expr_children,stdlib::StdFn,verifier_budget as vb};
use std::collections::{HashMap, HashSet};
const FRAME:u128=1;
#[derive(Clone,Copy,Default,PartialEq,Eq)]
struct Fact { value:u128, memory:u128 }
impl Fact {fn union(self,b:Self)->Self {Self {value:self.value|b.value,memory:self.memory|b.memory}} fn payload(self)->u128{self.value|self.memory}}
enum Rule {
    Copy(usize,usize), Join(usize,Vec<usize>),
    Slice(usize,usize,bool), Load(usize,usize), Store(usize,usize,usize,bool),
    Call {out:usize,args:Vec<usize>,ret:usize,params:Vec<usize>,caller_sink:usize},
    Return {out:usize,input:usize,owned:bool}, Sink(usize,usize),
}
struct Function {locals:Vec<usize>,words:Vec<Vec<usize>>,params:Vec<usize>,ret:usize,sink:usize}
struct Analysis {facts:Vec<Fact>,rules:Vec<Rule>,functions:Vec<Function>,parts:HashMap<usize,Vec<usize>>,sret_linear_fields:HashSet<(usize,usize,usize)>,simd_work:usize,span:crate::span::Span}
fn error(f:&SirFunc,msg:&str)->Diagnostic {Diagnostic::error("E0901",format!("regions in `{}`: {msg}",f.name),f.span,"unproved lowered-pointer lifetime/escape invariant")}
impl Analysis {
    fn node(&mut self)->Result<usize,Diagnostic>{vb::charge_node(self.span)?;let n=self.facts.len();self.facts.push(Fact::default());Ok(n)}
    fn expression(&mut self,e:&SirExpr,fi:usize,directory:&HashMap<&str,usize>)->Result<usize,Diagnostic> {
        enum Task<'a>{Enter(&'a SirExpr),Exit(&'a SirExpr,usize)}
        let mut tasks=vec![Task::Enter(e)];let mut values=Vec::new();
        while let Some(t)=tasks.pop(){match t {
            Task::Enter(e)=>{vb::charge_node(self.span)?;let children=expr_children(e);tasks.push(Task::Exit(e,children.len()));for c in children.rev(){tasks.push(Task::Enter(c));}},
            Task::Exit(e,n)=>{
                vb::charge_work(1,self.span)?;
                let start=values.len()-n;let inputs=values.split_off(start);let out=self.node()?;
                use SirExpr::*;
                match e {
                    Int(_)|FloatBits(_)|Bool(_)|StrId(_)=>{},
                    Var(s)=>{self.rules.push(Rule::Copy(out,self.functions[fi].locals[*s]));self.parts.insert(out,self.functions[fi].words[*s].clone());},
                    Await { future_slot } => self.rules.push(Rule::Copy(out, self.functions[fi].locals[*future_slot])),
                    FieldLoad {base_slot,offset_slots}=>self.rules.push(Rule::Copy(out,self.functions[fi].words[*base_slot][*offset_slots])),
                    Index {base_slot,idx,..}|SafeGetOr {base_slot,idx,..}=>{
                        let src=if let Int(k)=idx.as_ref(){usize::try_from(*k).ok().and_then(|i|self.functions[fi].words[*base_slot].get(i).copied()).unwrap_or(self.functions[fi].locals[*base_slot])}else{self.functions[fi].locals[*base_slot]};
                        self.rules.push(Rule::Copy(out,src));
                        if inputs.len()==2 {self.rules.push(Rule::Copy(out,inputs[1]));}
                    }
                    ArrayLit {slot,..}|ArrayRepeat {slot,..}|StructLit {slot,..}=>{
                        let words=self.functions[fi].words[*slot].clone();
                        for (i,&word) in words.iter().enumerate(){
                            if let Some(&src)=inputs.get(if matches!(e,ArrayRepeat {..}){0}else{i}) {self.rules.push(Rule::Copy(word,src));}
                        }
                        self.rules.push(Rule::Join(out,inputs));self.parts.insert(out,words);
                    }
                    Call {func_name,..}=>{
                        let callee=&self.functions[directory[func_name.as_str()]];
                        self.rules.push(Rule::Call {out,args:inputs,ret:callee.ret,params:callee.params.clone(),caller_sink:self.functions[fi].sink});
                    }
                    Select {..}=>self.rules.push(Rule::Join(out,inputs[1..].to_vec())),
                    ParReduce {..}=>self.rules.push(Rule::Join(out,inputs[2..].to_vec())),
                    StdCall {func,args}=>match func {
                        StdFn::SretBorrow|StdFn::SharedBorrow|StdFn::SliceFromArray=>self.rules.push(Rule::Slice(out,inputs[0],true)),
                        StdFn::SliceFromBuf=>self.rules.push(Rule::Slice(out,inputs[0],false)),
                        StdFn::BytesAsStr|StdFn::SliceSubslice {..}|StdFn::StrSlice|StdFn::StrTrim|StdFn::BlackBox|StdFn::FatPtrRawPtr=>self.rules.push(Rule::Copy(out,inputs[0])),
                        StdFn::FatPtrMake=>self.rules.push(Rule::Join(out,inputs)),
                        StdFn::SharedRead {..}|StdFn::SliceGet {..}|StdFn::SliceSum {..}|StdFn::BufRead|StdFn::AtomicLoad|StdFn::DmaRead=>self.rules.push(Rule::Load(out,inputs[0])),
                        StdFn::SretStore {field}=>{
                            let transfers_owner=matches!(args.first(),Some(Var(slot)) if self.sret_linear_fields.contains(&(fi,*slot,*field)));
                            self.rules.push(Rule::Store(inputs[0],inputs[1],self.functions[fi].sink,transfers_owner));
                        },
                        StdFn::SliceSet {..}|StdFn::BufWrite|StdFn::AtomicStore|StdFn::AtomicFetchAdd|StdFn::DmaWrite=>{
                            self.rules.push(Rule::Store(inputs[0],inputs[2],self.functions[fi].sink,false));
                        }
                        StdFn::AtomicCas=>{self.rules.push(Rule::Store(inputs[0],inputs[3],self.functions[fi].sink,false));self.rules.push(Rule::Load(out,inputs[0]));}
                        StdFn::EmptyBuf|StdFn::AllocBuf|StdFn::DmaAlloc=>self.facts[out].value=FRAME,
                        StdFn::TryResizeBuf|StdFn::DmaSubmit|StdFn::DmaComplete=>self.rules.push(Rule::Copy(out,inputs[0])),
                        StdFn::GetOr=>self.rules.push(Rule::Join(out,vec![inputs[0],inputs[2]])),
                        StdFn::BufCopy=>{self.rules.push(Rule::Load(out,inputs[2]));self.rules.push(Rule::Store(inputs[0],out,self.functions[fi].sink,false));}
                        // Narrow loads/counts cannot carry a machine pointer.
                        // All unclassified arithmetic retains its inputs; a new
                        // intrinsic is conservative until explicitly classified.
                        StdFn::AdvisePages|StdFn::Msync|StdFn::Mincore|StdFn::Mlock|StdFn::Munlock|StdFn::HostClockRead|StdFn::HostPollMany|StdFn::HostSocketOpen|StdFn::HostSocketOpen6|StdFn::HostSocketError|StdFn::HostSocketDisconnect|StdFn::HostSocketConnect|StdFn::HostSocketBind|StdFn::HostSocketConnect6|StdFn::HostSocketMulticast|StdFn::HostSocketBind6|StdFn::HostSocketListen|StdFn::HostSocketShutdown|StdFn::HostSocketNonblocking|StdFn::HostSocketAccept|StdFn::HostSocketPair|StdFn::HostXattrGet|StdFn::HostXattrSet|StdFn::HostXattrList|StdFn::HostXattrRemove|StdFn::HostInotifyOpen|StdFn::HostInotifyAdd|StdFn::HostInotifyRemove|StdFn::HostTimerfdCreate|StdFn::HostTimerfdSettime|StdFn::HostTimerfdGettime|StdFn::HostEpollOpen|StdFn::HostEpollCtl|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostMemfdCreate|StdFn::HostReadv2|StdFn::HostWritev2|StdFn::HostPread|StdFn::HostPwrite|StdFn::HostFdDup3|StdFn::HostFdPipe|StdFn::HostFdDup|StdFn::HostFdSync|StdFn::HostFdDataSync|StdFn::HostMemfdGetSeals|StdFn::HostMemfdAddSeal|StdFn::HostEventfdOpen|StdFn::HostPidfdOpen|StdFn::HostPidfdSendSignal|StdFn::HostSocketOption|StdFn::HostSocketTimeout|StdFn::HostSocketMulticastInterface|StdFn::HostSocketIpOption|StdFn::HostSocketSend|StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostCreateNew|StdFn::HostRenameNew|StdFn::HostOpen|StdFn::HostEnvCount|StdFn::HostEnvAt|StdFn::HostMkdir|StdFn::HostRemove|StdFn::HostRename|StdFn::HostOpenDir|StdFn::HostSeek|StdFn::HostTruncate|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostLstat|StdFn::HostReadlink|StdFn::HostSymlink|StdFn::HostLinkat|StdFn::HostGetcwd|StdFn::HostUname|StdFn::HostGetrandom|StdFn::HostGetcpu|StdFn::HostSysinfo|StdFn::HostTimes|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostGetpriority|StdFn::HostIoprioGet|StdFn::HostSchedGetscheduler|StdFn::HostSchedGetPriorityMin|StdFn::HostSchedGetPriorityMax|StdFn::HostFallocate|StdFn::HostFadvise64|StdFn::HostSyncFileRange|StdFn::HostSyncfs|StdFn::HostFlock|StdFn::HostSendfile|StdFn::HostCopyFileRange|StdFn::HostPreadv|StdFn::HostPwritev|StdFn::HostPreadv2|StdFn::HostPwritev2|StdFn::HostSplice|StdFn::HostVmsplice|StdFn::HostTee|StdFn::HostClockRes|StdFn::HostClockSleep|StdFn::HostEpollPwait2|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostIdentity|StdFn::HostSessionQuery|StdFn::HostGroupsCount|StdFn::HostReadDir|StdFn::HostRun|StdFn::HostChmod|StdFn::HostRead|StdFn::HostWrite|StdFn::SliceLen|StdFn::FatPtrRawLen|StdFn::BufLen|StdFn::Len|StdFn::StrLen|StdFn::StrByteAt|StdFn::StrCountByte|                        StdFn::Print|StdFn::Println|StdFn::Eprintln|StdFn::PrintInt|StdFn::PrintHex|StdFn::PrintBool|StdFn::Mlock2|StdFn::HostXattrPathGet|StdFn::HostXattrPathSet|StdFn::HostXattrPathList|StdFn::HostXattrPathRemove|StdFn::HostXattrLpathGet|StdFn::HostXattrLpathSet|StdFn::HostXattrLpathList|StdFn::HostXattrLpathRemove|StdFn::HostSocketSendMsg|StdFn::HostSocketRecvMsg|StdFn::HostSocketSendMmsg|StdFn::HostSocketRecvMmsg|StdFn::HostNanosleep|StdFn::HostMembarrier|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostAccess|StdFn::HostFaccessat|StdFn::HostFaccessat2|StdFn::HostStatfs|StdFn::HostFstatfs|StdFn::HostFchmod|StdFn::HostFchmodat|StdFn::HostFchown|StdFn::HostFchownat|StdFn::HostLchown|StdFn::HostMkdirat|StdFn::HostTruncatePath|StdFn::HostRunAt|StdFn::HostSetpgid|StdFn::HostSetsid|StdFn::HostSetpriority|StdFn::HostSetrlimit|StdFn::HostReadahead|StdFn::HostOpenat2|StdFn::HostPidfdGetfd|StdFn::HostUtime|StdFn::HostUtimes|StdFn::HostFutimesat|StdFn::HostUtimensat|StdFn::FutexWaitv|StdFn::FutexWake|StdFn::HostSigProcmask|StdFn::HostSigpending|StdFn::HostSigsuspend|StdFn::HostSigtimedwait|StdFn::HostSigqueue|StdFn::HostTgSigqueue|StdFn::HostSignalfd|StdFn::HostTgkill|StdFn::HostPselect|StdFn::HostWaitid|StdFn::HostSchedYield|StdFn::HostSchedSetparam|StdFn::HostSchedSetscheduler|StdFn::HostSchedSetaffinity|StdFn::HostSchedSetattr|
                        StdFn::Assert|StdFn::AssertEq|StdFn::AssertNe|StdFn::FreeBuf|StdFn::DmaFree|StdFn::DeviceRelease=>{},
                        // Phase-2 scheduler (`std.sched`): spawn mints a fresh
                        // BSS task-table handle; poll/value/yield/run/select
                        // return plain scalar status/values; free drops a handle.
                        // None of these produce or propagate a current-frame
                        // pointer region, so they must not join their operands'
                        // region facts (a `&Future[int]` borrow would otherwise
                        // leak its FRAME region into the scalar result).
                        StdFn::SchedSpawn|StdFn::SchedPoll|StdFn::SchedValue|StdFn::SchedYield|StdFn::SchedRun|StdFn::SchedSelect2|StdFn::SchedSelect3|StdFn::SchedFree|StdFn::SchedCancel=>{},
                        // Phase-3 channels (`std.chan`): create mints a BSS channel
                        // handle; send/receive return plain scalar status/values;
                        // close returns a handle; free drops a handle. None produce
                        // or propagate a current-frame pointer region, so they must
                        // not join their operands' region facts (a `&Chan[T]`
                        // borrow would otherwise leak its FRAME region).
                        StdFn::ChanCreate|StdFn::ChanSend|StdFn::ChanReceive|StdFn::ChanClose|StdFn::ChanFree=>{},
                        // Phase-4 real async I/O: io_future/irq_future mint a BSS
                        // task handle (like spawn); io_poll returns a plain scalar
                        // ready-count. None propagate a current-frame pointer region.
                        StdFn::IoFuture|StdFn::IrqFuture|StdFn::SchedIoPoll=>{},
                        _=>self.rules.push(Rule::Join(out,inputs)),
                    },
                    Unary {..}|Binary {..}|FloatBin {..}|Fma {..}|Popcnt(_)|Tzcnt(_)|Lzcnt(_)|Bswap(_)|Rotl(..)|Rotr(..)|Abs(_)|Min(..)|Max(..)|Clamp(..)|AndNot(..)|Blsr(_)|Blsi(_)|Lea {..}|ClosedFormLinearSum {..}|ClosedFormSquareSum {..}|ClosedFormXorZeroToN {..}|RuntimeDivMagic {..}=>self.rules.push(Rule::Join(out,inputs)),
                }
                values.push(out);
            }
        }}Ok(values[0])
    }
    fn body(&mut self,f:&SirFunc,fi:usize,directory:&HashMap<&str,usize>)->Result<(),Diagnostic>{
        let mut statements:Vec<_>=f.body.iter().collect();
        while let Some(s)=statements.pop(){vb::charge_node(f.span)?;match s {
            SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>{
                let n=self.expression(init,fi,directory)?;
                if matches!(f.locals[*slot].ty,Type::Struct(_)|Type::Array(..)) {
                    let parts=self.parts.get(&n);
                    for (i,&word) in self.functions[fi].words[*slot].iter().enumerate(){self.rules.push(Rule::Copy(word,parts.and_then(|p|p.get(i)).copied().unwrap_or(n)));}
                }else{self.rules.push(Rule::Copy(self.functions[fi].locals[*slot],n));}
            }
            SirStmt::IndexAssign {base_slot,idx,val}=>{
                self.expression(idx,fi,directory)?;let n=self.expression(val,fi,directory)?;
                let words=&self.functions[fi].words[*base_slot];
                if let SirExpr::Int(k)=idx {if let Some(&word)=usize::try_from(*k).ok().and_then(|i|words.get(i)){self.rules.push(Rule::Copy(word,n));}}
                else{for &word in words{self.rules.push(Rule::Copy(word,n));}}
            }
            SirStmt::FieldAssign {base_slot,offset_slots,val}=>{let n=self.expression(val,fi,directory)?;self.rules.push(Rule::Copy(self.functions[fi].words[*base_slot][*offset_slots],n));}
            SirStmt::Expr(e)=>{self.expression(e,fi,directory)?;}
            SirStmt::Return(e)=>if let Some(e)=e{let n=self.expression(e,fi,directory)?;self.rules.push(Rule::Return {out:self.functions[fi].ret,input:n,owned:f.ret_ty.is_linear()});},
            SirStmt::If {cond,then_body,else_body}=>{self.expression(cond,fi,directory)?;statements.extend(then_body);statements.extend(else_body);}
            SirStmt::While {cond,body}=>{self.expression(cond,fi,directory)?;statements.extend(body);}
            SirStmt::ForRange {start,end,body,..}=>{self.expression(start,fi,directory)?;self.expression(end,fi,directory)?;statements.extend(body);}
            SirStmt::Switch {scrut,cases,default_body}=>{self.expression(scrut,fi,directory)?;for (_,b) in cases{statements.extend(b);}statements.extend(default_body);}
            SirStmt::TailCallSelf {args}=>{
                // A tail edge retires the current frame. An address of any
                // current-frame object cannot be handed to the next iteration.
                for (i,e) in args.iter().enumerate(){let n=self.expression(e,fi,directory)?;self.rules.push(Rule::Sink(self.functions[fi].sink,n));self.rules.push(Rule::Copy(self.functions[fi].params[i],n));}
            }
            SirStmt::CfgGraph {blocks,..}=>for b in blocks{statements.extend(&b.stmts);match &b.term {
                SirCfgTerm::Branch {cond,..}=>{self.expression(cond,fi,directory)?;}
                SirCfgTerm::Return(Some(e))=>{let n=self.expression(e,fi,directory)?;self.rules.push(Rule::Return {out:self.functions[fi].ret,input:n,owned:f.ret_ty.is_linear()});}
                _=>{}
            }},
            SirStmt::Prefetch {idx,..}=>{self.expression(idx,fi,directory)?;}
            SirStmt::SimdVecLoop {kind,dst_slot,src_a,src_b,len,..}=>{
                // Copy to the actual destination word facts, not just its
                // aggregate summary: later Index/FieldLoad reads those words.
                // Dynamic lengths weakly affect any word below the cap.
                let work=len.checked_mul(if src_b.is_some(){2}else{1}).and_then(|n|self.simd_work.checked_add(n));
                if work.map_or(true,|n|n>262_144){return Err(error(f,"SIMD origin-transfer budget exceeded"));}
                self.simd_work=work.unwrap();
                let reduction=matches!(kind,VecLoopKind::DotI64|VecLoopKind::DotF64);
                for i in 0..*len {
                    vb::charge_work(1,f.span)?;
                    let dst=if reduction{self.functions[fi].locals[*dst_slot]}else{self.functions[fi].words[*dst_slot][i]};
                    self.rules.push(Rule::Copy(dst,self.functions[fi].words[*src_a][i]));
                    if let Some(b)=src_b{self.rules.push(Rule::Copy(dst,self.functions[fi].words[*b][i]));}
                }
            }
            SirStmt::Break|SirStmt::Continue=>{},
        }}Ok(())
    }
    fn solve(&mut self,p:&CompiledProgram)->Result<(),Diagnostic>{
        self.span=p.funcs.first().map(|f|f.span).unwrap_or_default();
        // Worklist dependents are indexed once, including summary dependencies.
        let mut users=vec![Vec::new();self.facts.len()];
        for (i,r) in self.rules.iter().enumerate(){vb::charge_work(1,self.span)?;match r {
            Rule::Copy(o,s)|Rule::Slice(o,s,_)=>{users[*s].push(i);users[*o].push(i);}
            Rule::Load(_,s)|Rule::Return {input:s,..}|Rule::Sink(_,s)=>users[*s].push(i),
            Rule::Store(a,b,_,_)=>{users[*a].push(i);users[*b].push(i);}
            Rule::Join(_,inputs)=>for &s in inputs{users[s].push(i);},
            Rule::Call {args,ret,params,..}=>{users[*ret].push(i);for &s in params{users[s].push(i);}for &s in args{users[s].push(i);}}
        }}
        let mut queue:std::collections::VecDeque<_>=(0..self.rules.len()).collect();let mut queued=vec![true;self.rules.len()];let mut fuel=20_000_000usize;
        while let Some(i)=queue.pop_front(){
            vb::charge_work(1,self.span)?;
            fuel=fuel.checked_sub(1).ok_or_else(||error(&p.funcs[0],"origin solver work limit exceeded"))?;queued[i]=false;
            let mut updates=Vec::with_capacity(2);
            match &self.rules[i] {
                Rule::Copy(o,s)=>{updates.push((*o,self.facts[*s]));updates.push((*s,Fact {value:0,memory:self.facts[*o].memory}));},
                Rule::Join(o,inputs)=>updates.push((*o,inputs.iter().fold(Fact::default(),|a,&n|a.union(self.facts[n])))),
                Rule::Slice(o,s,local)=>{
                    let src=self.facts[*s];updates.push((*o,Fact {value:if *local{FRAME}else{src.value},memory:if *local{src.payload()}else{src.memory}}));
                    updates.push((*s,if *local{Fact {value:self.facts[*o].memory,memory:0}}else{Fact {value:0,memory:self.facts[*o].memory}}));
                }
                Rule::Load(o,s)=>updates.push((*o,Fact {value:self.facts[*s].memory,memory:self.facts[*s].memory})),
                Rule::Store(target,value,sink,transfers_owner)=>{
                    let payload=self.facts[*value].payload();
                    let stored=if *transfers_owner {payload&!FRAME}else{payload};
                    updates.push((*target,Fact {value:0,memory:stored}));
                    if !transfers_owner&&self.facts[*target].value&!FRAME!=0 {updates.push((*sink,Fact {value:payload&FRAME,memory:0}));}
                }
                Rule::Return {out,input,owned}=>{let mut v=self.facts[*input];if *owned{v.value&=!FRAME;}updates.push((*out,v));}
                Rule::Sink(out,input)=>updates.push((*out,Fact {value:self.facts[*input].payload(),memory:0})),
                Rule::Call {out,args,ret,params,caller_sink}=>{
                    let substitute=|mask:u128| {
                        let mut result=mask&FRAME;
                        for (i,&a) in args.iter().enumerate(){
                            if mask&(1u128<<(2*i+1))!=0{result|=self.facts[a].value;}
                            if mask&(1u128<<(2*i+2))!=0{result|=self.facts[a].memory;}
                        }
                        result
                    };
                    let r=self.facts[*ret];updates.push((*out,Fact {value:substitute(r.value),memory:substitute(r.memory)}));
                    for (&param,&arg) in params.iter().zip(args) {
                        let memory=substitute(self.facts[param].memory);
                        updates.push((arg,Fact {value:0,memory}));
                        if self.facts[arg].value&!FRAME!=0 {updates.push((*caller_sink,Fact {value:memory&FRAME,memory:0}));}
                    }
                }
            }
            for (out,value) in updates {let merged=self.facts[out].union(value);if merged!=self.facts[out]{self.facts[out]=merged;for &user in &users[out]{if !queued[user]{queued[user]=true;queue.push_back(user);}}}}
        }
        for (f,meta) in p.funcs.iter().zip(&self.functions){
            if self.facts[meta.ret].payload()&FRAME!=0{return Err(error(f,"current-frame/buffer origin escapes through return (including raw ABI words)"));}
            if self.facts[meta.sink].payload()&FRAME!=0{return Err(error(f,"current-frame/buffer origin escapes through an indirect store, callee or tail edge"));}
        }Ok(())
    }
}
pub(crate) fn verify(p:&CompiledProgram,layouts:&crate::sir_layout::Layouts<'_>)->Result<(),Diagnostic>{
    let span=p.funcs.first().map(|f|f.span).unwrap_or_default();
    // Bound aggregate fact expansion before any per-word allocation. The
    // structural pass separately bounds expression/statement graph size.
    let total=p.funcs.iter().try_fold(0usize,|n,f|f.locals.iter().try_fold(n,|n,l|n.checked_add(l.qword_count)));
    if total.map_or(true,|n|n>262_144) {
        return Err(Diagnostic::error("E0901","origin storage-fact budget exceeded",span,"region analysis resource limit"));
    }
    let directory:HashMap<_,_>=p.funcs.iter().enumerate().map(|(i,f)|(f.name.as_str(),i)).collect();
    let mut sret_linear_fields=HashSet::new();
    for (function,f) in p.funcs.iter().enumerate(){
        for (slot,local) in f.locals.iter().enumerate(){
            let Type::Sret(name)=&local.ty else{continue;};
            let schema=Type::Struct(name.clone());
            for field in 0..layouts.sret_bytes(name)?/8{
                if layouts.field(&schema,field).is_some_and(|ty|layouts.is_linear(ty)){
                    sret_linear_fields.insert((function,slot,field));
                }
            }
        }
    }
    if p.funcs.iter().all(|f|f.locals.iter().all(|l|matches!(l.ty,Type::Int(_)|Type::BitInt {..}|Type::Bool|Type::Float(_)|Type::F32|Type::Void|Type::Enum(_))) && matches!(f.ret_ty,Type::Int(_)|Type::BitInt {..}|Type::Bool|Type::Float(_)|Type::F32|Type::Void|Type::Enum(_))) {
        // Absence of aggregate locals is insufficient on its own: raw fat
        // pointers can occur as expression-only temporaries.
        let mut statements:Vec<_>=p.funcs.iter().flat_map(|f|&f.body).collect();
        let mut expressions=Vec::new();let mut memory=false;
        while let Some(s)=statements.pop(){vb::charge_node(span)?;match s {
            SirStmt::Let {init,..}|SirStmt::Assign {val:init,..}|SirStmt::Expr(init)=>expressions.push(init),
            SirStmt::Return(Some(e))=>expressions.push(e),
            SirStmt::If {cond,then_body,else_body}=>{expressions.push(cond);statements.extend(then_body);statements.extend(else_body);}
            SirStmt::While {cond,body}=>{expressions.push(cond);statements.extend(body);}
            SirStmt::ForRange {start,end,body,..}=>{expressions.push(start);expressions.push(end);statements.extend(body);}
            SirStmt::Switch {scrut,cases,default_body}=>{expressions.push(scrut);for (_,b) in cases{statements.extend(b);}statements.extend(default_body);}
            SirStmt::TailCallSelf {args}=>expressions.extend(args),
            SirStmt::CfgGraph {blocks,..}=>for b in blocks{statements.extend(&b.stmts);match &b.term{SirCfgTerm::Branch {cond,..}|SirCfgTerm::Return(Some(cond))=>expressions.push(cond),_=>{}}},
            SirStmt::Return(None)|SirStmt::Break|SirStmt::Continue=>{},
            _=>memory=true,
        }}
        while let Some(e)=expressions.pop(){vb::charge_node(span)?;
            if matches!(e,SirExpr::StdCall {..}|SirExpr::ArrayLit {..}|SirExpr::ArrayRepeat {..}|SirExpr::StructLit {..}|SirExpr::StrId(_)|SirExpr::FieldLoad {..}|SirExpr::Index {..}|SirExpr::SafeGetOr {..}) {memory=true;break;}
            expressions.extend(expr_children(e));
        }
        if !memory{return Ok(());}
    }
    let mut a=Analysis {facts:Vec::new(),rules:Vec::new(),functions:Vec::new(),parts:HashMap::new(),sret_linear_fields,simd_work:0,span};
    for f in &p.funcs {
        a.span=f.span;
        if f.params.len()>63{return Err(error(f,"origin parameter budget exceeded (63)"));}
        let locals:Vec<_>=f.locals.iter().map(|_|a.node()).collect::<Result<Vec<_>,_>>()?;let mut words=Vec::new();let mut params=Vec::new();
        for (i,l) in f.locals.iter().enumerate(){
            let w=if matches!(l.ty,Type::Struct(_)|Type::Array(..)) {
                let parts:Vec<_>=(0..l.qword_count).map(|_|a.node()).collect::<Result<Vec<_>,_>>()?;
                a.rules.push(Rule::Join(locals[i],parts.clone()));
                for &word in &parts {a.rules.push(Rule::Load(word,locals[i]));}
                parts
            }else{vec![locals[i];l.qword_count]};
            words.push(w);
        }
        for (i,(_,_,s)) in f.params.iter().enumerate(){let n=locals[*s];a.facts[n]=Fact {value:1u128<<(2*i+1),memory:1u128<<(2*i+2)};for &word in &words[*s]{if word!=n {a.rules.push(Rule::Copy(word,n));}}params.push(n);}
        let ret=a.node()?;let sink=a.node()?;a.functions.push(Function {locals,words,params,ret,sink});
    }
    for (i,f) in p.funcs.iter().enumerate(){a.span=f.span;a.body(f,i,&directory)?;}
    a.solve(p)
}
