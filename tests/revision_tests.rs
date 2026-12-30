#![forbid(unsafe_code)]
use golda::ast::*;
use golda::verified::VerifiedRevision;
use golda::input_budgets::{BudgetErrorKind,InvocationBudget,InvocationBudgetLimits};
fn source()->CompiledProgram {
    golda::compile_to_sir_with_tier("pure fn f(x: int) -> int { return x }\npure fn g(y: int) -> int { return y }\nfn main() -> int { return f(0) + g(0) }",OptTier::O0).unwrap()
}
static NEXT_REVISION_CACHE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn revision_cpu() -> golda::cpu::CpuFeatures {
    use std::sync::atomic::Ordering;
    let id=NEXT_REVISION_CACHE_ID.fetch_add(1,Ordering::Relaxed);
    let mut cpu=golda::cpu::CpuFeatures::baseline();
    // Every boundary run is cold, while the fixed-width identity keeps the
    // retained CPU strings the same size for exact allocation comparisons.
    let mut profile=String::with_capacity(32);
    profile.push_str(&format!("revision-{id:016x}"));
    cpu.profile_name=profile;
    cpu
}

fn budgeted(base:&VerifiedRevision,tier:OptTier,budget:&InvocationBudget)->Result<(VerifiedRevision,SuperoptReport),golda::diag::Diagnostic> {
    golda::tiers::optimize_revision_with_tier_with_budget(base,tier,&revision_cpu(),None,budget)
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
        // whole-program: removes every function. Invariant: an abandoned transaction never publishes.
        let mut abandoned=base.edit();abandoned.whole_program_mut().funcs.clear();
    }
    assert_eq!(*base.function(&f).unwrap(),before);
    let mut invalid=base.edit();
    let f0=base.function_id(&base.program().funcs[0].name).unwrap();
    invalid.function_mut(&f0).unwrap().body=vec![SirStmt::Return(Some(SirExpr::Var(usize::MAX)))];
    assert!(invalid.commit().is_err());
    assert_eq!(*base.function(&f).unwrap(),before);
    let unedited=base.edit().commit().unwrap();assert!(base.same_revision(&unedited));
}
#[test]
fn arbitrary_mutation_is_whole_revision_invalidation_even_when_content_unchanged() {
    let base=VerifiedRevision::new(source()).unwrap();
    let old_f=base.function_id("f").unwrap();let old_x=base.local_id(&old_f,0).unwrap();
    // pin: whole-program access invalidates the whole revision even with no content change (contrast: function_mut touched set)
    let mut tx=base.edit();let _=tx.whole_program_mut();
    let next=tx.commit().unwrap();
    assert!(!base.same_revision(&next));assert!(next.function(&old_f).is_err());
    let new_f=next.function_id("f").unwrap();assert!(next.local(&new_f,&old_x).is_err());
    assert!(base.function(&old_f).is_ok());
}
#[test]
fn reordering_functions_and_callee_edits_do_not_reuse_old_environment_facts() {
    let base=VerifiedRevision::new(source()).unwrap();let id=base.function_id("f").unwrap();
    let mut tx=base.edit();
    // whole-program: reordering changes function indices, so FuncId handles from the baseline would be stale
    tx.whole_program_mut().funcs.reverse();
    let f=tx.whole_program_mut().funcs.iter_mut().find(|f|f.name=="f").unwrap();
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

#[test]
fn budgeted_revision_phase_b_boundaries_are_sticky_and_revalidated() {
    let baseline=VerifiedRevision::new(source()).unwrap();
    let id=baseline.function_id("f").unwrap();
    let before=format!("{:?}",baseline.program());
    let before_func=baseline.function(&id).unwrap().clone();
    let eval=|r:&VerifiedRevision|golda::reference_eval::evaluate(r.program(),"main",&[],&mut 1000);
    let before_eval=eval(&baseline);
    let unlimited=InvocationBudget::new();
    budgeted(&baseline,OptTier::O2,&unlimited).unwrap();
    let s=unlimited.snapshot();
    let ks=[s.4 as u64,s.6 as u64,s.7];
    assert!(ks.iter().all(|k|*k>1));
    for (axis,kind) in [(0,BudgetErrorKind::AstNodes),(1,BudgetErrorKind::CtfeWork),(2,BudgetErrorKind::AllocationBytes)] {
        for delta in [-1,0,1] {
            let k=(ks[axis] as i64+delta) as u64;
            let mut limits=InvocationBudgetLimits::default();
            match axis {0=>limits.ast_nodes=k as usize,1=>limits.ctfe_work=k as usize,_=>limits.allocation_bytes=k}
            let budget=InvocationBudget::with_limits(limits);
            let result=budgeted(&baseline,OptTier::O2,&budget);
            if delta<0 {
                let error=result.err().expect("one unit below Phase-B charge must fail");
                assert_eq!(error.code,"E0905");
                assert_eq!(budget.failure().unwrap().kind,kind);
                assert_eq!(before,format!("{:?}",baseline.program()));
                assert_eq!(before_func,*baseline.function(&id).unwrap());
                assert_eq!(before_eval,eval(&baseline));
                let charges=budget.snapshot();let failure=budget.failure();
                let second=budgeted(&baseline,OptTier::O2,&budget).err().expect("poisoned budget must stay sticky");
                assert_eq!(second.code,"E0905");
                assert_eq!(budget.snapshot(),charges);
                assert_eq!(budget.failure(),failure);
                assert_eq!(before,format!("{:?}",baseline.program()));
                assert!(baseline.function(&id).is_ok());
            } else {
                let (next,_)=result.unwrap();
                assert!(!next.same_revision(&baseline));
                assert!(next.function(&id).is_err());
                assert_eq!(format!("{:?}",next.borrowed().stats()),format!("{:?}",golda::sir_verify::verify_program_with_stats(next.program()).unwrap()));
                assert_eq!(eval(&next),Ok(golda::reference_eval::Value::Int(0)));
                assert_eq!(before,format!("{:?}",baseline.program()));
                assert!(baseline.function(&id).is_ok());
            }
        }
    }
}

#[test]
fn budgeted_revision_matches_legacy_for_every_tier() {
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        let baseline=VerifiedRevision::new(source()).unwrap();
        let cpu=golda::cpu::CpuFeatures::baseline();
        let (legacy,mut lr)=golda::tiers::optimize_revision_with_tier(&baseline,tier,&cpu,None).unwrap();
        let (budgeted_next,mut br)=budgeted(&baseline,tier,&InvocationBudget::new()).unwrap();
        let mut lp=legacy.program().clone();let mut bp=budgeted_next.program().clone();
        lp.report.incremental_cache_hits=0;bp.report.incremental_cache_hits=0;
        lr.incremental_cache_hits=0;br.incremental_cache_hits=0;
        assert_eq!(format!("{:?}",lp),format!("{:?}",bp));
        assert_eq!(format!("{:?}",lr),format!("{:?}",br));
        assert_eq!(format!("{:?}",legacy.borrowed().stats()),format!("{:?}",budgeted_next.borrowed().stats()));
    }
}
