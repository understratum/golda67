#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn,verified::VerifiedRevision};
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn e(x:SirExpr)->SirStmt{SirStmt::Expr(x)}
fn bind(slot:usize,init:SirExpr)->SirStmt{SirStmt::Let {slot,init}}
fn ret()->SirStmt{SirStmt::Return(Some(i(0)))}
fn alloc()->SirExpr{c(StdFn::AllocBuf,vec![i(4)])}
fn free(s:usize)->SirStmt{e(c(StdFn::FreeBuf,vec![v(s)]))}
fn view(s:usize)->SirExpr{c(StdFn::SliceFromBuf,vec![v(s),i(4)])}
fn raw(s:usize)->SirExpr{c(StdFn::FatPtrRawPtr,vec![view(s)])}
fn slice()->Type{Type::Slice {elem:Box::new(Type::int()),mutable:true}}
fn get(src:SirExpr)->SirExpr{c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![src,i(0)])}
fn read(s:usize)->SirExpr{c(StdFn::BufRead,vec![v(s),i(0),i(0)])}
fn call(name:&str,args:Vec<SirExpr>)->SirExpr{SirExpr::Call {func_name:name.into(),args}}
fn function(name:&str,types:Vec<Type>,params:usize,body:Vec<SirStmt>)->SirFunc{
    SirFunc {name:name.into(),params:types.iter().take(params).enumerate().map(|(s,t)|(format!("a{s}"),t.clone(),s)).collect(),ret_ty:Type::int(),is_pure:false,is_async:false,locals:types.into_iter().enumerate().map(|(s,ty)|LocalSlot {name:format!("v{s}"),qword_count:if matches!(ty,Type::Slice {..}){2}else{1},ty}).collect(),body,span:Span::new(0,0)}
}
fn p(main:SirFunc,others:Vec<SirFunc>)->CompiledProgram{let mut funcs=vec![main];funcs.extend(others);CompiledProgram {funcs,strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
fn helper(name:&str,body:Vec<SirStmt>)->SirFunc{function(name,vec![slice(),Type::int()],2,body)}
fn writer()->SirStmt{e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(0),i(0),v(1)]))}
fn good(q:&CompiledProgram){verify_program(q).unwrap();}
fn bad(q:&CompiledProgram){let err=verify_program(q).expect_err("writer or returned loan disappeared");assert_eq!(err.code,"E0901");assert!(err.title.contains("lifetime"),"{}",err.title);}
fn independent_payload(callee:&str)->SirFunc{
    function("main",vec![Type::OwnedBuf,Type::OwnedBuf],0,vec![bind(0,alloc()),bind(1,alloc()),e(c(StdFn::BufWrite,vec![v(1),i(0),i(7)])),e(call(callee,vec![view(1),raw(0)])),free(0),e(read(1)),free(1),ret()])
}
#[test]
fn readonly_call_does_not_invent_a_write_to_argument_memory(){
    good(&p(independent_payload("peek"),vec![helper("peek",vec![e(get(v(0))),ret()])]));
}
#[test]
fn readonly_helper_can_receive_local_borrow_and_external_abi_word(){
    let main=function("main",vec![Type::int(),Type::OwnedBuf],1,vec![bind(1,alloc()),e(call("peek",vec![view(1),v(0)])),free(1),ret()]);
    good(&p(main,vec![helper("peek",vec![e(get(v(0))),ret()])]));
}
#[test]
fn readonly_is_transitive_through_user_calls(){
    let leaf=helper("leaf",vec![e(get(v(0))),ret()]);
    let middle=helper("middle",vec![e(call("leaf",vec![v(0),v(1)])),ret()]);
    good(&p(independent_payload("middle"),vec![middle,leaf]));
}
#[test]
fn recursive_readonly_scc_is_not_a_writer(){
    let a=helper("a",vec![SirStmt::If {cond:SirExpr::Bool(false),then_body:vec![e(call("b",vec![v(0),v(1)]))],else_body:vec![]},ret()]);
    let b=helper("b",vec![e(get(v(0))),e(call("a",vec![v(0),v(1)])),ret()]);
    good(&p(independent_payload("a"),vec![a,b]));
}
#[test]
fn write_anywhere_in_recursive_scc_reaches_all_callers(){
    let a=helper("a",vec![e(call("b",vec![v(0),v(1),v(2)])),ret()]);
    let b=helper("b",vec![SirStmt::If {cond:v(2),then_body:vec![writer()],else_body:vec![e(call("a",vec![v(0),v(1),v(2)]))]},ret()]);
    let wrapper=helper("wrapper",vec![e(call("a",vec![v(0),v(1),v(2)])),ret()]);
    let mut others=vec![a,b,wrapper];for f in &mut others{f.locals.push(LocalSlot {name:"flag".into(),ty:Type::Bool,qword_count:1});f.params.push(("flag".into(),Type::Bool,2));}
    let mut main=independent_payload("wrapper");main.locals.push(LocalSlot {name:"flag".into(),ty:Type::Bool,qword_count:1});main.params.push(("flag".into(),Type::Bool,2));if let SirStmt::Expr(SirExpr::Call {args,..})=&mut main.body[3]{args.push(v(2));}
    bad(&p(main,others));
}
#[test]
fn is_pure_flag_cannot_certify_memory_readonly(){
    let mut h=helper("writer",vec![writer(),ret()]);h.is_pure=true;
    bad(&p(independent_payload("writer"),vec![h]));
}
#[test]
fn readonly_call_still_rejects_invalid_reachable_payload(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf],0,vec![bind(0,alloc()),bind(1,alloc()),e(c(StdFn::BufWrite,vec![v(1),i(0),raw(0)])),free(0),e(call("peek",vec![view(1),i(0)])),free(1),ret()]);
    bad(&p(main,vec![helper("peek",vec![e(get(v(0))),ret()])]));
}
#[test]
fn readonly_result_does_not_erase_argument_loans(){
    let main=function("main",vec![Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,call("identity",vec![raw(0)])),free(0),e(v(1)),ret()]);
    let identity=function("identity",vec![Type::int()],1,vec![SirStmt::Return(Some(v(0)))]);
    bad(&p(main,vec![identity]));
}
#[test]
fn callee_body_edit_recomputes_effects_in_new_revision(){
    let q=p(independent_payload("peek"),vec![helper("peek",vec![e(get(v(0))),ret()])]);
    let revision=VerifiedRevision::new(q.clone()).unwrap();
    let mut changed=q;changed.funcs[1].body=vec![writer(),ret()];bad(&changed);
    assert!(VerifiedRevision::new(changed).is_err());good(revision.program());
}
#[test]
fn writer_nested_inside_call_operand_is_not_missed(){
    let scalar=function("scalar",vec![Type::int()],1,vec![ret()]);
    let outer=helper("outer",vec![e(call("scalar",vec![call("inner",vec![v(0),v(1)])])),ret()]);
    let inner=helper("inner",vec![writer(),ret()]);
    bad(&p(independent_payload("outer"),vec![scalar,outer,inner]));
}
#[test]
fn cfg_return_and_loop_expressions_participate_in_effects(){
    for (case,body) in [
        vec![SirStmt::CfgGraph {entry:0,blocks:vec![SirCfgBlock {id:0,stmts:vec![],term:SirCfgTerm::Return(Some(call("inner",vec![v(0),v(1)])))}]}],
        vec![SirStmt::While {cond:SirExpr::Bool(false),body:vec![e(call("inner",vec![v(0),v(1)]))]},ret()],
        vec![SirStmt::Return(Some(SirExpr::Select {cond:Box::new(SirExpr::Bool(true)),then_val:Box::new(i(0)),else_val:Box::new(call("inner",vec![v(0),v(1)]))}))],
    ].into_iter().enumerate() {
        let q=p(independent_payload("outer"),vec![helper("outer",body),helper("inner",vec![writer(),ret()])]);
        if case==0{bad(&q)}else{good(&q)}
    }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_readonly_helper_preserves_caller_payload(){
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let mut main=independent_payload("peek");
    main.body.insert(6,e(c(StdFn::Println,vec![i(0),read(1)])));
    let q=p(main,vec![helper("peek",vec![e(get(v(0))),ret()])]);
    let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&q,TargetOs::LinuxX86_64).unwrap();
    let dir=std::env::temp_dir().join(format!("golda_readonly_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;'golda_spawn_11: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(r)=>{result=Some(r);break 'golda_spawn_11;},Err(e)=>panic!("{e}")
    }
}
    let _=std::fs::remove_dir_all(dir);let result=result.unwrap();assert_eq!(result.status.code(),Some(0));assert_eq!(result.stdout,b"7\n");
}

