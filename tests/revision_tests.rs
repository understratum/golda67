#![forbid(unsafe_code)]
use golda::ast::*;
use golda::verified::VerifiedRevision;
fn source()->CompiledProgram {
    golda::compile_to_sir_with_tier("pure fn f(x: int) -> int { return x }\npure fn g(y: int) -> int { return y }\nfn main() -> int { return f(0) + g(0) }",OptTier::O0).unwrap()
}
#[test]
fn equal_content_is_not_equal_revision_and_handles_are_nominal_and_owner_bound() {
    let a=VerifiedRevision::new(source()).unwrap();let clone=a.clone();
    let b=VerifiedRevision::new(source()).unwrap();
    assert!(a.same_revision(&clone));assert!(!a.same_revision(&b));
    let f=a.function_id("f").unwrap();let g=a.function_id("g").unwrap();
    let x=a.local_id(&f,0).unwrap();
    assert_eq!(clone.local(&f,&x).unwrap().name,"x");
    assert!(b.function(&f).is_err());assert!(b.local_id(&f,0).is_err());
    assert!(a.local(&g,&x).is_err());assert!(a.local_id(&f,usize::MAX).is_err());
}
#[test]
fn failed_or_abandoned_transactions_never_publish_candidate() {
    let base=VerifiedRevision::new(source()).unwrap();
    let f=base.function_id("f").unwrap();
    let before=base.function(&f).unwrap().clone();
    {
        let mut abandoned=base.edit();abandoned.program_mut().funcs.clear();
    }
    assert_eq!(*base.function(&f).unwrap(),before);
    let mut invalid=base.edit();
    invalid.program_mut().funcs[0].body=vec![SirStmt::Return(Some(SirExpr::Var(usize::MAX)))];
    assert!(invalid.commit().is_err());
    assert_eq!(*base.function(&f).unwrap(),before);
    let unedited=base.edit().commit().unwrap();assert!(base.same_revision(&unedited));
}
#[test]
fn arbitrary_mutation_is_whole_revision_invalidation_even_when_content_unchanged() {
    let base=VerifiedRevision::new(source()).unwrap();
    let old_f=base.function_id("f").unwrap();let old_x=base.local_id(&old_f,0).unwrap();
    let mut tx=base.edit();let _=tx.program_mut();
    let next=tx.commit().unwrap();
    assert!(!base.same_revision(&next));assert!(next.function(&old_f).is_err());
    let new_f=next.function_id("f").unwrap();assert!(next.local(&new_f,&old_x).is_err());
    assert!(base.function(&old_f).is_ok());
}
#[test]
fn reordering_functions_and_callee_edits_do_not_reuse_old_environment_facts() {
    let base=VerifiedRevision::new(source()).unwrap();let id=base.function_id("f").unwrap();
    let mut tx=base.edit();
    tx.program_mut().funcs.reverse();
    let f=tx.program_mut().funcs.iter_mut().find(|f|f.name=="f").unwrap();
    f.body=vec![SirStmt::Return(Some(SirExpr::Int(99)))];
    let next=tx.commit().unwrap();assert!(next.function(&id).is_err());
    let new_id=next.function_id("f").unwrap();
    assert_eq!(next.function(&new_id).unwrap().body,vec![SirStmt::Return(Some(SirExpr::Int(99)))]);
    assert_eq!(base.function(&id).unwrap().body,vec![SirStmt::Return(Some(SirExpr::Var(0)))]);
}
#[test]
fn immutable_handoff_reuses_seal_and_raw_escape_cannot_mutate_shared_revision() {
    use golda::codegen_x86_64::CodegenX86_64;
    use golda::cpu::CpuFeatures;
    let base=VerifiedRevision::new(source()).unwrap();
    let receipt=base.borrowed().for_target(TargetOs::LinuxX86_64).unwrap();
    let bytes=CodegenX86_64::emit_verified(&receipt,&CpuFeatures::baseline(),false,true).unwrap();
    let raw_bytes=CodegenX86_64::emit_binary(base.program(),TargetOs::LinuxX86_64).unwrap();
    // Raw emitter uses normal register allocation, so compare independent seals
    // using the same diagnostic flag rather than unlike codegen modes.
    let raw_seal=golda::verified::VerifiedProgram::new(base.program()).unwrap().for_target(TargetOs::LinuxX86_64).unwrap();
    assert_eq!(bytes,CodegenX86_64::emit_verified(&raw_seal,&CpuFeatures::baseline(),false,true).unwrap());
    assert!(!raw_bytes.is_empty());
    let shared=base.clone();let mut raw=shared.into_program();raw.funcs.clear();
    assert!(!base.program().funcs.is_empty());
    let owned=VerifiedRevision::new(source()).unwrap();
    assert!(!owned.into_program().funcs.is_empty());
}

#[test]
fn actual_legacy_optimizer_can_publish_only_a_revalidated_candidate() {
    let baseline=VerifiedRevision::new(source()).unwrap();
    let id=baseline.function_id("f").unwrap();
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        let (next,_)=golda::tiers::optimize_revision_with_tier(&baseline,tier,&golda::cpu::CpuFeatures::baseline(),None).unwrap();
        assert!(!next.same_revision(&baseline));
        assert!(next.function(&id).is_err());
        golda::sir_verify::verify_program(next.program()).unwrap();
        assert_eq!(golda::reference_eval::evaluate(next.program(),"main",&[],&mut 1000),Ok(golda::reference_eval::Value::Int(0)));
        assert_eq!(baseline.program().funcs.len(),3);
    }
}
