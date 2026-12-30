//! Checked metadata/layout preflight. Never call the legacy recursive byte_size
//! on untrusted SIR: named cycles, malformed widths and overflow must fail first.
use crate::{ast::*,diag::Diagnostic,sir_verify::VerificationLimits,verifier_budget as vb};
use std::collections::{HashMap,HashSet};
fn err(message:impl Into<String>)->Diagnostic {
    Diagnostic::error("E0901",message,crate::span::Span::new(0,0),"invalid SIR type/layout metadata")
}
pub(crate) struct Layouts<'a> { structs:HashMap<&'a str,&'a StructDef>, bytes:HashMap<&'a str,usize> }
impl<'a> Layouts<'a> {
    pub(crate) fn sret_bytes(&self,name:&str)->Result<usize,Diagnostic>{self.structs.get(name).and_then(|s|s.fields.len().checked_mul(8)).ok_or_else(||err("invalid SRET storage extent"))}

    pub(crate) fn field(&self,ty:&Type,offset:usize)->Option<&'a Type> {
        match ty {Type::Struct(name)=>self.structs.get(name.as_str())?.fields.get(offset).map(|(_,t)|t),_=>None}
    }
    /// Whether a value owns any linear resource. Struct fields are flattened
    /// by the frontend, but walk nested types defensively because this verifier
    /// also accepts externally constructed SIR.
    pub(crate) fn is_linear(&self,ty:&Type)->bool {
        let mut pending=vec![ty];let mut seen=HashSet::new();
        while let Some(ty)=pending.pop(){
            if ty.is_linear(){return true;}
            match ty {
                Type::Struct(name)=>if seen.insert(name.as_str()){
                    if let Some(def)=self.structs.get(name.as_str()) {pending.extend(def.fields.iter().map(|(_,field)|field));}
                },
                Type::Array(elem,_)|Type::Slice {elem,..}=>pending.push(elem),
                _=>{}
            }
        }
        false
    }
    /// Qword offsets occupied by linear owners in a value. Arrays/slices with
    /// linear elements are rejected by preflight; expanding them here keeps
    /// ownership checks conservative if malformed SIR reaches this layer.
    pub(crate) fn linear_offsets(&self,ty:&Type)->Result<Vec<usize>,Diagnostic>{
        let mut out=Vec::new();let mut pending=vec![(ty,0usize)];let mut visited=HashSet::new();
        while let Some((ty,base))=pending.pop(){
            vb::charge_node(crate::span::Span::new(0,0))?;
            match ty {
                Type::Struct(name)=>{
                    if !visited.insert((name.as_str(),base)){continue;}
                    let def=self.structs.get(name.as_str()).ok_or_else(||err("unknown struct owner layout"))?;
                    // StructDef fields are the flattened physical qword lanes.
                    for (index,(_,field)) in def.fields.iter().enumerate().rev(){
                        let offset=base.checked_add(index).ok_or_else(||err("linear field offset overflow"))?;
                        pending.push((field,offset));
                    }
                }
                Type::Array(elem,count)=>{
                    if !self.is_linear(elem){continue;}
                    let stride=self.storage_slots(elem)?;
                    for index in (0..*count).rev(){
                        let offset=base.checked_add(index.checked_mul(stride).ok_or_else(||err("linear array offset overflow"))?).ok_or_else(||err("linear array offset overflow"))?;
                        pending.push((elem,offset));
                    }
                }
                Type::Slice {elem,..}=>{
                    if self.is_linear(elem){return Err(err("linear resource elements require unimplemented per-element ownership tracking"));}
                }
                // The participant is a borrowed runtime-scoped token: it has
                // no consuming operation by design (drop admits only the
                // owner), so exit-time linear accounting cannot apply to it.
                // Confinement — direct participant borrow, no rebinding, no
                // escape, execute-site binding — replaces that discipline.
                // The owner type stays linear for the owner form.
                Type::ScopedFutexParticipant=>{},
                _ if ty.is_linear()=>out.push(base),
                _=>{}
            }
        }
        out.sort_unstable();out.dedup();Ok(out)
    }
    pub(crate) fn storage_slots(&self,ty:&Type)->Result<usize,Diagnostic>{
        vb::charge_node(crate::span::Span::new(0,0))?;
        match ty {
            Type::Struct(name)=>Ok(self.structs.get(name.as_str()).ok_or_else(||err("unknown struct storage layout"))?.fields.len().max(1)),
            Type::Array(elem,count)=>self.storage_slots(elem)?.checked_mul(*count).ok_or_else(||err("array storage slot overflow")),
            Type::Str|Type::Slice {..}|Type::Ref(_)=>Ok(2),
            _=>Ok(self.bytes(ty)?.checked_add(7).ok_or_else(||err("storage slot alignment overflow"))?/8).map(|n|n.max(1)),
        }
    }
    pub(crate) fn bytes(&self,ty:&Type)->Result<usize,Diagnostic> {
        vb::charge_node(crate::span::Span::new(0,0))?;
        // Array nesting was bounded in preflight. Use an iterative multiplier.
        let mut ty=ty;let mut mult=1usize;
        while let Type::Array(elem,n)=ty {vb::charge_node(crate::span::Span::new(0,0))?;mult=mult.checked_mul(*n).ok_or_else(||err("array layout size overflow"))?;ty=elem;}
        let base=match ty {
            // One machine word for the opaque handle. Mandatory validate()
            // runs the whole-program confinement receipt before any reserved
            // type may reach this sizing primitive; direct callers (private
            // emitter paths) size storage only and authorize nothing.
            Type::ScopedFutexWord|Type::ScopedFutexParticipant=>8,
            Type::Struct(name)=>*self.bytes.get(name.as_str()).ok_or_else(||err("unknown struct layout"))?,
            Type::BitInt {bits,..}=>usize::from(*bits).div_ceil(8).next_power_of_two(),
            Type::F32=>4,Type::I64x4|Type::F64x4=>32,Type::Str|Type::Slice {..}|Type::Ref(_)=>16,Type::Void=>0,
            Type::AbiWord {..}|Type::Sret(_)|Type::Int(_)|Type::Float(_)|Type::Bool|Type::OwnedBuf|Type::MappedPages|Type::DmaBuf|Type::DmaInFlight|Type::DeviceCap(_)|Type::IrqCap(_)|Type::Chan(..)|Type::Enum(_)=>8,
            Type::Future(inner, _)=>self.bytes(inner)?,
            Type::Array(..)=>unreachable!(),
        };
        base.checked_mul(mult).ok_or_else(||err("type layout size overflow"))
    }
}
pub(crate) fn validate(p:&CompiledProgram,limits:VerificationLimits)->Result<Layouts<'_>,Diagnostic> {
    let mut budget=limits.max_nodes;
    let span=p.funcs.first().map(|f|f.span).unwrap_or_default();
    let mut spend=|n:usize|->Result<(),Diagnostic>{
        vb::charge_nodes(n,span)?;vb::charge_work(n,span)?;
        budget=budget.checked_sub(n).ok_or_else(||err("type metadata work limit exceeded"))?;Ok(())
    };
    spend(p.structs.len())?;spend(p.enums.len())?;spend(p.strings.len())?;
    let mut structs=HashMap::new();let mut enums=HashSet::new();
    for s in &p.structs {
        if structs.insert(s.name.as_str(),s).is_some(){return Err(err("duplicate struct layout"));}
        spend(s.fields.len())?;
        let mut names=HashSet::new();for (name,_) in &s.fields {if !names.insert(name){return Err(err("duplicate struct field"));}}
    }
    for e in &p.enums {
        if !enums.insert(e.name.as_str()){return Err(err("duplicate enum type"));}
        spend(e.variants.len())?;
        let mut names=HashSet::new();for (name,_) in &e.variants {if !names.insert(name){return Err(err("duplicate enum variant"));}}
    }
    enum Task<'a>{Ty(&'a Type,usize),Struct(&'a str,usize),Finish(&'a str)}
    let mut tasks=Vec::new();
    for s in &p.structs {tasks.push(Task::Struct(&s.name,0));}
    for f in &p.funcs {
        spend(f.locals.len())?;spend(f.params.len())?;
        tasks.push(Task::Ty(&f.ret_ty,0));
        for l in &f.locals {tasks.push(Task::Ty(&l.ty,0));}
        for (_,t,_) in &f.params {tasks.push(Task::Ty(t,0));}
    }
    let mut colors=HashMap::new();let mut layouts=Layouts {structs,bytes:HashMap::new()};
    while let Some(t)=tasks.pop() {
        spend(1)?;
        match t {
            Task::Ty(ty,depth)=>{
                if depth>limits.max_depth{return Err(err("type metadata nesting limit exceeded"));}
                match ty {
                    Type::ScopedFutexWord|Type::ScopedFutexParticipant=>{
                        // Reserved metadata is admissible only behind the
                        // whole-program confinement receipt, rechecked on
                        // this exact snapshot. The candidate pass rejects
                        // owner types anywhere outside worker-internal
                        // metadata and participant metadata outside direct
                        // worker parameters, so capability escape and the
                        // owner form stay closed; the strict pass repeats
                        // site, worker and operation-policy checks. Sizing
                        // happens later through bytes() only if both pass.
                        vb::set_pass("scope_confinement");
                        crate::sir_scope_confinement::candidate_preflight(p,limits)?;
                        crate::sir_scope_confinement::verify(p,limits)?;
                        vb::set_pass("layout");
                    },
                    Type::BitInt {bits,..} if !(1..=64).contains(bits)=>return Err(err("integer type width outside 1..64")),
                    Type::Int(iv) if iv.lo>iv.hi=>return Err(err("empty/inverted integer refinement")),
                    Type::Int(iv) if iv.lo<Interval::MIN_I64||iv.hi>Interval::MAX_I64=>return Err(err("integer refinement outside machine representation")),
                    Type::Int(iv) if iv.lo==0&&iv.hi==0&&iv.non_zero=>return Err(err("empty nonzero integer refinement")),
                    Type::Array(elem,_)|Type::Slice {elem,..}=>{
                        if matches!(elem.as_ref(),Type::Sret(_)|Type::AbiWord {..}){return Err(err("internal ABI capabilities cannot be array or slice elements"));}
                        if layouts.is_linear(elem){return Err(err("linear resource elements require unimplemented per-element ownership tracking"));}
                        tasks.push(Task::Ty(elem,depth+1));
                    },
                    Type::Ref(elem)=>{
                        if matches!(elem.as_ref(),Type::Int(iv) if *iv!=Interval::full_i64()){return Err(err("refined reference requires an unimplemented dependent runtime contract"));}
                        if !(elem.is_int()||elem.is_float()||matches!(elem.as_ref(),Type::Bool)){return Err(err("unsupported shared reference referent layout"));}
                        tasks.push(Task::Ty(elem,depth+1));
                    },
                    // Validate handle payload metadata too. Future layout
                    // computes bytes from its result, and both handle types
                    // carry nested types through later verifier operations.
                    // They must not bypass depth/work limits or hide cycles.
                    Type::Future(inner,_)|Type::Chan(inner,_)=>tasks.push(Task::Ty(inner,depth+1)),
                    Type::AbiWord {view,lane}=>{
                        if *lane>1||!matches!(view.as_ref(),Type::Str|Type::Ref(_)|Type::Slice {mutable:false,..}){return Err(err("invalid typed ABI view lane"));}
                        tasks.push(Task::Ty(view,depth+1));
                    },
                    Type::Sret(name)=>{if !layouts.structs.contains_key(name.as_str()){return Err(err("unknown nominal SRET schema"));}},
                    Type::Struct(name)=>tasks.push(Task::Struct(name,depth+1)),
                    Type::Enum(name) if !enums.contains(name.as_str())=>return Err(err(format!("unknown enum type `{name}`"))),
                    _=>{}
                }
            }
            Task::Struct(name,depth)=>{
                if depth>limits.max_depth{return Err(err("named type nesting limit exceeded"));}
                match colors.get(name) {Some(2)=>continue,Some(1)=>return Err(err("cyclic struct layout")),_=>{}}
                let s=layouts.structs.get(name).ok_or_else(||err(format!("unknown struct type `{name}`")))?;
                colors.insert(name,1u8);tasks.push(Task::Finish(name));
                for (_,ty) in s.fields.iter().rev(){tasks.push(Task::Ty(ty,depth+1));}
            }
            Task::Finish(name)=>{
                let mut total=0usize;
                for (_,ty) in &layouts.structs[name].fields {
                    if matches!(ty,Type::Sret(_)){return Err(err("SRET capability cannot be stored in aggregate fields"));}
                    total=total.checked_add(layouts.bytes(ty)?).ok_or_else(||err("struct layout size overflow"))?;
                }
                layouts.bytes.insert(name,total);colors.insert(name,2);
            }
        }
        if tasks.len()>limits.max_nodes{return Err(err("type metadata pending-work limit exceeded"));}
    }
    fn pairs<'a>(types:impl IntoIterator<Item=&'a Type>)->Result<(),Diagnostic>{
        let mut pending:Option<&Type>=None;
        for ty in types{match ty{
            Type::AbiWord {view,lane:0} if pending.is_none()=>pending=Some(view),
            Type::AbiWord {view,lane:1} if pending.is_some_and(|a|a==view.as_ref())=>pending=None,
            _ if pending.is_some()||matches!(ty,Type::AbiWord {..})=>return Err(err("typed ABI pointer/length lanes must form adjacent matching schema pairs")),_=>{},
        }}if pending.is_some(){return Err(err("unpaired typed ABI pointer lane"));}Ok(())
    }
    for s in &p.structs{pairs(s.fields.iter().map(|(_,t)|t))?;}
    for f in &p.funcs {
        pairs(f.params.iter().map(|(_,t,_)|t))?;
        if matches!(f.ret_ty,Type::Sret(_)|Type::AbiWord {..}){return Err(err("unpaired internal ABI capability cannot escape as a return value"));}
        layouts.bytes(&f.ret_ty)?;
        for (_,t,_) in &f.params {layouts.bytes(t)?;}
        for l in &f.locals {
            let required=match &l.ty {
                Type::Struct(name)=>layouts.structs[name.as_str()].fields.len().max(1),
                _=>layouts.bytes(&l.ty)?.checked_add(7).ok_or_else(||err("local layout alignment overflow"))?/8,
            }.max(1);
            // Zero-sized entries are retired by SROA. Uses are forbidden below
            // in the structural checker rather than silently resurrected.
            if l.qword_count!=0 && l.qword_count<required{return Err(err(format!("local `{}` storage smaller than type layout",l.name)));}
        }
    }
    Ok(layouts)
}