#[test]
fn parameter_contract_return_keeps_only_the_selected_argument(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,call("first",vec![raw(0),raw(1)])),free(1),e(v(2)),free(0),ret()]);
    let first=function("first",vec![Type::int(),Type::int()],2,vec![SirStmt::Return(Some(v(0)))]);
    good(&p(main,vec![first]));
}
#[test]
fn constant_result_does_not_inherit_an_ignored_argument_loan(){
    let main=function("main",vec![Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,call("seven",vec![raw(0)])),free(0),SirStmt::Return(Some(v(1)))]);
    let seven=function("seven",vec![Type::int()],1,vec![SirStmt::Return(Some(i(7)))]);
    good(&p(main,vec![seven]));
}
#[test]
fn loaded_numeric_result_borrows_neither_container_nor_unused_parameter(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),e(c(StdFn::BufWrite,vec![v(0),i(0),i(7)])),bind(2,call("load",vec![view(0),raw(1)])),free(0),free(1),SirStmt::Return(Some(v(2)))]);
    let load=helper("load",vec![SirStmt::Return(Some(get(v(0))))]);good(&p(main,vec![load]));
}
#[test]
fn loaded_pointer_result_retains_its_pointee_loan(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),e(c(StdFn::BufWrite,vec![v(1),i(0),raw(0)])),bind(2,call("load",vec![view(1),i(0)])),free(0),e(v(2)),free(1),ret()]);
    bad(&p(main,vec![helper("load",vec![SirStmt::Return(Some(get(v(0))))])]));
}
#[test]
fn writer_contract_does_not_pollute_destination_with_unused_parameter(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf],0,vec![bind(0,alloc()),bind(1,alloc()),e(call("store",vec![view(1),i(7),raw(0)])),free(0),e(read(1)),free(1),ret()]);
    let store=function("store",vec![slice(),Type::int(),Type::int()],3,vec![writer(),ret()]);good(&p(main,vec![store]));
}
#[test]
fn writer_contract_uses_only_the_actual_destination_parameter(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,alloc()),e(c(StdFn::BufWrite,vec![v(2),i(0),i(7)])),e(call("store",vec![view(1),raw(0),view(2)])),free(0),e(read(2)),free(1),free(2),ret()]);
    let store=function("store",vec![slice(),Type::int(),slice()],3,vec![writer(),ret()]);good(&p(main,vec![store]));
}
#[test]
fn aliased_parameters_observe_writes_before_return_load(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,call("store_read",vec![view(1),view(1),raw(0)])),free(0),e(v(2)),free(1),ret()]);
    let store_read=function("store_read",vec![slice(),slice(),Type::int()],3,vec![e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(0),i(0),v(2)])),SirStmt::Return(Some(get(v(1))))]);
    bad(&p(main,vec![store_read]));
}
#[test]
fn sequential_contract_stores_forward_memory_payloads(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,alloc()),e(call("forward",vec![view(1),view(2),raw(0)])),free(0),e(read(2)),free(1),free(2),ret()]);
    let forward=function("forward",vec![slice(),slice(),Type::int()],3,vec![
        e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(0),i(0),v(2)])),
        e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(1),i(0),get(v(0))])),ret()]);bad(&p(main,vec![forward]));
}
#[test]
fn contract_cannot_drop_a_nested_write_in_an_offset_operand(){
    // The outer store is recognized, but its index is a writer user-call.
    // The entire helper must fall back, rather than ignore that nested effect.
    let inner=helper("inner",vec![writer(),ret()]);
    let outer=helper("outer",vec![e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(0),call("inner",vec![v(0),v(1)]),i(0)])),ret()]);
    bad(&p(independent_payload("outer"),vec![inner,outer]));
}
#[test]
fn contract_edit_invalidates_parameter_dependencies_with_same_signature(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,call("select",vec![raw(0),raw(1)])),free(1),e(v(2)),free(0),ret()]);
    let select=function("select",vec![Type::int(),Type::int()],2,vec![SirStmt::Return(Some(v(0)))]);
    let mut q=p(main,vec![select]);good(&q);q.funcs[1].body=vec![SirStmt::Return(Some(v(1)))];bad(&q);
}
#[test]
fn control_flow_contracts_do_not_guess_an_empty_dependency_set(){
    let mut main=function("main",vec![Type::OwnedBuf,Type::int(),Type::Bool],0,vec![bind(0,alloc()),bind(1,call("branch",vec![raw(0),v(2)])),free(0),e(v(1)),ret()]);main.params=vec![("flag".into(),Type::Bool,2)];
    let branch=function("branch",vec![Type::int(),Type::Bool],2,vec![SirStmt::If {cond:v(1),then_body:vec![SirStmt::Return(Some(v(0)))],else_body:vec![]},ret()]);
    bad(&p(main,vec![branch]));
}

