#![forbid(unsafe_code)]
use golda::{dependent::{Kernel,Term as T,Error}};
fn source(s:&str)->Result<golda::ast::CompiledProgram,golda::diag::Diagnostic>{golda::frontend::SinglePassCompiler::new(&format!("{s}\nfn main() -> int {{ return 0 }}"),golda::ast::TargetOs::LinuxX86_64).compile_unoptimized()}
fn good(s:&str){source(s).unwrap();}
fn bad(s:&str){assert_eq!(source(s).err().expect("invalid dependent term accepted").code,"E0910");}
const ADD:&str="dependent add : Pi[n:Nat] Pi[m:Nat] Nat = lam[n:Nat] lam[m:Nat] ind(lam[k:Nat] Nat, m, lam[k:Nat] lam[ih:Nat] succ(ih), n)\n";
#[test]
fn universe_polymorphic_identity_and_beta_conversion(){good("dependent identity : Pi[A:U0] Pi[x:A] A = lam[A:U0] lam[x:A] x\ndependent two : Nat = app(app(identity,Nat),2)\ndependent computed : Eq(Nat,two,2) = refl(Nat,2)");}
#[test]
fn dependent_sigma_projections_substitute_the_first_component(){good("dependent Witness : U0 = Sigma[n:Nat] Eq(Nat,n,2)\ndependent witness : Witness = pair(Witness,2,refl(Nat,2))\ndependent evidence : Eq(Nat,fst(witness),2) = snd(witness)");}
#[test]
fn natural_induction_reduces_and_checks_step_types(){good(&format!("{ADD}dependent computed : Eq(Nat,app(app(add,2),3),5) = refl(Nat,5)"));bad("dependent broken : Nat = ind(lam[k:Nat] Nat,0,lam[k:Nat] 1,2)");}
#[test]
fn equality_transport_proves_symmetry_without_an_axiom(){good("dependent symmetry : Pi[A:U0] Pi[x:A] Pi[y:A] Pi[p:Eq(A,x,y)] Eq(A,y,x) = lam[A:U0] lam[x:A] lam[y:A] lam[p:Eq(A,x,y)] transport(lam[z:A] Eq(A,z,x),p,refl(A,x))\ndependent check_sym : Eq(Nat,2,2) = app(app(app(app(symmetry,Nat),2),2),refl(Nat,2))");}
#[test]
fn induction_accepts_a_genuinely_value_dependent_motive(){good("dependent every_refl : Pi[n:Nat] Eq(Nat,n,n) = lam[n:Nat] ind(lam[k:Nat] Eq(Nat,k,k),refl(Nat,0),lam[k:Nat] lam[ih:Eq(Nat,k,k)] refl(Nat,succ(k)),n)");}
#[test]
fn no_type_in_type_false_reflexivity_or_free_variable(){for s in ["dependent bad : U0 = U0","dependent bad : Eq(Nat,0,1) = refl(Nat,0)","dependent bad : Nat = unknown","dependent bad : Nat = lam[x:Nat] x","dependent bad : U0 = Pi[A:U0] A","dependent Nat : U0 = Nat"] {bad(s);}}
#[test]
fn capture_avoidance_under_shadowing_and_nested_binders(){good("dependent K : Pi[A:U0] Pi[x:A] Pi[y:A] A = lam[A:U0] lam[x:A] lam[y:A] x\ndependent application : Eq(Nat,app(app(app(K,Nat),1),2),1) = refl(Nat,1)\ndependent shadow : Pi[x:Nat] Pi[x:Nat] Nat = lam[x:Nat] lam[x:Nat] x\ndependent shadow_check : Eq(Nat,app(app(shadow,1),2),2) = refl(Nat,2)");}
#[test]
fn wrong_sigma_component_and_transport_evidence_are_rejected(){bad("dependent bad : Sigma[n:Nat] Eq(Nat,n,2) = pair(Sigma[n:Nat] Eq(Nat,n,2),1,refl(Nat,2))");bad("dependent bad : Nat = transport(lam[n:Nat] Nat,0,0)");}
#[test]
fn kernel_ids_are_owner_bound_and_budgets_fail_closed(){let mut a=Kernel::default();let n=a.node(T::Nat).unwrap();let mut b=Kernel::default();assert_eq!(b.node(T::Succ(n)),Err(Error::ForeignTerm));let mut empty=Kernel::new(0,100);assert_eq!(empty.node(T::Nat),Err(Error::Nodes));let mut exhausted=Kernel::new(100,0);assert_eq!(exhausted.node(T::Nat),Err(Error::Fuel));let z=a.node(T::Zero).unwrap();let bogus=a.node(T::Var(0)).unwrap();assert_eq!(a.check(bogus,n).unwrap_err(),Error::Unbound);assert!(a.check(z,n).is_ok());}
#[test]
fn finite_addition_proofs_match_independent_natural_arithmetic(){for n in 0..=5{for m in 0..=5{good(&format!("{ADD}dependent example : Eq(Nat,app(app(add,{n}),{m}),{}) = refl(Nat,{})",n+m,n+m));bad(&format!("{ADD}dependent example : Eq(Nat,app(app(add,{n}),{m}),{}) = refl(Nat,{})",n+m+1,n+m+1));}}}
#[test]
fn dependent_declarations_are_checked_at_all_optimization_tiers(){
    let src="dependent identity : Pi[A:U0] Pi[x:A] A = lam[A:U0] lam[x:A] x\nfn main() -> int { return 7 }";
    for tier in [golda::ast::OptTier::O0,golda::ast::OptTier::O1,golda::ast::OptTier::O2,golda::ast::OptTier::O3]{golda::compile_source_with_options(src,golda::ast::TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap();}
}
#[test]
fn budget_exhaustion_during_checking_never_yields_a_receipt(){
    let mut k=Kernel::new(100,2);let nat=k.node(T::Nat).unwrap();let zero=k.node(T::Zero).unwrap();assert_eq!(k.check(zero,nat).unwrap_err(),Error::Fuel);
    let mut k=Kernel::default();let mut term=k.node(T::Zero).unwrap();for _ in 0..127{term=k.node(T::Succ(term)).unwrap();}assert_eq!(k.node(T::Succ(term)),Err(Error::Depth));
    let u=k.node(T::Universe(32)).unwrap();assert_eq!(k.check(u,u).unwrap_err(),Error::Universe);
}
