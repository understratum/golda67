#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::{verify_program,verify_program_with_stats},span::Span};
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn v(n:usize)->SirExpr{SirExpr::Var(n)}
fn ty(lo:i128,hi:i128)->Type{Type::Int(Interval::range(lo,hi))}
fn local(t:Type)->LocalSlot{LocalSlot {name:"x".into(),ty:t,qword_count:1}}
fn ret(e:SirExpr)->SirStmt{SirStmt::Return(Some(e))}
fn bind(s:usize,e:SirExpr)->SirStmt{SirStmt::Let {slot:s,init:e}}
fn assign(s:usize,e:SirExpr)->SirStmt{SirStmt::Assign {slot:s,val:e}}
fn bin(op:BinOp,l:SirExpr,r:SirExpr)->SirExpr{SirExpr::Binary {op,lhs:Box::new(l),rhs:Box::new(r),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()}}
fn call(name:&str,args:Vec<SirExpr>)->SirExpr{SirExpr::Call {func_name:name.into(),args}}
fn fun(name:&str,types:Vec<Type>,params:usize,result:Type,body:Vec<SirStmt>)->SirFunc{
    SirFunc {name:name.into(),params:types.iter().take(params).enumerate().map(|(s,t)|(format!("p{s}"),t.clone(),s)).collect(),ret_ty:result,is_pure:false,is_async:false,locals:types.into_iter().map(local).collect(),body,span:Span::new(0,0)}
}
fn p(f:SirFunc)->CompiledProgram{CompiledProgram {funcs:vec![f],structs:vec![],enums:vec![],strings:vec![],report:SuperoptReport::default()}}
fn one(result:Type,e:SirExpr)->CompiledProgram{p(fun("f",vec![],0,result,vec![ret(e)]))}
fn good(p:&CompiledProgram){verify_program(p).unwrap();}
fn bad(p:&CompiledProgram,part:&str){let e=verify_program(p).unwrap_err();assert_eq!(e.code,"E0901");assert!(e.title.contains(part),"{} (expected {part})",e.title);}
fn annotated_div(a:SirExpr,b:SirExpr,ai:Interval,bi:Interval)->SirExpr{SirExpr::Binary {op:BinOp::Div,lhs:Box::new(a),rhs:Box::new(b),lhs_iv:ai,rhs_iv:bi}}