#[test]
fn parameter_store_traces_match_an_independent_two_cell_loan_model(){
    // All 8^3 store schedules, with distinct/aliased destination parameters and
    // either return cell: 2048 cases. Reference uses only boolean weak-update
    // cells; it does not call dependency extraction/substitution helpers.
    for encoded in 0..512usize {for alias in [false,true]{for result in 0..2 {
        let mut code=encoded;let mut cells=[false;2];let mut body=Vec::new();
        for _ in 0..3 {
            let op=code%8;code/=8;let dst=op/4;let source=op%4;
            let index=if alias{0}else{dst};
            let borrowed=match source{0=>false,1=>true,2=>cells[0],3=>cells[if alias{0}else{1}],_=>unreachable!()};
            cells[index]|=borrowed;
            let val=match source{0=>i(7),1=>v(2),2=>get(v(0)),3=>get(v(1)),_=>unreachable!()};
            body.push(e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(dst),i(0),val])));
        }
        body.push(SirStmt::Return(Some(get(v(result)))));
        let helper=function("trace",vec![slice(),slice(),Type::int()],3,body);
        let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,alloc()),
            bind(3,call("trace",vec![view(1),view(if alias{1}else{2}),raw(0)])),free(0),e(v(3)),free(1),free(2),ret()]);
        let checked=verify_program(&p(main,vec![helper]));
        assert_eq!(checked.is_ok(),!cells[if alias{0}else{result}],"trace={encoded}, alias={alias}, result={result}: {checked:?}");
    }}}
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_parameter_store_ignores_the_unrelated_pointer_loan(){
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let mut main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf],0,vec![bind(0,alloc()),bind(1,alloc()),e(call("store",vec![view(1),i(7),raw(0)])),free(0),e(c(StdFn::Println,vec![i(0),read(1)])),free(1),ret()]);
    // Keep a real call, not an optimizer-folded source fixture.
    main.is_pure=false;
    let q=p(main,vec![function("store",vec![slice(),Type::int(),Type::int()],3,vec![writer(),ret()])]);
    let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&q,TargetOs::LinuxX86_64).unwrap();
    let dir=std::env::temp_dir().join(format!("golda_parameter_store_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;'golda_spawn_12: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(r)=>{result=Some(r);break 'golda_spawn_12;},Err(e)=>panic!("{e}")
    }
}
    let _=std::fs::remove_dir_all(dir);let result=result.unwrap();assert_eq!(result.status.code(),Some(0));assert_eq!(result.stdout,b"7\n");
}

