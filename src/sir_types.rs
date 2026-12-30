//! Logical aggregate/signature compatibility, separate from register classes.
//! Refinement proofs are intentionally not inferred from interval annotations.
use crate::{ast::*,diag::Diagnostic,sir_layout::Layouts,sir_verify::expr_children,stdlib::StdFn,verifier_budget as vb};
use std::collections::HashMap;
#[derive(Clone,Copy,Debug)]
enum Ty<'a> { Zero, Lane(Option<&'a Type>,u8), Sret(&'a str), Decl(&'a Type), Int,Float,Bool,Str,Void,Ref(&'a Type),Owned,Mapped,ScopedWord,ScopedParticipant,Dma,Flight,Device,Irq,Future(&'a Type,FuturePhase),Chan(&'a Type,ChanPhase),Slice(Option<&'a Type>,bool),Fat }
static HANDLE_INT:Type=Type::int();
fn err(f:&SirFunc,msg:impl Into<String>)->Diagnostic {Diagnostic::error("E0901",format!("logical types in `{}`: {}",f.name,msg.into()),f.span,"invalid logical/physical SIR type contract")}
fn normalize(t:Ty<'_>)->Ty<'_> {match t {
    Ty::Decl(Type::AbiWord {view,lane})=>Ty::Lane(Some(view),*lane),
    Ty::Decl(Type::Sret(name))=>Ty::Sret(name),
    Ty::Decl(Type::Int(_)|Type::BitInt {..})=>Ty::Int,
    Ty::Decl(Type::Float(_)|Type::F32)=>Ty::Float,Ty::Decl(Type::Bool)=>Ty::Bool,Ty::Decl(Type::Str)=>Ty::Str,Ty::Decl(Type::Void)=>Ty::Void,
    Ty::Decl(Type::OwnedBuf)=>Ty::Owned,Ty::Decl(Type::MappedPages)=>Ty::Mapped,Ty::Decl(Type::ScopedFutexWord)=>Ty::ScopedWord,Ty::Decl(Type::ScopedFutexParticipant)=>Ty::ScopedParticipant,Ty::Decl(Type::DmaBuf)=>Ty::Dma,Ty::Decl(Type::DmaInFlight)=>Ty::Flight,
    Ty::Decl(Type::Ref(elem))=>Ty::Ref(elem),
    Ty::Decl(Type::Future(elem,phase))=>Ty::Future(elem,*phase),
    Ty::Decl(Type::Chan(elem,phase))=>Ty::Chan(elem,*phase),
    Ty::Decl(Type::Slice {elem,mutable})=>Ty::Slice(Some(elem),*mutable),_=>t,
}}
// Storage boundaries are invariant in encoding, unlike scalar GPR arguments.
// In particular a pointer to u8 cannot become a pointer to u64 just because
// both scalar values are carried in a 64-bit register. Refined Int intervals
// are not accepted as proofs here; their machine encoding is signed i64.
fn storage_compatible(mut a:&Type,mut b:&Type,f:&SirFunc)->Result<(),Diagnostic> {
    // Containers have one element type; walk the chain without recursion or
    // a heap worklist. Named aggregates compare nominal identities here.
    loop {match (a,b) {
        (Type::Int(_),Type::Int(_))|
        (Type::Int(_),Type::BitInt {signed:true,bits:64})|
        (Type::BitInt {signed:true,bits:64},Type::Int(_))=>return Ok(()),
        (Type::BitInt {signed:a,bits:n},Type::BitInt {signed:b,bits:m}) if a==b&&n==m=>return Ok(()),
        (Type::Float(_),Type::Float(_))|(Type::F32,Type::F32)|
        (Type::Bool,Type::Bool)|(Type::Str,Type::Str)|(Type::Void,Type::Void)|
        (Type::OwnedBuf,Type::OwnedBuf)|(Type::MappedPages,Type::MappedPages)|(Type::ScopedFutexWord,Type::ScopedFutexWord)|(Type::ScopedFutexParticipant,Type::ScopedFutexParticipant)|(Type::DmaBuf,Type::DmaBuf)|
        (Type::DmaInFlight,Type::DmaInFlight)|(Type::I64x4,Type::I64x4)|(Type::F64x4,Type::F64x4)=>return Ok(()),
        (Type::Chan(x,px),Type::Chan(y,py)) if *px==*py=>{a=x;b=y;},
        (Type::Future(x,px),Type::Future(y,py)) if *px==*py=>{a=x;b=y;},
        (Type::Ref(x),Type::Ref(y))=>{a=x;b=y;},
        (Type::Array(x,n),Type::Array(y,m)) if n==m=>{a=x;b=y;},
        (Type::Slice {elem:x,mutable:am},Type::Slice {elem:y,mutable:bm}) if am==bm=>{a=x;b=y;},
        (Type::Struct(a),Type::Struct(b))|(Type::Enum(a),Type::Enum(b))|
        (Type::DeviceCap(a),Type::DeviceCap(b)) if a==b=>return Ok(()),
        _=>return Err(err(f,"incompatible storage element layout or encoding")),
    }}
}
fn compatible(actual:Ty<'_>,expected:Ty<'_>,f:&SirFunc)->Result<(),Diagnostic> {
    match (normalize(actual),normalize(expected)) {
        (Ty::Sret(a),Ty::Sret(b)) if a==b=>{},
        (Ty::Zero,Ty::Lane(..)|Ty::Int|Ty::Zero)|(Ty::Int,Ty::Zero)|(Ty::Lane(..),Ty::Int|Ty::Zero)=>{},
        (Ty::Lane(a,i),Ty::Lane(b,j)) if i==j=>{if let(Some(a),Some(b))=(a,b){storage_compatible(a,b,f)?;}},
        (Ty::Int,Ty::Int)|(Ty::Float,Ty::Float)|(Ty::Bool,Ty::Bool)|(Ty::Str,Ty::Str)|(Ty::Void,Ty::Void)|(Ty::Owned,Ty::Owned)|(Ty::Mapped,Ty::Mapped)|(Ty::ScopedWord,Ty::ScopedWord)|(Ty::ScopedParticipant,Ty::ScopedParticipant)|(Ty::Dma,Ty::Dma)|(Ty::Flight,Ty::Flight)=>{},
        (Ty::Decl(Type::Array(a,n)),Ty::Decl(Type::Array(b,m))) if n==m=>storage_compatible(a,b,f)?,
        (Ty::Decl(Type::Struct(a)),Ty::Decl(Type::Struct(b)))|(Ty::Decl(Type::Enum(a)),Ty::Decl(Type::Enum(b))) if a==b=>{},
        (Ty::Decl(Type::DeviceCap(a)),Ty::Decl(Type::DeviceCap(b))) if a==b=>{},
        (Ty::Future(a,pa),Ty::Future(b,pb)) if pa==pb=>storage_compatible(a,b,f)?,
        (Ty::Chan(a,pa),Ty::Chan(b,pb)) if pa==pb=>storage_compatible(a,b,f)?,
        (Ty::Decl(Type::I64x4),Ty::Decl(Type::I64x4))|(Ty::Decl(Type::F64x4),Ty::Decl(Type::F64x4))=>{},
        (Ty::Ref(a),Ty::Ref(b))=>storage_compatible(a,b,f)?,
        (Ty::Slice(a,am),Ty::Slice(b,bm)) if am||!bm=>{if let (Some(a),Some(b))=(a,b){storage_compatible(a,b,f)?;}},
        // These are explicitly erased lowered ABI carriers. The region pass
        // still follows their payload through raw pointer/length operations.
        (Ty::Fat,Ty::Str|Ty::Slice(..))|(Ty::Str|Ty::Slice(..),Ty::Fat)|(Ty::Fat,Ty::Fat)=>{},
        (Ty::Device,Ty::Decl(Type::DeviceCap(_)))=>{},
        (Ty::Irq,Ty::Decl(Type::IrqCap(_)))=>{},
        // Enum constructors lower to integer tags; tag validity is not a
        // semantic refinement proved by this checker.
        (Ty::Int|Ty::Zero,Ty::Decl(Type::Enum(_)))|(Ty::Decl(Type::Enum(_)),Ty::Int)=>{},
        _=>return Err(err(f,format!("incompatible nominal type, aggregate shape, slice element or mutability: {actual:?} -> {expected:?}"))),
    }Ok(())
}
fn int_storage(ty:&Type,f:&SirFunc)->bool { storage_compatible(ty,&HANDLE_INT,f).is_ok() }
// Kernel errors may span negative errno values; the written status cannot
// inhabit an arbitrary refined integer interval even though it is eight bytes.
fn scoped_status_slice(ty:Ty<'_>)->bool {
    matches!(normalize(ty),Ty::Slice(Some(Type::Int(iv)),true) if *iv==Interval::full_i64())
}
fn scheduled_int(ty:Ty<'_>,f:&SirFunc)->bool {
    matches!(normalize(ty),Ty::Future(inner,FuturePhase::Scheduled) if int_storage(inner,f))
}
fn scheduled_int_ref(ty:Ty<'_>,f:&SirFunc)->bool {
    matches!(normalize(ty),Ty::Ref(Type::Future(inner,FuturePhase::Scheduled)) if int_storage(inner,f))
}
fn open_int_chan(ty:Ty<'_>,f:&SirFunc)->bool {
    matches!(normalize(ty),Ty::Chan(inner,ChanPhase::Open) if int_storage(inner,f))
}
fn open_int_chan_ref(ty:Ty<'_>,f:&SirFunc)->bool {
    matches!(normalize(ty),Ty::Ref(Type::Chan(inner,ChanPhase::Open)) if int_storage(inner,f))
}
fn return_value_type(f:&SirFunc)->&Type {
    if f.is_async { if let Type::Future(inner,_)=&f.ret_ty {inner} else {&f.ret_ty} } else {&f.ret_ty}
}
struct Checker<'a> { f:&'a SirFunc, funcs:&'a HashMap<&'a str,&'a SirFunc>, layouts:&'a Layouts<'a> }
impl<'a> Checker<'a> {
    fn expression(&self,e:&'a SirExpr)->Result<Ty<'a>,Diagnostic> {
        enum Task<'a>{Enter(&'a SirExpr),Exit(&'a SirExpr,usize)}
        let mut tasks=vec![Task::Enter(e)];let mut values=Vec::new();
        while let Some(task)=tasks.pop(){match task {
            Task::Enter(e)=>{vb::charge_node(self.f.span)?;let c=expr_children(e);tasks.push(Task::Exit(e,c.len()));for child in c.rev(){tasks.push(Task::Enter(child));}},
            Task::Exit(e,n)=>{
                vb::charge_work(1,self.f.span)?;
                let start=values.len()-n;let c=&values[start..];
                use SirExpr::*;
                let ty=match e {
                    Int(0)=>Ty::Zero,Int(_)=>Ty::Int,FloatBits(_)=>Ty::Float,Bool(_)=>Ty::Bool,StrId(_)=>Ty::Str,Var(s)=>Ty::Decl(&self.f.locals[*s].ty),
                    Await { future_slot } => match &self.f.locals[*future_slot].ty {
                        Type::Future(inner,FuturePhase::Pending|FuturePhase::Scheduled)=>Ty::Decl(inner),
                        Type::Future(..)=>return Err(err(self.f,"cancelled future cannot be awaited")),
                        _=>return Err(err(self.f,"await requires a linear Future value")),
                    },
                    FieldLoad {base_slot,offset_slots}=>Ty::Decl(self.layouts.field(&self.f.locals[*base_slot].ty,*offset_slots).ok_or_else(||err(self.f,"field load is not a declared struct field"))?),
                    ArrayLit {slot,..}|ArrayRepeat {slot,..}=>{
                        let Type::Array(elem,_)=&self.f.locals[*slot].ty else{return Err(err(self.f,"array storage type"));};
                        for &actual in c{compatible(actual,Ty::Decl(elem),self.f)?;}
                        Ty::Decl(&self.f.locals[*slot].ty)
                    }
                    StructLit {slot,..}=>{
                        for (i,&actual) in c.iter().enumerate(){compatible(actual,Ty::Decl(self.layouts.field(&self.f.locals[*slot].ty,i).ok_or_else(||err(self.f,"struct field missing"))?),self.f)?;}
                        Ty::Decl(&self.f.locals[*slot].ty)
                    }
                    Index {base_slot,..}|SafeGetOr {base_slot,..}=>{
                        let Type::Array(elem,_)=&self.f.locals[*base_slot].ty else{return Err(err(self.f,"array element type"));};
                        if c.len()==2{compatible(c[1],Ty::Decl(elem),self.f)?;}Ty::Decl(elem)
                    }
                    Call {func_name,..}=>{
                        let callee=self.funcs[func_name.as_str()];
                        for (&actual,(_,expected,_)) in c.iter().zip(&callee.params){compatible(actual,Ty::Decl(expected),self.f)?;}
                        Ty::Decl(&callee.ret_ty)
                    }
                    Select {..}=>{compatible(c[1],c[2],self.f)?;compatible(c[2],c[1],self.f)?;if matches!(c[1],Ty::Zero){c[2]}else{c[1]}}
                    ParReduce {..}=>{compatible(c[3],c[2],self.f)?;c[2]},
                    StdCall {func,args}=>{
                        use crate::intrinsic_contracts::ResultKind as R;
                        // These handle consumers use erased machine-word ABI
                        // signatures, but must not accept arbitrary integers
                        // or a handle from the other runtime table.
                        let valid_handle=match func {
                            StdFn::SchedFree=>matches!(normalize(c[0]),Ty::Future(inner,_) if int_storage(inner,self.f)),
                            StdFn::SchedCancel=>scheduled_int(c[0],self.f),
                            StdFn::SchedPoll|StdFn::SchedValue=>scheduled_int_ref(c[0],self.f),
                            StdFn::SchedSelect2=>scheduled_int_ref(c[0],self.f)&&scheduled_int_ref(c[1],self.f),
                            StdFn::SchedSelect3=>scheduled_int_ref(c[0],self.f)&&scheduled_int_ref(c[1],self.f)&&scheduled_int_ref(c[2],self.f),
                            StdFn::ChanFree=>matches!(normalize(c[0]),Ty::Chan(inner,_) if int_storage(inner,self.f)),
                            StdFn::ChanClose=>open_int_chan(c[0],self.f),
                            StdFn::ChanSend=>open_int_chan_ref(c[0],self.f)&&matches!(normalize(c[1]),Ty::Int|Ty::Zero),
                            StdFn::ChanReceive=>open_int_chan_ref(c[0],self.f),
                            _=>true,
                        };
                        if !valid_handle{return Err(err(self.f,"invalid scheduler or channel handle type/phase"));}
                        match func {
                            StdFn::ScopedWordCreate|StdFn::ScopedWordDrop=>{
                                if !scoped_status_slice(c[1]) {return Err(err(self.f,"scoped word status requires mutable unrefined int64 slice"));}
                                Ty::ScopedWord
                            }
                            StdFn::TryResizeBuf=>{
                                match normalize(c[2]) {Ty::Slice(Some(Type::Int(_)),true)=>{},_=>return Err(err(self.f,"resize status requires mutable signed int64 slice"))}
                                Ty::Owned
                            }
                            StdFn::HostPollMany=>{
                                match normalize(c[0]) {
                                    Ty::Slice(Some(Type::BitInt {signed:false,bits:8}),true)=>{},
                                    _=>return Err(err(self.f,"host poll buffer requires a checked mutable u8 slice")),
                                }
                                Ty::Int
                            }
                            StdFn::HostGetcwd|StdFn::HostUname|StdFn::HostGetcpu|StdFn::HostSysinfo|StdFn::HostTimes=>{
                                match normalize(c[0]) {
                                    Ty::Slice(Some(Type::BitInt {signed:false,bits:8}),true)=>{},
                                    _=>return Err(err(self.f,"host output buffer requires a checked mutable u8 slice")),
                                }
                                Ty::Int
                            }
                            StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostLstat|StdFn::HostReadlink|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs|StdFn::HostReadDir|StdFn::HostRead|StdFn::HostWrite|StdFn::HostSocketSend|StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostRun|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostClockRes|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime=>{
                                match normalize(c[1]) {
                                    Ty::Slice(Some(Type::BitInt {signed:false,bits:8}),mutable) if !matches!(func,StdFn::HostRead|StdFn::HostReadDir|StdFn::HostLstat|StdFn::HostReadlink|StdFn::HostGetrandom|StdFn::HostSchedGetparam|StdFn::HostSchedRrGetInterval|StdFn::HostSchedGetattr|StdFn::HostCapget|StdFn::HostResIds|StdFn::HostGroups|StdFn::HostRlimit|StdFn::HostRusage|StdFn::HostStatx|StdFn::HostFstatat|StdFn::HostStatfs|StdFn::HostFstatfs|StdFn::HostClockRead|StdFn::HostFstat|StdFn::HostSocketLocal|StdFn::HostSocketPeer|StdFn::HostSocketRecvFrom|StdFn::HostSocketRecv|StdFn::HostEpollWait|StdFn::HostEpollPwait|StdFn::HostClockRes|StdFn::HostEpollPwait2|StdFn::HostTimerfdGettime)||mutable=>{},
                                    _=>return Err(err(self.f,"host bulk I/O requires a checked u8 slice with matching mutability")),
                                }
                                if matches!(func,StdFn::HostSocketSendTo|StdFn::HostSocketRecvFrom) {
                                    match normalize(c[4]) {Ty::Slice(Some(Type::BitInt {signed:false,bits:8}),mutable) if *func==StdFn::HostSocketSendTo || mutable=>{},_=>return Err(err(self.f,"socket address requires a checked u8 slice"))}
                                }
                                if matches!(func,StdFn::HostEpollPwait|StdFn::HostEpollPwait2) {
                                    match normalize(c[3]) {Ty::Slice(Some(Type::BitInt {signed:false,bits:8}),_)=>{},_=>return Err(err(self.f,"epoll_pwait signal set requires a checked u8 slice"))}
                                }
                                Ty::Int
                            }
                            StdFn::BytesAsStr=>{
                                match normalize(c[0]) {
                                    Ty::Slice(Some(Type::BitInt {signed:false,bits:8}),_)=>{},
                                    _=>return Err(err(self.f,"bytes_as_str requires a checked nominal u8 slice")),
                                }
                                Ty::Str
                            }
                            StdFn::FatPtrMake=>{
                                if let Ty::Lane(Some(view),0)=normalize(c[0]){
                                    if let Ty::Lane(Some(other),lane)=normalize(c[1]){if lane!=1{return Err(err(self.f,"pointer used as ABI length lane"));}storage_compatible(view,other,self.f)?;}
                                    Ty::Decl(view)
                                }else{Ty::Fat}
                            },
                            StdFn::FatPtrRawPtr|StdFn::FatPtrRawLen=>{
                                let view=match c[0]{Ty::Decl(t @ (Type::Str|Type::Slice {..}|Type::Ref(_)))=>Some(t),_=>None};
                                Ty::Lane(view,if *func==StdFn::FatPtrRawPtr{0}else{1})
                            },
                            StdFn::SretBorrow=>{
                                let Ty::Decl(Type::Struct(name))=c[0] else{return Err(err(self.f,"SRET borrow requires nominal struct backing storage"));};
                                if !matches!(args[0],Var(_)){return Err(err(self.f,"SRET backing must be a stable local"));}
                                Ty::Sret(name)
                            },
                            StdFn::SretStore {field}=>{
                                if !matches!(args[0],Var(_)){return Err(err(self.f,"SRET store requires a stable output-capability local"));}
                                let Ty::Sret(name)=normalize(c[0]) else{return Err(err(self.f,"SRET store requires nominal output capability"));};
                                let ty=self.layouts.field(&Type::Struct(name.into()),*field).ok_or_else(||err(self.f,"SRET field outside nominal schema"))?;
                                if matches!(ty,Type::Array(..)|Type::Struct(_)|Type::Slice {..}|Type::Str|Type::Ref(_)|Type::Sret(_)){return Err(err(self.f,"SRET field must be a flattened physical word"));}
                                compatible(c[1],Ty::Decl(ty),self.f)?;Ty::Void
                            },
                            StdFn::SharedBorrow=>{
                                let Ty::Decl(t)=c[0] else{return Err(err(self.f,"shared borrow needs a stable scalar local"));};
                                if !matches!(args[0],Var(_))||!(t.is_int()||t.is_float()||matches!(t,Type::Bool)||matches!(t,Type::Future(..))||matches!(t,Type::Chan(..))){return Err(err(self.f,"shared borrow needs a stable scalar local"));}
                                Ty::Ref(t)
                            }
                            StdFn::SharedRead {kind}=>{
                                let Ty::Ref(t)=normalize(c[0]) else{return Err(err(self.f,"shared read requires reference"));};
                                let expected=if t.is_float(){crate::stdlib::RefKind::Float}else if matches!(t,Type::Bool){crate::stdlib::RefKind::Bool}else{crate::stdlib::RefKind::Int};
                                if *kind!=expected{return Err(err(self.f,"shared read encoding disagrees with referent"));}
                                Ty::Decl(t)
                            }
                            StdFn::SliceFromArray=>{
                                let Ty::Decl(Type::Array(elem,len))=c[0] else{return Err(err(self.f,"slice-from-array type"));};
                                // The emitter takes an address of local storage,
                                // not an arbitrary array-valued expression. Its
                                // length is derived from that same storage.
                                if !matches!(&args[0],Var(_)|ArrayLit {..}|ArrayRepeat {..}) {
                                    return Err(err(self.f,"unsupported slice-from-array address operand"));
                                }
                                if !matches!(args[1],Int(n) if usize::try_from(n).ok()==Some(*len)) {
                                    return Err(err(self.f,"slice-from-array extent disagrees with storage"));
                                }
                                Ty::Slice(Some(elem),true)
                            }
                            StdFn::SliceFromBuf=>Ty::Slice(None,true),
                            StdFn::SliceSubslice {elem_size}=>{
                                if let Ty::Slice(Some(elem),_)=normalize(c[0]) {
                                    if self.layouts.bytes(elem)?!=usize::from(*elem_size) {return Err(err(self.f,"subslice descriptor disagrees with element layout"));}
                                }c[0]
                            },
                            StdFn::SliceSet {elem_size,is_f32}=>{
                                if let Ty::Slice(elem,mutable)=normalize(c[0]) {
                                    if !mutable{return Err(err(self.f,"store through immutable slice"));}
                                    if let Some(elem)=elem {
                                        compatible(c[2],Ty::Decl(elem),self.f)?;
                                        if self.layouts.bytes(elem)?!=usize::from(*elem_size)||elem.is_float()!=*is_f32{return Err(err(self.f,"slice store descriptor disagrees with element type"));}
                                    }
                                }Ty::Void
                            }
                            StdFn::SliceGet {elem_size,signed,bits,..}|StdFn::SliceSum {elem_size,signed,bits}=>{
                                if let Ty::Slice(Some(elem),_)=normalize(c[0]) {
                                    if self.layouts.bytes(elem)?!=usize::from(*elem_size){return Err(err(self.f,"slice load descriptor disagrees with element type"));}
                                    if matches!(func,StdFn::SliceGet {is_f32:true,..}) != matches!(elem,Type::F32) {
                                        return Err(err(self.f,"slice load descriptor disagrees with float encoding"));
                                    }
                                    let integer=match elem {
                                        Type::Int(_)=>Some((true,64)),
                                        Type::BitInt {signed,bits}=>Some((*signed,*bits)),
                                        _=>None,
                                    };
                                    if let Some(expected)=integer {
                                        if (*signed,*bits)!=expected {return Err(err(self.f,"slice load descriptor disagrees with integer encoding"));}
                                    }
                                    if matches!(func,StdFn::SliceSum {..}) && integer.is_none() {
                                        return Err(err(self.f,"slice sum requires integer element encoding"));
                                    }
                                }
                                if matches!(func,StdFn::SliceGet {is_f32:true,..}){Ty::Float}else{Ty::Int}
                            }
                            StdFn::GetOr=>{
                                if let Ty::Decl(Type::Array(elem,_))=c[0]{compatible(c[2],Ty::Decl(elem),self.f)?;Ty::Decl(elem)}else{return Err(err(self.f,"GetOr array type"));}
                            }
                            StdFn::ArrayContains|StdFn::ArrayCount|StdFn::BinarySearch=>{
                                if let Ty::Decl(Type::Array(elem,_))=c[0]{compatible(c[1],Ty::Decl(elem),self.f)?;}
                                if *func==StdFn::ArrayContains{Ty::Bool}else{Ty::Int}
                            }
                            _=>match func.signature().result {
                                R::Sret=>return Err(err(self.f,"missing nominal SRET contract")),R::Ref=>return Err(err(self.f,"missing reference intrinsic contract")),R::Int=>Ty::Int,R::Float=>Ty::Float,R::Bool=>Ty::Bool,R::Str=>Ty::Str,R::Void=>Ty::Void,R::Owned=>Ty::Owned,R::Mapped=>Ty::Mapped,R::ScopedWord=>Ty::ScopedWord,R::Dma=>Ty::Dma,R::Flight=>Ty::Flight,R::Device=>Ty::Device,R::Irq=>Ty::Irq,R::Fat=>Ty::Fat,R::Slice=>Ty::Slice(None,true),R::Argument(i)=>*c.get(i).ok_or_else(||err(self.f,"dependent intrinsic result missing"))?,R::Future=>{
                                    if *func==StdFn::SchedCancel {
                                        let Ty::Future(inner,_)=normalize(c[0]) else{unreachable!()};
                                        Ty::Future(inner,FuturePhase::Cancelled)
                                    } else {Ty::Future(&HANDLE_INT,FuturePhase::Scheduled)}
                                },R::Chan=>{
                                    if *func==StdFn::ChanClose {
                                        let Ty::Chan(inner,_)=normalize(c[0]) else{unreachable!()};
                                        Ty::Chan(inner,ChanPhase::Closed)
                                    } else {Ty::Chan(&HANDLE_INT,ChanPhase::Open)}
                                },
                            }
                        }
                    }
                    Binary {op,..}|FloatBin {op,..} if matches!(op,BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge|BinOp::And|BinOp::Or)=>Ty::Bool,
                    Unary {op:UnaryOp::Not,..}=>Ty::Bool,
                    FloatBin {..}|Fma {..}=>Ty::Float,
                    Binary {..}|Unary {..}|Popcnt(_)|Tzcnt(_)|Lzcnt(_)|Bswap(_)|Rotl(..)|Rotr(..)|Abs(_)|Min(..)|Max(..)|Clamp(..)|AndNot(..)|Blsr(_)|Blsi(_)|Lea {..}|ClosedFormLinearSum {..}|ClosedFormSquareSum {..}|ClosedFormXorZeroToN {..}|RuntimeDivMagic {..}=>Ty::Int,
                };
                values.truncate(start);values.push(ty);
            }
        }}
        values.pop().ok_or_else(||err(self.f,"missing expression type"))
    }
    fn expect(&self,e:&'a SirExpr,t:&'a Type)->Result<(),Diagnostic>{compatible(self.expression(e)?,Ty::Decl(t),self.f)}
}
pub(crate) fn verify<'a>(f:&'a SirFunc,funcs:&'a HashMap<&'a str,&'a SirFunc>,layouts:&'a Layouts<'a>)->Result<(),Diagnostic>{
    vb::charge_node(f.span)?;
    let c=Checker {f,funcs,layouts};let mut stmts:Vec<_>=f.body.iter().collect();
    while let Some(s)=stmts.pop(){vb::charge_node(f.span)?;match s {
        SirStmt::Let {slot,init}|SirStmt::Assign {slot,val:init}=>{
            if matches!(f.locals[*slot].ty,Type::Sret(_))&&f.params.iter().any(|(_,_,s)|s==slot){return Err(err(f,"cannot rebind an output parameter and discharge the wrong storage postcondition"));}
            c.expect(init,&f.locals[*slot].ty)?;
        },
        SirStmt::IndexAssign {base_slot,idx,val}=>{
            c.expression(idx)?;
            let Type::Array(elem,_)=&f.locals[*base_slot].ty else{return Err(err(f,"store to non-array local"));};c.expect(val,elem)?;
        }
        SirStmt::FieldAssign {base_slot,offset_slots,val}=>c.expect(val,layouts.field(&f.locals[*base_slot].ty,*offset_slots).ok_or_else(||err(f,"store to undeclared struct field"))?)?,
        SirStmt::Expr(e)=>{c.expression(e)?;}
        SirStmt::Return(Some(e))=>c.expect(e,return_value_type(f))?,SirStmt::Return(None)=>{},
        SirStmt::If {cond,then_body,else_body}=>{c.expression(cond)?;stmts.extend(then_body);stmts.extend(else_body);}
        SirStmt::While {cond,body}=>{c.expression(cond)?;stmts.extend(body);}
        SirStmt::ForRange {start,end,body,..}=>{c.expression(start)?;c.expression(end)?;stmts.extend(body);}
        SirStmt::Switch {scrut,cases,default_body}=>{c.expression(scrut)?;for (_,body) in cases{stmts.extend(body);}stmts.extend(default_body);}
        SirStmt::TailCallSelf {args}=>for (e,(_,ty,_)) in args.iter().zip(&f.params){c.expect(e,ty)?;},
        SirStmt::Prefetch {idx,..}=>{c.expression(idx)?;}
        SirStmt::CfgGraph {blocks,..}=>for b in blocks{stmts.extend(&b.stmts);match &b.term {
            SirCfgTerm::Branch {cond,..}=>{c.expression(cond)?;},SirCfgTerm::Return(Some(e))=>c.expect(e,return_value_type(f))?,_=>{}
        }},
        SirStmt::SimdVecLoop {kind,dst_slot,src_a,src_b,len,..}=>crate::sir_simd::verify(f,*kind,*dst_slot,*src_a,*src_b,*len)?,
        SirStmt::Break|SirStmt::Continue=>{},
    }}Ok(())
}

#[cfg(test)]
mod scoped_status_tests {
    use super::*;
    #[test]
    fn participant_is_nominally_distinct_from_owner_and_integers() {
        let p=crate::compile_to_sir_with_tier("fn main()->int{return 0}",OptTier::O0).unwrap();
        let f=&p.funcs[0];
        let owner=Type::ScopedFutexWord;
        let participant=Type::ScopedFutexParticipant;
        assert!(owner.is_linear() && participant.is_linear());
        assert!(!owner.same_base(&participant));
        assert!(compatible(Ty::Decl(&participant),Ty::Decl(&participant),f).is_ok());
        assert!(compatible(Ty::Decl(&participant),Ty::Decl(&owner),f).is_err());
        assert!(compatible(Ty::Decl(&owner),Ty::Decl(&participant),f).is_err());
        assert!(compatible(Ty::Int,Ty::Decl(&participant),f).is_err());
        assert!(storage_compatible(&owner,&participant,f).is_err());
    }
    #[test]
    fn status_requires_mutable_unrefined_int_storage() {
        let full=Type::int();
        let positive=Type::Int(Interval::range(0,255));
        let nonzero=Type::Int(Interval {non_zero:true,..Interval::full_i64()});
        let byte=Type::BitInt {signed:false,bits:8};
        assert!(scoped_status_slice(Ty::Slice(Some(&full),true)));
        assert!(!scoped_status_slice(Ty::Slice(Some(&full),false)));
        for elem in [&positive,&nonzero,&byte] {
            assert!(!scoped_status_slice(Ty::Slice(Some(elem),true)));
        }
        assert!(!scoped_status_slice(Ty::Slice(None,true)));
        assert!(!scoped_status_slice(Ty::Fat));
    }
}
