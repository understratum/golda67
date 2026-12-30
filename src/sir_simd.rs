//! Contracts for local-storage SIMD loops. All lanes are machine qwords;
//! packed/F32/aggregate lanes are not interchangeable with qword arrays.
use crate::{ast::*,diag::Diagnostic,verifier_budget as vb};
fn error(f:&SirFunc,msg:&str)->Diagnostic {
    Diagnostic::error("E0901",format!("SIMD contract in `{}`: {msg}",f.name),f.span,"invalid SIMD operand shape or storage extent")
}
fn lane(t:&Type)->Option<bool> {
    match t {Type::Int(_)|Type::BitInt {bits:64,..}=>Some(false),Type::Float(_)=>Some(true),_=>None}
}
fn array(f:&SirFunc,slot:usize,len:usize)->Result<bool,Diagnostic> {
    vb::charge_work(1,f.span)?;
    let local=&f.locals[slot];
    let Type::Array(elem,n)=&local.ty else{return Err(error(f,"array operand must be a local qword array"));};
    if len>*n||len>local.qword_count {return Err(error(f,"trip-count cap exceeds array extent"));}
    lane(elem).ok_or_else(||error(f,"lane must be an integer qword or f64, not packed/aggregate storage"))
}
pub(crate) fn verify(f:&SirFunc,kind:VecLoopKind,dst:usize,a:usize,b:Option<usize>,len:usize)->Result<(),Diagnostic> {
    vb::charge_work(1,f.span)?;
    use VecLoopKind::*;
    // The backend uses signed counters and an 8-byte element stride. Check
    // arithmetic explicitly, independently of any plausible frame-size limit.
    if len.checked_mul(8).map_or(true,|bytes|bytes>isize::MAX as usize){return Err(error(f,"trip-count byte extent overflows signed addressing"));}
    let (float,binary,reduction)=match kind {
        AddI64|SubI64|XorI64|DynAddI64 {..}=>(Some(false),true,false),
        AddF64|FmaF64|DynAddF64 {..}=>(Some(true),true,false),
        ScaleBiasI64 {..}=>(Some(false),false,false),ScaleBiasF64 {..}=>(Some(true),false,false),
        CopyFillI64=>(None,false,false), // A bitwise qword copy supports f64 too.
        DotI64=>(Some(false),true,true),DotF64=>(Some(true),true,true),
    };
    if b.is_some()!=binary{return Err(error(f,"operation has missing or extraneous second source"));}
    let actual=array(f,a,len)?;
    if float.is_some_and(|expected|expected!=actual){return Err(error(f,"source lane kind disagrees with operation"));}
    if let Some(b)=b {if array(f,b,len)?!=actual{return Err(error(f,"source lane kinds disagree"));}}
    if reduction {
        if lane(&f.locals[dst].ty)!=Some(actual){return Err(error(f,"reduction destination must be a matching scalar qword"));}
    }else if array(f,dst,len)?!=actual{return Err(error(f,"destination lane kind disagrees with source"));}
    if let Some(s)=kind.dyn_len_slot(){
        if !matches!(f.locals[s].ty,Type::Int(_)|Type::BitInt {bits:64,..}){return Err(error(f,"dynamic trip count must be an integer qword"));}
    }
    Ok(())
}