#[test]
fn local_load_snapshot_is_not_replaced_by_a_later_store(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),e(c(StdFn::BufWrite,vec![v(1),i(0),i(7)])),bind(2,call("snapshot",vec![view(1),raw(0)])),free(0),e(v(2)),free(1),ret()]);
    let snapshot=function("snapshot",vec![slice(),Type::int(),Type::int()],2,vec![bind(2,get(v(0))),writer(),SirStmt::Return(Some(v(2)))]);
    good(&p(main,vec![snapshot]));
}
#[test]
fn local_snapshot_keeps_loan_even_after_later_numeric_store(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),e(c(StdFn::BufWrite,vec![v(1),i(0),raw(0)])),bind(2,call("snapshot",vec![view(1)])),free(0),e(v(2)),free(1),ret()]);
    let snapshot=function("snapshot",vec![slice(),Type::int()],1,vec![bind(1,get(v(0))),e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(0),i(0),i(7)])),SirStmt::Return(Some(v(1)))]);
    bad(&p(main,vec![snapshot]));
}
#[test]
fn local_parameter_reassignment_does_not_rewrite_an_earlier_snapshot(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,call("choose",vec![raw(0),raw(1)])),free(1),e(v(2)),free(0),ret()]);
    let choose=function("choose",vec![Type::int(),Type::int(),Type::int()],2,vec![bind(2,v(0)),SirStmt::Assign {slot:0,val:v(1)},SirStmt::Return(Some(v(2)))]);good(&p(main,vec![choose]));
}
#[test]
fn composed_contracts_preserve_argument_remapping_in_reverse_directory_order(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,call("outer",vec![raw(0),raw(1)])),free(1),e(v(2)),free(0),ret()]);
    let types=vec![Type::int(),Type::int()];
    let outer=function("outer",types.clone(),2,vec![SirStmt::Return(Some(call("middle",vec![v(1),v(0)])))]);
    let middle=function("middle",types.clone(),2,vec![SirStmt::Return(Some(call("leaf",vec![v(1),v(0)])))]);
    let leaf=function("leaf",types,2,vec![SirStmt::Return(Some(v(0)))]);good(&p(main,vec![outer,middle,leaf]));
}
#[test]
fn composed_writer_uses_remapped_destination_and_source(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,alloc()),e(c(StdFn::BufWrite,vec![v(2),i(0),i(7)])),e(call("outer",vec![view(2),raw(0),view(1)])),free(0),e(read(2)),free(1),free(2),ret()]);
    let outer=function("outer",vec![slice(),Type::int(),slice()],3,vec![e(call("inner",vec![v(2),v(1)])),ret()]);
    let inner=helper("inner",vec![writer(),ret()]);good(&p(main,vec![outer,inner]));
}
#[test]
fn composed_memory_load_is_evaluated_before_a_later_outer_write(){
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),e(c(StdFn::BufWrite,vec![v(1),i(0),i(7)])),bind(2,call("outer",vec![view(1),raw(0)])),free(0),e(v(2)),free(1),ret()]);
    let outer=function("outer",vec![slice(),Type::int(),Type::int()],2,vec![bind(2,call("load",vec![v(0)])),writer(),SirStmt::Return(Some(v(2)))]);
    let load=function("load",vec![slice()],1,vec![SirStmt::Return(Some(get(v(0))))]);good(&p(main,vec![outer,load]));
}
#[test]
fn result_only_if_merges_locals_without_inheriting_condition_loan(){
    let main=function("main",vec![Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,call("branch",vec![raw(0)])),free(0),e(v(1)),ret()]);
    let branch=function("branch",vec![Type::int(),Type::int()],1,vec![SirStmt::If {cond:SirExpr::Binary {op:BinOp::Ne,lhs:Box::new(v(0)),rhs:Box::new(i(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()},then_body:vec![bind(1,i(7))],else_body:vec![bind(1,i(9))]},SirStmt::Return(Some(v(1)))]);good(&p(main,vec![branch]));
}
#[test]
fn early_return_does_not_make_terminated_environment_reach_continuation(){
    let main=function("main",vec![Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,call("branch",vec![raw(0)])),free(0),e(v(1)),ret()]);
    let branch=function("branch",vec![Type::int(),Type::int()],1,vec![SirStmt::If {cond:SirExpr::Bool(true),then_body:vec![SirStmt::Return(Some(i(7)))],else_body:vec![bind(1,i(9))]},SirStmt::Return(Some(v(1)))]);good(&p(main,vec![branch]));
}
#[test]
fn switch_result_dependencies_include_every_arm(){
    let mut main=function("main",vec![Type::OwnedBuf,Type::int(),Type::int()],0,vec![bind(0,alloc()),bind(1,call("switch",vec![raw(0),v(2)])),free(0),e(v(1)),ret()]);main.params=vec![("tag".into(),Type::int(),2)];
    let switch=function("switch",vec![Type::int(),Type::int()],2,vec![SirStmt::Switch {scrut:v(1),cases:vec![(vec![0],vec![SirStmt::Return(Some(i(7)))]),(vec![1],vec![SirStmt::Return(Some(v(0)))])],default_body:vec![ret()]}]);bad(&p(main,vec![switch]));
}
#[test]
fn recursive_result_contract_is_not_assumed_empty(){
    // Keep a returning execution: an unconditional infinite recursive call
    // cannot reach the caller's later free/read and is lattice bottom, not a
    // fictitious clean return. The unknown guard must not erase the writer.
    let cond=SirExpr::Binary {op:BinOp::Eq,lhs:Box::new(v(1)),rhs:Box::new(i(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
    let recursive=helper("recur",vec![SirStmt::If {cond,then_body:vec![SirStmt::Return(Some(v(1)))],else_body:vec![SirStmt::Return(Some(call("recur",vec![v(0),v(1)])))]}]);
    bad(&p(independent_payload("wrapper"),vec![helper("wrapper",vec![writer(),e(call("recur",vec![v(0),v(1)])),ret()]),recursive]));
}
#[test]
fn snapshot_traces_match_an_independent_two_cell_model(){
    // 5^4 schedules x two alias layouts. A register snapshot is a boolean copy
    // at load time, deliberately not a deferred query of final memory contents.
    for encoded in 0..625usize{for alias in [false,true]{
        let mut code=encoded;let mut cells=[false;2];let mut snapshot=false;let mut body=vec![bind(3,i(7))];
        for _ in 0..4{match code%5{
            0=>{cells[0]=true;body.push(e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(0),i(0),v(2)])));}
            1=>{let dst=if alias{0}else{1};cells[dst]|=cells[0];body.push(e(c(StdFn::SliceSet {elem_size:8,is_f32:false},vec![v(1),i(0),get(v(0))])));}
            2=>{snapshot=cells[0];body.push(SirStmt::Assign {slot:3,val:get(v(0))});}
            3=>{snapshot=cells[if alias{0}else{1}];body.push(SirStmt::Assign {slot:3,val:get(v(1))});}
            4=>{snapshot=false;body.push(SirStmt::Assign {slot:3,val:i(9)});}
            _=>unreachable!(),
        }code/=5;}
        body.push(SirStmt::Return(Some(v(3))));
        let helper=function("trace",vec![slice(),slice(),Type::int(),Type::int()],3,body);
        let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),bind(2,alloc()),bind(3,call("trace",vec![view(1),view(if alias{1}else{2}),raw(0)])),free(0),e(v(3)),free(1),free(2),ret()]);
        let checked=verify_program(&p(main,vec![helper]));assert_eq!(checked.is_ok(),!snapshot,"snapshot trace={encoded}, alias={alias}: {checked:?}");
    }}
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_composed_load_snapshot_survives_subsequent_store(){
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),e(c(StdFn::BufWrite,vec![v(1),i(0),i(7)])),bind(2,call("snapshot",vec![view(1),raw(0)])),free(0),e(c(StdFn::Println,vec![i(0),v(2)])),free(1),ret()]);
    let snapshot=function("snapshot",vec![slice(),Type::int(),Type::int()],2,vec![bind(2,call("load",vec![v(0)])),e(call("store",vec![v(0),v(1)])),SirStmt::Return(Some(v(2)))]);
    let load=function("load",vec![slice()],1,vec![SirStmt::Return(Some(get(v(0))))]);let store=helper("store",vec![writer(),ret()]);
    let q=p(main,vec![snapshot,load,store]);
    let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&q,TargetOs::LinuxX86_64).unwrap();
    let dir=std::env::temp_dir().join(format!("golda_composed_snapshot_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;'golda_spawn_13: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(r)=>{result=Some(r);break 'golda_spawn_13;},Err(e)=>panic!("{e}")
    }
}
    let _=std::fs::remove_dir_all(dir);let result=result.unwrap();assert_eq!(result.status.code(),Some(0));assert_eq!(result.stdout,b"7\n");
}