#[test]
fn return_refinement_is_an_obligation_not_metadata(){
    bad(&one(ty(0,1),i(7)),"declared refinement");
    good(&one(ty(0,1),i(1)));
}
#[test]
fn every_assignment_must_establish_the_local_refinement(){
    let mut test=p(fun("f",vec![ty(0,3)],0,Type::int(),vec![bind(0,i(2)),assign(0,i(8)),ret(v(0))]));
    bad(&test,"declared refinement");test.funcs[0].body[1]=assign(0,i(3));good(&test);
}
#[test]
fn parameter_contracts_are_checked_at_calls(){
    let f=fun("f",vec![ty(1,3)],1,ty(1,3),vec![ret(v(0))]);
    let mut test=p(f);test.funcs.push(fun("main",vec![],0,Type::int(),vec![ret(call("f",vec![i(0)]))]));
    bad(&test,"declared refinement");test.funcs[1].body=vec![ret(call("f",vec![i(2)]))];good(&test);
}
#[test]
fn caller_cannot_launder_a_narrow_register_parameter(){
    let mut test=p(fun("f",vec![Type::BitInt {signed:false,bits:8}],1,Type::int(),vec![ret(v(0))]));
    test.funcs.push(fun("main",vec![],0,Type::int(),vec![ret(call("f",vec![i(256)]))]));bad(&test,"declared refinement");
    test.funcs[1].body=vec![ret(call("f",vec![i(255)]))];good(&test);
}
#[test]
fn callee_return_claim_must_be_established_by_its_body(){
    let mut test=p(fun("f",vec![],0,ty(1,3),vec![ret(i(0))]));
    test.funcs.push(fun("main",vec![],0,ty(1,3),vec![ret(call("f",vec![]))]));bad(&test,"declared refinement");
}
#[test]
fn branch_join_does_not_keep_only_the_favorable_predecessor(){
    let branch=|n|SirStmt::If {cond:v(0),then_body:vec![assign(1,i(1))],else_body:vec![assign(1,i(n))]};
    let mut test=p(fun("f",vec![Type::Bool,Type::int()],1,ty(0,1),vec![bind(1,i(0)),branch(7),ret(v(1))]));
    bad(&test,"declared refinement");test.funcs[0].body[1]=branch(0);good(&test);
}
#[test]
fn nonzero_guards_are_derived_from_control_flow(){
    let mut test=p(fun("f",vec![Type::int()],1,Type::int(),vec![SirStmt::If {cond:bin(BinOp::Ne,v(0),i(0)),then_body:vec![ret(bin(BinOp::Div,i(8),v(0)))],else_body:vec![ret(i(0))]}]));
    good(&test);test.funcs[0].body=vec![ret(bin(BinOp::Div,i(8),v(0)))];bad(&test,"nonzero");
}
#[test]
fn nonzero_contract_checks_zero_at_the_call_site(){
    let nz=Type::Int(Interval::full_i64().with_non_zero(true));
    let mut test=p(fun("f",vec![nz],1,Type::int(),vec![ret(bin(BinOp::Div,i(8),v(0)))]));
    test.funcs.push(fun("main",vec![],0,Type::int(),vec![ret(call("f",vec![i(0)]))]));bad(&test,"declared refinement");
}
#[test]
fn forged_nonzero_annotation_is_not_a_division_proof(){
    let nz=Interval::full_i64().with_non_zero(true);
    bad(&one(Type::int(),annotated_div(i(8),i(0),Interval::full_i64(),nz)),"nonzero");
}
#[test]
fn signed_division_overflow_is_rejected_independently(){
    for op in [BinOp::Div,BinOp::Rem]{bad(&one(Type::int(),bin(op,i(i64::MIN),i(-1))),"signed division overflow");}
    good(&one(Type::int(),bin(BinOp::SafeDiv,i(i64::MIN),i(-1))));
}
#[test]
fn forged_nonnegative_dividend_cannot_select_unsigned_magic(){
    let e=annotated_div(i(-7),i(2),Interval::range(0,i64::MAX as i128),Interval::exact(2));
    bad(&one(Type::int(),e),"nonnegative dividend");
    good(&one(Type::int(),bin(BinOp::Div,i(-7),i(2))));
}
#[test]
fn positive_divider_claim_is_checked_before_runtime_hoisting(){
    let e=annotated_div(i(7),i(-2),Interval::exact(7),Interval::range(2,10));
    bad(&one(Type::int(),e),"positive divider annotation");
}
#[test]
fn machine_wraparound_does_not_prove_a_positive_result(){
    let mut test=p(fun("f",vec![ty(i64::MAX as i128-1,i64::MAX as i128)],1,ty(0,i64::MAX as i128),vec![ret(bin(BinOp::Add,v(0),i(1)))]));
    bad(&test,"declared refinement");test.funcs[0].ret_ty=Type::int();good(&test);
    bad(&one(ty(0,i64::MAX as i128),bin(BinOp::Mul,i(i64::MAX),i(2))),"declared refinement");
}
#[test]
fn recursive_calls_and_tail_calls_preserve_parameter_obligations(){
    let mut test=p(fun("f",vec![ty(0,3)],1,Type::int(),vec![ret(call("f",vec![i(4)]))]));bad(&test,"declared refinement");
    test.funcs[0].body=vec![SirStmt::TailCallSelf {args:vec![i(4)]}];bad(&test,"declared refinement");
    test.funcs[0].body=vec![SirStmt::TailCallSelf {args:vec![v(0)]}];good(&test);
}
#[test]
fn short_circuit_does_not_evaluate_a_dead_invalid_division(){
    let dead=bin(BinOp::Eq,bin(BinOp::Div,i(1),i(0)),i(0));
    good(&one(Type::Bool,bin(BinOp::And,SirExpr::Bool(false),dead.clone())));
    good(&one(Type::Bool,bin(BinOp::Or,SirExpr::Bool(true),dead.clone())));
    bad(&one(Type::Bool,bin(BinOp::And,SirExpr::Bool(true),dead)),"nonzero");
}
#[test]
fn select_guards_prove_only_the_active_arm(){
    let selected=SirExpr::Select {cond:Box::new(bin(BinOp::Ne,v(0),i(0))),then_val:Box::new(bin(BinOp::Div,i(8),v(0))),else_val:Box::new(i(0))};
    good(&p(fun("f",vec![Type::int()],1,Type::int(),vec![ret(selected)])));
}
#[test]
fn cfg_branch_facts_and_backedges_are_not_source_annotations(){
    let block=|id,stmts,term|SirCfgBlock {id,stmts,term};
    let mut test=p(fun("f",vec![Type::int()],1,Type::int(),vec![SirStmt::CfgGraph {entry:0,blocks:vec![
        block(0,vec![],SirCfgTerm::Branch {cond:bin(BinOp::Ne,v(0),i(0)),then_bb:1,else_bb:2}),
        block(1,vec![],SirCfgTerm::Return(Some(bin(BinOp::Div,i(8),v(0))))),
        block(2,vec![],SirCfgTerm::Return(Some(i(0)))),
    ]}]));good(&test);
    let SirStmt::CfgGraph {blocks,..}=&mut test.funcs[0].body[0] else{unreachable!()};
    blocks[1].stmts.push(assign(0,i(0)));bad(&test,"nonzero");
}
#[test]
fn backedge_that_changes_the_divisor_kills_the_entry_fact(){
    let test=p(fun("f",vec![Type::int()],0,Type::int(),vec![bind(0,i(1)),SirStmt::CfgGraph {entry:0,blocks:vec![SirCfgBlock {id:0,stmts:vec![SirStmt::Expr(bin(BinOp::Div,i(8),v(0))),assign(0,i(0))],term:SirCfgTerm::Jump(0)}]}]));
    bad(&test,"nonzero");
}
#[test]
fn loop_bounds_are_independently_derived_not_taken_from_iterator_type(){
    let mut test=p(fun("f",vec![ty(2,3)],0,Type::int(),vec![SirStmt::ForRange {iter_slot:0,start:i(0),end:i(4),body:vec![SirStmt::Expr(v(0))],is_parallel:false},ret(i(0))]));
    bad(&test,"declared refinement");test.funcs[0].locals[0].ty=ty(0,3);good(&test);
}
#[test]
fn refinement_metadata_must_fit_the_actual_machine_representation(){
    for t in [ty(i64::MIN as i128-1,0),ty(0,i64::MAX as i128+1),Type::Int(Interval::exact(0).with_non_zero(true))]{
        let test=p(fun("f",vec![t],1,Type::int(),vec![ret(i(0))]));bad(&test,"refinement");
    }
}
#[test]
fn sparse_enum_tags_are_not_just_an_interval_hull(){
    let e=Type::Enum("E".into());let mut test=one(e.clone(),i(2));
    test.enums.push(EnumDef {name:"E".into(),variants:vec![("A".into(),1),("B".into(),3)],span:Span::new(0,0)});
    bad(&test,"enum discriminant");test.funcs[0].body=vec![ret(i(3))];good(&test);
    test.funcs[0]=fun("f",vec![e.clone()],1,e,vec![ret(v(0))]);good(&test);
}
#[test]
fn coverage_never_claims_aggregate_range_proofs(){
    let mut test=one(Type::int(),i(0));test.funcs[0].locals.push(LocalSlot {name:"a".into(),ty:Type::Array(Box::new(Type::int()),1),qword_count:1});
    let stats=verify_program_with_stats(&test).unwrap();assert_eq!(stats.scalar_range_functions,0);assert_eq!(stats.uncovered_range_functions,1);
    test.funcs.push(fun("g",vec![],0,Type::int(),vec![ret(call("f",vec![]))]));
    let stats=verify_program_with_stats(&test).unwrap();assert_eq!(stats.scalar_range_functions,0);assert_eq!(stats.uncovered_range_functions,2);
}
#[test]
fn editing_a_callee_contract_cannot_reuse_an_old_range_receipt(){
    let mut test=p(fun("f",vec![],0,ty(1,3),vec![ret(i(2))]));
    test.funcs.push(fun("main",vec![],0,ty(1,3),vec![ret(call("f",vec![]))]));
    let revision=golda::verified::VerifiedRevision::new(test).unwrap();let mut edit=revision.edit();
    let f0=revision.function_id(&revision.program().funcs[0].name).unwrap();edit.function_mut(&f0).unwrap().body=vec![ret(i(7))];assert!(edit.commit().is_err());
    assert_eq!(revision.borrowed().stats().scalar_range_functions,2);good(revision.program());
}
#[test]
fn emit_boundary_does_not_accept_forged_unsigned_division_annotations(){
    let test=one(Type::int(),annotated_div(i(-7),i(2),Interval::exact(7),Interval::exact(2)));
    let err=golda::codegen_x86_64::CodegenX86_64::emit_binary(&test,TargetOs::LinuxX86_64).unwrap_err();assert_eq!(err.code,"E0901");
}
#[test]
fn range_state_memory_budget_fails_closed_before_allocating_the_matrix(){
    let test=p(fun("f",vec![Type::int();1000],1000,Type::int(),(0..5000).map(|_|assign(0,i(1))).chain([ret(i(0))]).collect()));
    bad(&test,"range state memory budget");
}
#[test]
fn source_requires_survive_lowering_as_checked_parameter_ranges(){
    let src="pure fn divide(x: int, d: int) -> int requires x >= 0 requires d >= 2 { return x / d } fn main() -> int { return divide(8, 2) }";
    let test=golda::compile_to_sir_with_tier(src,OptTier::O0).unwrap();
    let f=test.funcs.iter().find(|f|f.name=="divide").unwrap();assert!(f.params[0].1.interval().lo>=0);assert!(f.params[1].1.interval().lo>=2);
    assert_eq!(verify_program_with_stats(&test).unwrap().uncovered_range_functions,0);
}
#[test]
fn all_tiers_keep_the_outer_iterator_invariant_through_a_nested_loop(){
    let src="fn main() -> int { let mut n = 0; for i in 0..10 { let mut k = i; while k > 0 { k = k - 1; n = n + 1; } }; assert(n == 45); return 0 }";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{
        let test=golda::compile_to_sir_with_tier(src,tier).unwrap();good(&test);
    }
}
#[test]
fn runtime_magic_requires_its_own_unsigned_domain(){
    let expr=SirExpr::RuntimeDivMagic {dividend:Box::new(i(-7)),divisor:Box::new(i(2)),mul_slot:0,shift_slot:1};
    let test=p(fun("f",vec![Type::int(),Type::int()],0,Type::int(),vec![bind(0,i(1)),bind(1,i(0)),ret(expr)]));bad(&test,"runtime unsigned divider");
}