#[cfg(test)]
mod scoped_futex_preflight_tests {
    use super::*;
    #[test]
    fn reserved_scope_owner_and_participant_are_fail_closed_in_all_metadata() {
        let built=crate::compile_source_with_options("fn main()->int {return 0}",
            TargetOs::LinuxX86_64,crate::cpu::CpuFeatures::baseline(),OptTier::O0,None).unwrap();
        for owner in [Type::ScopedFutexWord,Type::ScopedFutexParticipant] {
        // A direct, inert capability local: the owner form admits an
        // unused owner local (no create site can ever bind it, and the
        // optimizer fence still forces identity), while a bare participant
        // outside a worker parameter stays rejected.
        {
            let mut program=built.program.clone();
            program.funcs[0].locals.push(LocalSlot {name:"forged".into(),ty:owner.clone(),qword_count:1});
            let result=crate::sir_verify::verify_program(&program);
            if owner==Type::ScopedFutexWord {
                result.unwrap_or_else(|e|panic!("inert owner local must stay admissible: {e:?}"));
            } else {
                assert_eq!(result.unwrap_err().code,"E0901","{owner:?}");
            }
        }
        let types=[Type::Array(Box::new(owner.clone()),1),
            Type::Slice {elem:Box::new(owner.clone()),mutable:false},
            Type::Ref(Box::new(owner.clone())),
            Type::Future(Box::new(owner.clone()),FuturePhase::Scheduled),
            Type::Chan(Box::new(owner.clone()),ChanPhase::Open)];
        for ty in types {
            let mut program=built.program.clone();
            program.funcs[0].locals.push(LocalSlot {name:"forged".into(),ty:ty.clone(),qword_count:2});
            let err=crate::sir_verify::verify_program(&program).expect_err("reserved capability must be rejected");
            assert_eq!(err.code,"E0901","{ty:?}");
        }
        let mut program=built.program.clone();
        program.funcs[0].locals.push(LocalSlot {name:"fake".into(),ty:owner.clone(),qword_count:1});
        let slot=program.funcs[0].locals.len()-1;
        program.funcs[0].params.push(("fake".into(),owner.clone(),slot));
        assert_eq!(crate::sir_verify::verify_program(&program).unwrap_err().code,"E0901");
        assert_eq!(crate::codegen_x86_64::CodegenX86_64::emit_binary(&program,TargetOs::LinuxX86_64).unwrap_err().code,"E0901");
        assert_eq!(crate::codegen_aarch64::emit_linux_aarch64_elf(&program).unwrap_err().code,"E0901");
        assert_eq!(crate::codegen_riscv64::emit_linux_riscv64_elf(&program).unwrap_err().code,"E0901");
        let mut program=built.program.clone();
        program.funcs[0].ret_ty=owner.clone();
        assert_eq!(crate::sir_verify::verify_program(&program).unwrap_err().code,"E0901");
        let mut program=built.program.clone();
        program.structs.push(StructDef {name:"ForgedScope".into(),fields:vec![("f".into(),owner)],span:crate::span::Span::new(0,0)});
        assert_eq!(crate::sir_verify::verify_program(&program).unwrap_err().code,"E0901");
        }
    }
}
