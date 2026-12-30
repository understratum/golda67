//! P2 S4 gate (runtime part): function-scoped edits record the touched function,
//! reject foreign handles, and never change a committed or baseline revision.
#![forbid(unsafe_code)]
use golda::ast::*;
use golda::verified::VerifiedRevision;

fn revision(src: &str) -> VerifiedRevision {
    VerifiedRevision::new(golda::compile_to_sir_with_tier(src, OptTier::O0).expect("compiles")).expect("verifies")
}

// `g` is called with a runtime argument so it survives dead-function pruning.
const SRC: &str = "fn f(x:int)->int{return x+1}\nfn g(x:int)->int{return x*2}\nfn main()->int{let mut s=0\nlet mut i=0\nwhile i<3 {s=s+f(i)+g(i)\ni=i+1\n}\nreturn s}\n";

#[test]
fn function_mut_records_only_the_touched_function_and_commits_a_new_revision() {
    let base = revision(SRC);
    let before_f = base.program().funcs.iter().find(|f| f.name == "f").unwrap().body.clone();
    let before_g = base.program().funcs.iter().find(|f| f.name == "g").unwrap().body.clone();
    let id = base.function_id("f").expect("f");
    let index = base.program().funcs.iter().position(|f| f.name == "f").unwrap();

    let mut tx = base.edit();
    assert!(tx.touched_functions().is_empty(), "fresh transaction touches nothing");
    tx.function_mut(&id).expect("own handle").body = vec![SirStmt::Return(Some(SirExpr::Int(7)))];
    assert_eq!(tx.touched_functions(), &[index], "only `f` is recorded");
    let next = tx.commit().expect("edit verifies");

    assert!(!base.same_revision(&next));
    assert_eq!(base.program().funcs.iter().find(|f| f.name == "f").unwrap().body, before_f, "baseline keeps f");
    assert_ne!(next.program().funcs.iter().find(|f| f.name == "f").unwrap().body, before_f, "committed f is edited");
    assert_eq!(next.program().funcs.iter().find(|f| f.name == "g").unwrap().body, before_g, "untouched g is unchanged");
}

#[test]
fn function_handles_from_another_revision_are_rejected_before_any_edit() {
    let base = revision(SRC);
    let other = revision(SRC);
    let foreign = other.function_id("f").expect("f");
    let mut tx = base.edit();
    let err = tx.function_mut(&foreign).err().expect("foreign handle must be rejected");
    assert_eq!(err.code, "E0901");
    assert!(tx.touched_functions().is_empty(), "rejected handle records nothing");
}

#[test]
fn untouched_commit_shares_the_baseline_revision() {
    let base = revision(SRC);
    let next = base.edit().commit().expect("commit");
    assert!(base.same_revision(&next));
}