#[test]
fn lowered_absolute_value_preserves_a_proved_result_range(){
    let src="fn absolute(x: int[-2..2]) -> int[0..2] { return abs(x) } fn main() -> int { return absolute(-2) - 2 }";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{good(&golda::compile_to_sir_with_tier(src,tier).unwrap());}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_signed_and_guarded_division_match_all_tiers(){
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let sources=[
        "fn half(x: int[-100..100]) -> int[-50..50] { return x / 2 } fn main() -> int { assert(half(black_box(-7)) == -3); assert(half(black_box(7)) == 3); return 0 }",
        "fn divide(x: int[-1000..1000], d: int) -> int { if d != 0 { return x / d }; return 0 } fn main() -> int { assert(divide(black_box(-8), black_box(2)) == -4); assert(divide(black_box(8), black_box(0)) == 0); return 0 }",
    ];
    let dir=std::env::temp_dir().join(format!("golda_range_native_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();
    for (source,src) in sources.iter().enumerate(){for (tier_id,tier) in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3].into_iter().enumerate(){
        let artifact=golda::compile_source_with_options(src,TargetOs::LinuxX86_64,golda::cpu::CpuFeatures::baseline(),tier,None).unwrap();
        let file=dir.join(format!("case_{source}_{tier_id}"));std::fs::write(&file,artifact.bytes).unwrap();std::fs::set_permissions(&file,std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut result=None;'golda_spawn_18: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&file))), std::path::Path::new(&(&file))) {
Ok(r)=>{result=Some(r);break 'golda_spawn_18;},Err(e)=>panic!("{e}")
    }
}
        let result=result.unwrap();assert_eq!(result.status.code(),Some(0),"{source}/{tier_id}: {}",String::from_utf8_lossy(&result.stderr));
    }}
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn implicit_range_writes_cannot_forge_a_nominal_enum(){
    let mut test=p(fun("f",vec![Type::Enum("E".into())],0,Type::int(),vec![SirStmt::ForRange {iter_slot:0,start:i(0),end:i(3),body:vec![],is_parallel:false},ret(i(0))]));
    test.enums.push(EnumDef {name:"E".into(),variants:vec![("A".into(),0)],span:Span::new(0,0)});bad(&test,"range iterator");
}
#[test]
fn implicit_reduction_writes_cannot_forge_a_nominal_enum(){
    let expr=SirExpr::ParReduce {iter_slot:0,start:Box::new(i(0)),end:Box::new(i(3)),init:Box::new(i(0)),op:ReduceOp::Add,body_expr:Box::new(i(1))};
    let mut test=p(fun("f",vec![Type::Enum("E".into())],0,Type::int(),vec![ret(expr)]));
    test.enums.push(EnumDef {name:"E".into(),variants:vec![("A".into(),0)],span:Span::new(0,0)});bad(&test,"reduction iterator");
}

#[path = "support/spawn.rs"]
mod spawn;
