//! Actual Golda-internal x86 call ABI, not the platform C/FFI convention:
//! scalar and FP bits occupy one integer lane, views occupy (address,length).
//! Flat aggregates are passed as by-value lanes; aggregate returns still need
//! frontend SRET lowering. Unsupported shapes are diagnosed, never truncated.
use crate::{ast::*,diag::Diagnostic};
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Class {Void,Word,View,Aggregate {bytes:usize}}
impl Class {pub(crate) fn words(self)->usize{match self{Self::Void=>0,Self::Word=>1,Self::View=>2,Self::Aggregate {bytes}=>bytes.div_ceil(8).max(1)}}}
pub(crate) fn class(t:&Type)->Option<Class>{Some(match t{
    Type::Void=>Class::Void,
    Type::Str|Type::Slice {..}|Type::Ref(_)=>Class::View,
    Type::AbiWord {..}|Type::Sret(_)|Type::Int(_)|Type::BitInt {..}|Type::Bool|Type::Float(_)|Type::F32|Type::Enum(_)|Type::OwnedBuf|Type::MappedPages|Type::ScopedFutexWord|Type::ScopedFutexParticipant|Type::DmaBuf|Type::DmaInFlight|Type::DeviceCap(_)|Type::IrqCap(_)|Type::Chan(..)|Type::Future(..)=>Class::Word,
    Type::Array(..)|Type::Struct(_)|Type::I64x4|Type::F64x4=>return None,
})}
pub(crate) fn parameter(t:&Type,structs:&[StructDef])->Option<Class>{
    if let Some(c)=class(t){return Some(c);}
    let bytes=match t{
        Type::Array(elem,n) if class(elem)==Some(Class::Word)=>{
            let width=match elem.as_ref(){Type::F32=>4,Type::BitInt {bits,..} if (1..=64).contains(bits)=>usize::from(*bits).div_ceil(8).next_power_of_two(),Type::BitInt {..}=>return None,_=>8};n.checked_mul(width)?
        },
        Type::Struct(name)=>{let def=structs.iter().find(|d|d.name==*name)?;if def.fields.iter().any(|(_,t)|class(t)!=Some(Class::Word)){return None;}def.fields.len().checked_mul(8)?},
        _=>return None,
    };Some(Class::Aggregate {bytes})
}
fn error(f:&SirFunc,msg:&str)->Diagnostic{Diagnostic::error("E0902",format!("physical x86 ABI in `{}`: {msg}",f.name),f.span,"unsupported or overflowing physical ABI shape").with_fix("flatten aggregate words and use an explicit checked SRET view; do not pass aggregate values as scalar registers")}
pub(crate) fn address_form(e:&SirExpr)->bool{
    let mut pending=vec![e];let mut fuel=1024usize;
    while let Some(e)=pending.pop(){if fuel==0{return false;}fuel-=1;match e{
        SirExpr::Var(_)|SirExpr::ArrayLit {..}|SirExpr::ArrayRepeat {..}|SirExpr::StructLit {..}=>{},
        SirExpr::Select {then_val,else_val,..}=>{pending.push(then_val);pending.push(else_val);},
        SirExpr::StdCall {func:crate::stdlib::StdFn::BlackBox,args} if args.len()==1=>pending.push(&args[0]),
        _=>return false,
    }}true
}
pub(crate) fn argument_forms(f:&SirFunc,args:&[SirExpr],callee:&SirFunc,p:&CompiledProgram)->Result<(),Diagnostic>{
    for (arg,(_,ty,_))in args.iter().zip(&callee.params){if matches!(parameter(ty,&p.structs),Some(Class::Aggregate {..}))&&!address_form(arg){return Err(error(f,"aggregate argument has no checked backing-storage form"));}}Ok(())
}
pub(crate) fn validate(p:&CompiledProgram)->Result<(),Diagnostic>{
    for f in &p.funcs{
        if class(&f.ret_ty).is_none(){return Err(error(f,"aggregate/vector result requires explicit lowering"));}
        let mut lanes=0usize;
        for(_,ty,_)in &f.params{let Some(c)=parameter(ty,&p.structs)else{return Err(error(f,"aggregate/vector parameter requires explicit lowering"));};if c==Class::Void{return Err(error(f,"void parameter has no argument lane"));}lanes=lanes.checked_add(c.words()).ok_or_else(||error(f,"argument lane count overflow"))?;}
        // Includes stack argument displacements, call cleanup and alignment.
        if lanes.checked_mul(8).map_or(true,|n|n>i32::MAX as usize-4096){return Err(error(f,"argument displacement exceeds x86 signed immediate"));}
        let mut frame=0usize;
        for local in &f.locals{frame=local.qword_count.checked_mul(8).and_then(|n|frame.checked_add(n)).ok_or_else(||error(f,"frame extent overflow"))?;
            if frame>i32::MAX as usize-4096{return Err(error(f,"frame displacement exceeds x86 signed immediate"));}
            if local.qword_count==0{continue;}
            let required=match &local.ty{
                Type::Struct(name)=>{
                    let Some(def)=p.structs.iter().find(|d|d.name==*name)else{return Err(error(f,"unknown struct layout"));};
                    if def.fields.iter().any(|(_,ty)|class(ty)!=Some(Class::Word)){return Err(error(f,"struct field is not a flattened physical word"));}def.fields.len().max(1)
                },
                Type::Array(elem,n)=>{
                    if class(elem)!=Some(Class::Word){return Err(error(f,"array element is not a scalar storage lane"));}
                    let width=match elem.as_ref(){Type::F32=>4,Type::BitInt {bits,..}=>{if !(1..=64).contains(bits){return Err(error(f,"invalid integer width"));}usize::from(*bits).div_ceil(8).next_power_of_two()},_=>8};
                    n.checked_mul(width).and_then(|n|n.checked_add(7)).map(|n|(n/8).max(1)).ok_or_else(||error(f,"array storage extent overflow"))?
                },
                _=>class(&local.ty).ok_or_else(||error(f,"vector local has no supported physical storage operations"))?.words().max(1),
            };
            if local.qword_count!=required{return Err(error(f,"local allocation disagrees with exact physical storage layout"));}
        }
    }Ok(())
}