#[test]
fn reused_plan_scratch_does_not_leak_a_previous_calls_loan(){
    let main=function("main",vec![Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),e(call("id",vec![raw(0)])),bind(1,call("id",vec![i(7)])),free(0),e(v(1)),ret()]);
    let id=function("id",vec![Type::int()],1,vec![SirStmt::Return(Some(v(0)))]);good(&p(main,vec![id]));
    let main=function("main",vec![Type::OwnedBuf,Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,alloc()),e(call("id",vec![raw(0)])),bind(2,call("id",vec![raw(1)])),free(1),e(v(2)),free(0),ret()]);
    let id=function("id",vec![Type::int()],1,vec![SirStmt::Return(Some(v(0)))]);bad(&p(main,vec![id]));
}
#[test]
fn reused_inline_remap_does_not_select_a_previous_calls_operand(){
    let main=function("main",vec![Type::OwnedBuf,Type::int()],0,vec![bind(0,alloc()),bind(1,call("outer",vec![raw(0)])),free(0),e(v(1)),ret()]);
    let outer=function("outer",vec![Type::int(),Type::int()],1,vec![e(call("id",vec![v(0)])),bind(1,call("id",vec![i(7)])),SirStmt::Return(Some(v(1)))]);
    let id=function("id",vec![Type::int()],1,vec![SirStmt::Return(Some(v(0)))]);good(&p(main,vec![outer,id]));
}

#[path = "support/spawn.rs"]
mod spawn;
