#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn};
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn call(name:&str,args:Vec<SirExpr>)->SirExpr{SirExpr::Call {func_name:name.into(),args}}
fn e(x:SirExpr)->SirStmt{SirStmt::Expr(x)}
fn bind(s:usize,x:SirExpr)->SirStmt{SirStmt::Let {slot:s,init:x}}
fn ret(x:SirExpr)->SirStmt{SirStmt::Return(Some(x))}
fn byte()->Type{Type::BitInt {signed:false,bits:8}}
fn array(n:usize)->Type{Type::Array(Box::new(byte()),n)}
fn slice()->Type{Type::Slice {elem:Box::new(byte()),mutable:true}}
fn function(name:&str,types:Vec<Type>,params:usize,ret_ty:Type,body:Vec<SirStmt>)->SirFunc{
    let locals:Vec<_>=types.into_iter().enumerate().map(|(s,t)|LocalSlot {name:format!("v{s}"),qword_count:t.byte_size(&[]).div_ceil(8).max(1),ty:t}).collect();
    SirFunc {name:name.into(),params:locals.iter().take(params).enumerate().map(|(i,l)|(l.name.clone(),l.ty.clone(),i)).collect(),ret_ty,is_pure:false,is_async:false,locals,body,span:Span::new(0,0)}
}
fn p(types:Vec<Type>,body:Vec<SirStmt>,helpers:Vec<SirFunc>)->CompiledProgram{
    let mut funcs=vec![function("main",types,0,Type::int(),body)];funcs.extend(helpers);
    CompiledProgram {funcs,strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}
}
fn helper(types:Vec<Type>,body:Vec<SirStmt>)->SirFunc{let n=types.len();function("h",types,n,Type::int(),body)}
fn view(s:usize,n:i64)->SirExpr{c(StdFn::SliceFromArray,vec![v(s),i(n)])}
fn sub(x:SirExpr,a:i64,b:i64)->SirExpr{c(StdFn::SliceSubslice {elem_size:1},vec![x,i(a),i(b)])}
fn put(x:SirExpr,index:SirExpr)->SirStmt{e(c(StdFn::SliceSet {elem_size:1,is_f32:false},vec![x,index,i(42)]))}
fn get(x:SirExpr,index:i64)->SirExpr{c(StdFn::SliceGet {elem_size:1,signed:false,bits:8,is_f32:false},vec![x,i(index)])}
fn direct(s:usize,index:i64)->SirExpr{SirExpr::Index {base_slot:s,idx:Box::new(i(index)),elem_size:1}}
fn store(s:usize,index:i64)->SirStmt{SirStmt::IndexAssign {base_slot:s,idx:i(index),val:i(42)}}
fn raw(x:SirExpr)->SirExpr{c(StdFn::FatPtrRawPtr,vec![x])}
fn pack(x:SirExpr,n:SirExpr)->SirExpr{c(StdFn::FatPtrMake,vec![x,n])}
fn good(x:&CompiledProgram){verify_program(x).unwrap();}
fn bad(x:&CompiledProgram){let err=verify_program(x).unwrap_err();assert_eq!(err.code,"E0901");assert!(err.title.contains("initialization")||err.title.contains("descriptor")||err.title.contains("extent")||err.title.contains("read-only"),"{}",err.title);}
fn writer()->SirFunc{helper(vec![slice()],vec![put(v(0),i(0)),ret(i(0))])}

#[test]
fn write_only_contract_initializes_exactly_one_byte(){
    let mut test=p(vec![array(2)],vec![e(call("h",vec![view(0,2)])),ret(direct(0,0))],vec![writer()]);good(&test);
    test.funcs[0].body[1]=ret(direct(0,1));bad(&test);
}
#[test]
fn read_contract_requires_only_the_bytes_actually_read(){
    let h=helper(vec![slice()],vec![ret(get(v(0),1))]);
    let mut test=p(vec![array(3)],vec![store(0,1),ret(call("h",vec![view(0,3)]))],vec![h]);good(&test);
    test.funcs[0].body[0]=store(0,0);bad(&test);
}
#[test]
fn write_after_read_cannot_retroactively_initialize_input(){
    let h=helper(vec![slice()],vec![e(get(v(0),0)),put(v(0),i(0)),ret(i(0))]);
    let mut test=p(vec![array(2)],vec![ret(call("h",vec![view(0,2)]))],vec![h]);bad(&test);
    test.funcs[0].body.insert(0,store(0,0));good(&test);
}
#[test]
fn snapshot_before_parameter_rebinding_targets_the_old_object(){
    let mut h=helper(vec![slice(),slice(),slice()],vec![bind(2,v(0)),SirStmt::Assign {slot:0,val:v(1)},put(v(2),i(0)),ret(i(0))]);h.params.pop();
    let mut test=p(vec![array(2),array(2)],vec![e(call("h",vec![view(0,2),view(1,2)])),ret(direct(0,0))],vec![h]);good(&test);
    test.funcs[0].body[1]=ret(direct(1,0));bad(&test);
}
#[test]
fn parameter_index_is_instantiated_in_caller_byte_coordinates(){
    let h=helper(vec![slice(),Type::int()],vec![put(v(0),v(1)),ret(i(0))]);
    let mut test=p(vec![array(4)],vec![e(call("h",vec![sub(view(0,4),1,4),i(1)])),ret(direct(0,2))],vec![h]);good(&test);
    test.funcs[0].body[1]=ret(direct(0,1));bad(&test);
}
#[test]
fn guarded_write_is_not_speculated_into_the_other_arm(){
    let h=helper(vec![slice(),Type::Bool],vec![SirStmt::If {cond:v(1),then_body:vec![put(v(0),i(0))],else_body:vec![]},ret(i(0))]);
    for flag in [false,true]{let test=p(vec![array(2)],vec![e(call("h",vec![view(0,2),SirExpr::Bool(flag)])),ret(direct(0,0))],vec![h.clone()]);if flag{good(&test)}else{bad(&test)}}
}
#[test]
fn unknown_guard_intersects_must_writes(){
    for both in [false,true]{
        let h=helper(vec![slice(),Type::Bool],vec![SirStmt::If {cond:v(1),then_body:vec![put(v(0),i(0))],else_body:if both{vec![put(v(0),i(0))]}else{vec![]}},ret(i(0))]);
        let mut test=p(vec![Type::Bool,array(2)],vec![e(call("h",vec![view(1,2),v(0)])),ret(direct(1,0))],vec![h]);test.funcs[0].params=vec![("flag".into(),Type::Bool,0)];
        if both{good(&test)}else{bad(&test)}
    }
}
#[test]
fn inactive_read_arm_does_not_require_initialized_payload(){
    let h=helper(vec![slice(),Type::Bool],vec![SirStmt::If {cond:v(1),then_body:vec![ret(get(v(0),0))],else_body:vec![ret(i(0))]}]);
    let mut test=p(vec![array(2)],vec![ret(call("h",vec![view(0,2),SirExpr::Bool(false)]))],vec![h]);good(&test);
    test.funcs[0].body[0]=ret(call("h",vec![view(0,2),SirExpr::Bool(true)]));bad(&test);
}
#[test]
fn switch_guards_select_one_memory_path(){
    let h=helper(vec![slice(),Type::int()],vec![SirStmt::Switch {scrut:v(1),cases:vec![(vec![3,7],vec![put(v(0),i(0))])],default_body:vec![put(v(0),i(1))]},ret(i(0))]);
    for tag in [0,3,7,9]{for read in 0..2{let test=p(vec![array(2)],vec![e(call("h",vec![view(0,2),i(tag)])),ret(direct(0,read))],vec![h.clone()]);if (tag==3||tag==7)==(read==0){good(&test)}else{bad(&test)}}}
}
#[test]
fn zero_iteration_loop_does_not_initialize_payload(){
    let h=helper(vec![slice()],vec![SirStmt::While {cond:SirExpr::Bool(false),body:vec![put(v(0),i(0))]},ret(i(0))]);
    bad(&p(vec![array(2)],vec![e(call("h",vec![view(0,2)])),ret(direct(0,0))],vec![h]));
}
#[test]
fn loop_backedge_does_not_overwrite_entry_facts(){
    let h=helper(vec![slice(),Type::Bool],vec![put(v(0),i(0)),SirStmt::While {cond:v(1),body:vec![put(v(0),i(1)),SirStmt::Break]},ret(i(0))]);
    let mut test=p(vec![Type::Bool,array(2)],vec![e(call("h",vec![view(1,2),v(0)])),ret(direct(1,0))],vec![h]);test.funcs[0].params=vec![("flag".into(),Type::Bool,0)];good(&test);
    test.funcs[0].body[1]=ret(direct(1,1));bad(&test);
}
#[test]
fn cfg_entry_and_terminators_define_reachability(){
    let h=helper(vec![slice()],vec![SirStmt::CfgGraph {entry:1,blocks:vec![SirCfgBlock {id:0,stmts:vec![put(v(0),i(1))],term:SirCfgTerm::Return(Some(i(0)))},SirCfgBlock {id:1,stmts:vec![put(v(0),i(0))],term:SirCfgTerm::Return(Some(i(0)))}]}]);
    let mut test=p(vec![array(2)],vec![e(call("h",vec![view(0,2)])),ret(direct(0,0))],vec![h]);good(&test);test.funcs[0].body[1]=ret(direct(0,1));bad(&test);
}
#[test]
fn transitive_effects_compose_independently_of_directory_order(){
    let mut leaf=writer();leaf.name="leaf".into();let middle=helper(vec![slice()],vec![ret(call("leaf",vec![v(0)]))]);
    let test=p(vec![array(3)],vec![e(call("h",vec![sub(view(0,3),1,3)])),ret(direct(0,1))],vec![middle,leaf]);good(&test);
    let mut reordered=test.clone();reordered.funcs.reverse();good(&reordered);
    let mut wrong=test;wrong.funcs[0].body[1]=ret(direct(0,0));bad(&wrong);
}
#[test]
fn returned_subview_keeps_absolute_offset_and_partial_init(){
    let mut h=helper(vec![slice()],vec![ret(sub(v(0),1,2))]);h.ret_ty=slice();
    let mut test=p(vec![array(3),slice()],vec![store(0,1),bind(1,call("h",vec![view(0,3)])),ret(get(v(1),0))],vec![h]);good(&test);
    test.funcs[0].body[0]=store(0,0);bad(&test);
}
#[test]
fn returned_pointer_retains_extent_instead_of_becoming_erased_identity(){
    let h=helper(vec![slice()],vec![ret(raw(sub(v(0),1,2)))]);
    let mut test=p(vec![array(3)],vec![store(0,1),ret(get(pack(call("h",vec![view(0,3)]),i(1)),0))],vec![h]);good(&test);
    test.funcs[0].body[1]=ret(c(StdFn::SliceLen,vec![pack(call("h",vec![view(0,3)]),i(3))]));bad(&test);
}
#[test]
fn immutable_formal_parameter_cannot_return_a_writable_alias(){
    let ro=Type::Slice {elem:Box::new(byte()),mutable:false};let h=helper(vec![ro],vec![ret(raw(v(0)))]);
    let test=p(vec![array(3)],vec![put(pack(call("h",vec![view(0,3)]),i(1)),i(0)),ret(i(0))],vec![h]);bad(&test);
}
#[test]
fn dynamic_length_identity_is_a_snapshot_not_a_numeric_guess(){
    let mut h=helper(vec![slice()],vec![ret(pack(raw(v(0)),c(StdFn::SliceLen,vec![v(0)])))]);h.ret_ty=slice();
    let mut identity=helper(vec![slice()],vec![ret(call("h",vec![v(0)]))]);identity.name="identity".into();identity.ret_ty=slice();
    good(&p(vec![array(3),slice()],vec![bind(1,call("identity",vec![view(0,3)])),ret(c(StdFn::SliceLen,vec![v(1)]))],vec![identity,h]));
}
#[test]
fn recursive_edge_never_assumes_its_own_must_write_summary(){
    let h=helper(vec![slice(),Type::Bool],vec![SirStmt::If {cond:v(1),then_body:vec![ret(i(0))],else_body:vec![ret(call("h",vec![v(0),SirExpr::Bool(true)]))]}]);
    // A recursive call with no reads is now legal on partially initialized
    // memory, but it still cannot establish any byte for a following read.
    let mut test=p(vec![array(2)],vec![e(call("h",vec![view(0,2),SirExpr::Bool(false)])),ret(direct(0,0))],vec![h]);bad(&test);
    test.funcs[0].body.insert(0,store(0,0));test.funcs[0].body.insert(1,store(0,1));good(&test);
}
#[test]
fn tail_self_backedge_cannot_mint_definite_writes(){
    let h=helper(vec![slice(),Type::Bool],vec![SirStmt::If {cond:v(1),then_body:vec![ret(i(0))],else_body:vec![put(v(0),i(0)),SirStmt::TailCallSelf {args:vec![v(0),SirExpr::Bool(true)]}]}]);
    // Tail re-entry is a CFG join, not execution unrolling of a chosen input.
    let test=p(vec![array(2)],vec![e(call("h",vec![view(0,2),SirExpr::Bool(true)])),ret(direct(0,0))],vec![h]);bad(&test);
}
#[test]
fn helper_edit_invalidates_byte_receipt(){
    let mut test=p(vec![array(2)],vec![e(call("h",vec![view(0,2)])),ret(direct(0,0))],vec![writer()]);
    let revision=golda::verified::VerifiedRevision::new(test.clone()).unwrap();let mut edit=revision.edit();
    let f1=revision.function_id(&revision.program().funcs[1].name).unwrap();edit.function_mut(&f1).unwrap().body[0]=put(v(0),i(1));assert!(edit.commit().is_err());good(revision.program());
    test.funcs[1].body[0]=put(v(0),i(1));bad(&test);
}
#[test]
fn finite_guarded_effect_oracle_uses_separate_boolean_byte_states(){
    for left in 0..4 {for right in 0..4 {for flag in [false,true] {for read in 0..3{
        let write=|n:usize|if n<3{vec![put(v(0),i(n as i64))]}else{vec![]};
        let h=helper(vec![slice(),Type::Bool],vec![SirStmt::If {cond:v(1),then_body:write(left),else_body:write(right)},ret(i(0))]);
        let test=p(vec![array(3)],vec![e(call("h",vec![view(0,3),SirExpr::Bool(flag)])),ret(direct(0,read as i64))],vec![h]);
        let mut initialized=[false;3];let selected=if flag{left}else{right};if selected<3{initialized[selected]=true;}
        if initialized[read]{good(&test)}else{bad(&test)}
    }}}}
}
#[test]
fn native_helper_partial_write_survives_every_optimization_tier(){
    #[cfg(all(target_os="linux",target_arch="x86_64"))]{
        use std::{os::unix::fs::PermissionsExt,process::Command};
        let test=p(vec![array(3)],vec![e(call("h",vec![sub(view(0,3),1,3)])),ret(direct(0,1))],vec![writer()]);good(&test);
        let decrement=SirExpr::Binary {op:BinOp::Sub,lhs:Box::new(v(1)),rhs:Box::new(i(1)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(1)};
        let cond=SirExpr::Binary {op:BinOp::Gt,lhs:Box::new(v(1)),rhs:Box::new(i(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(0)};
        let recursive=helper(vec![slice(),Type::int()],vec![put(v(0),v(1)),SirStmt::If {cond,then_body:vec![e(call("h",vec![v(0),decrement]))],else_body:vec![]},ret(i(0))]);
        let recursive=p(vec![array(9)],vec![e(call("h",vec![view(0,9),i(7)])),ret(direct(0,0))],vec![recursive]);good(&recursive);
        let dir=std::env::temp_dir().join(format!("golda_memory_contract_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();
        for(case,test)in [test,recursive].into_iter().enumerate(){for(index,tier)in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3].into_iter().enumerate(){
            let mut candidate=test.clone();golda::tiers::optimize_program_with_tier(&mut candidate,tier,&golda::cpu::CpuFeatures::baseline(),None).unwrap_or_else(|err|panic!("case={case} tier={tier:?} {err:?}"));
            let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&candidate,TargetOs::LinuxX86_64).unwrap();
            let file=dir.join(format!("test{case}_{index}"));std::fs::write(&file,bytes).unwrap();std::fs::set_permissions(&file,std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut out=None;'golda_spawn_8: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&file))), std::path::Path::new(&(&file))) {
Ok(r)=>{out=Some(r);break 'golda_spawn_8;},Err(e)=>panic!("{e}")
    }
}
            assert_eq!(out.unwrap().status.code(),Some(42),"{tier:?}");
        }}std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn sibling_evaluation_order_cannot_create_a_byte_precondition(){
    let expr=SirExpr::Binary {op:BinOp::Add,lhs:Box::new(call("h",vec![view(0,2)])),rhs:Box::new(get(view(0,2),0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
    let mut test=p(vec![array(2)],vec![ret(expr)],vec![writer()]);bad(&test);
    test.funcs[0].body.insert(0,store(0,0));test.funcs[0].body.insert(1,store(0,1));good(&test);
}
#[test]
fn unsupported_suffix_discards_all_speculative_prefix_writes(){
    let h=helper(vec![slice(),Type::Str],vec![put(v(0),i(0)),e(c(StdFn::StrIsAscii,vec![v(1)])),ret(i(0))]);
    let mut test=p(vec![array(2)],vec![e(call("h",vec![view(0,2),SirExpr::StrId(0)])),ret(direct(0,0))],vec![h]);test.strings=vec!["a".into()];bad(&test);
    test.funcs[0].body.insert(0,store(0,0));test.funcs[0].body.insert(1,store(0,1));good(&test);
}
#[test]
fn may_alias_parameter_write_is_weak_not_a_write_to_both_objects(){
    let chosen=SirExpr::Select {cond:Box::new(v(0)),then_val:Box::new(view(1,2)),else_val:Box::new(view(2,2))};
    let mut test=p(vec![Type::Bool,array(2),array(2)],vec![e(call("h",vec![chosen])),ret(direct(1,0))],vec![writer()]);test.funcs[0].params=vec![("flag".into(),Type::Bool,0)];bad(&test);
    test.funcs[0].body.insert(0,store(1,0));good(&test);
}
#[test]
fn readonly_local_downgrade_survives_a_raw_pointer_return(){
    let ro=Type::Slice {elem:Box::new(byte()),mutable:false};let mut h=helper(vec![slice(),ro],vec![bind(1,v(0)),ret(raw(v(1)))]);h.params.pop();
    bad(&p(vec![array(2)],vec![put(pack(call("h",vec![view(0,2)]),i(1)),i(0)),ret(i(0))],vec![h]));
}
#[test]
fn trim_is_a_payload_reader_not_just_metadata_projection(){
    let mut test=p(vec![array(2),Type::Str],vec![bind(1,pack(raw(view(0,2)),i(2))),e(c(StdFn::StrTrim,vec![v(1)])),ret(i(0))],vec![]);bad(&test);
    test.funcs[0].body.insert(0,store(0,0));test.funcs[0].body.insert(1,store(0,1));good(&test);
}
#[test]
fn merged_zero_length_view_store_is_not_an_unconditional_write(){
    for through_call in [false,true]{
        let chosen=SirExpr::Select {cond:Box::new(v(0)),then_val:Box::new(sub(view(1,2),0,0)),else_val:Box::new(sub(view(1,2),0,1))};
        let write=if through_call{e(call("h",vec![chosen]))}else{put(chosen,i(0))};
        let mut test=p(vec![Type::Bool,array(2)],vec![write,ret(direct(1,0))],vec![writer()]);test.funcs[0].params=vec![("flag".into(),Type::Bool,0)];bad(&test);
    }
}

#[test]
fn exact_recursive_read_context_requires_only_the_bytes_it_reads(){
    let h=helper(vec![slice(),Type::Bool],vec![e(get(v(0),0)),SirStmt::If {cond:v(1),then_body:vec![ret(i(7))],else_body:vec![e(call("h",vec![v(0),v(1)])),ret(i(8))]}]);
    let unknown=SirExpr::Binary {op:BinOp::Eq,lhs:Box::new(c(StdFn::GetPid,vec![])),rhs:Box::new(i(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(0)};
    let mut test=p(vec![array(3)],vec![store(0,0),ret(call("h",vec![view(0,3),unknown]))],vec![h]);good(&test);
    test.funcs[0].body.remove(0);bad(&test);
}
#[test]
fn finite_guarded_recursion_can_initialize_disjoint_bytes(){
    let decrement=SirExpr::Binary {op:BinOp::Sub,lhs:Box::new(v(1)),rhs:Box::new(i(1)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(1)};
    let cond=SirExpr::Binary {op:BinOp::Gt,lhs:Box::new(v(1)),rhs:Box::new(i(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(0)};
    let h=helper(vec![slice(),Type::int()],vec![put(v(0),v(1)),SirStmt::If {cond,then_body:vec![ret(call("h",vec![v(0),decrement]))],else_body:vec![ret(i(0))]}]);
    let mut test=p(vec![array(5)],vec![e(call("h",vec![view(0,5),i(3)])),ret(direct(0,0))],vec![h]);good(&test);
    for index in 0..4{test.funcs[0].body[1]=ret(direct(0,index));good(&test);}test.funcs[0].body[1]=ret(direct(0,4));bad(&test);
}
#[test]
fn recursive_name_equality_does_not_conflate_distinct_alias_actuals(){
    let h=helper(vec![slice(),slice(),Type::Bool],vec![SirStmt::If {cond:v(2),then_body:vec![ret(get(v(0),0))],else_body:vec![ret(call("h",vec![v(1),v(0),SirExpr::Bool(true)]))]}]);
    let mut test=p(vec![array(3),array(3)],vec![store(0,0),ret(call("h",vec![view(0,3),view(1,3),SirExpr::Bool(false)]))],vec![h]);bad(&test);
    test.funcs[0].body[0]=store(1,0);good(&test);
}
#[test]
fn generalized_numeric_recursion_proves_only_actual_returning_writes(){
    let decrement=SirExpr::Binary {op:BinOp::Sub,lhs:Box::new(v(1)),rhs:Box::new(i(1)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(1)};
    let cond=SirExpr::Binary {op:BinOp::Gt,lhs:Box::new(v(1)),rhs:Box::new(i(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(0)};
    let h=helper(vec![slice(),Type::int()],vec![SirStmt::If {cond,then_body:vec![ret(call("h",vec![v(0),decrement]))],else_body:vec![put(v(0),i(0)),ret(i(0))]}]);
    for depth in [31,32,33,100,1000]{
        let mut q=p(vec![array(3)],vec![e(call("h",vec![view(0,3),i(depth)])),ret(direct(0,0))],vec![h.clone()]);good(&q);
        if depth<=33{assert_eq!(golda::memory_oracle::execute(&q,&[],Default::default()).unwrap().return_code,42);}
        q.funcs[0].body[1]=ret(direct(0,1));bad(&q);
        // Reading before the recursive write remains invalid; an inferred
        // returning postcondition cannot discharge its own prefix obligation.
        q.funcs[0].body[1]=ret(direct(0,0));q.funcs[1].body.insert(0,e(get(v(0),0)));bad(&q);
    }
    // Do not sacrifice exact shallow numeric guards just to close a deeper
    // relation: this unreachable read would be introduced by early widening.
    let mut guarded=h.clone();guarded.body.insert(0,SirStmt::If {
        cond:SirExpr::Binary {op:BinOp::Lt,lhs:Box::new(v(1)),rhs:Box::new(i(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(0)},
        then_body:vec![e(get(v(0),1))],else_body:vec![],
    });
    for depth in [1,7,16,24]{good(&p(vec![array(3)],vec![e(call("h",vec![view(0,3),i(depth)])),ret(direct(0,0))],vec![guarded.clone()]));}
    let mut conditional=h.clone();conditional.locals.push(LocalSlot {name:"flag".into(),ty:Type::Bool,qword_count:1});conditional.params.push(("flag".into(),Type::Bool,2));
    let SirStmt::If {then_body,else_body,..}=&mut conditional.body[0] else{unreachable!()};
    let SirStmt::Return(Some(SirExpr::Call {args,..}))=&mut then_body[0] else{unreachable!()};args.push(v(2));
    *else_body=vec![SirStmt::If {cond:v(2),then_body:vec![put(v(0),i(0))],else_body:vec![]},ret(i(0))];
    let mut q=p(vec![array(3),Type::Bool],vec![e(call("h",vec![view(0,3),i(100),v(1)])),ret(direct(0,0))],vec![conditional]);q.funcs[0].params=vec![("flag".into(),Type::Bool,1)];bad(&q);
}

#[test]
fn recursive_byte_schedules_match_independent_finite_execution(){
    // The reference executes concrete read/write schedules in Rust booleans;
    // it does not call contract transfer rules, summaries or byte-mask helpers.
    for seed in 0..8usize{for count in 0..4usize{for initial in 0..8usize{
        let mut cases=Vec::new();for n in 1..=3usize{
            let read=(n+seed)%3;let write=(2*n+seed)%3;
            let mut body=if seed&1==0{vec![e(get(v(0),read as i64)),put(v(0),i(write as i64))]}else{vec![put(v(0),i(write as i64)),e(get(v(0),read as i64))]};
            body.extend([e(call("h",vec![v(0),i(n as i64-1)])),ret(i(0))]);cases.push((vec![n as i64],body));
        }
        let h=helper(vec![slice(),Type::int()],vec![SirStmt::Switch {scrut:v(1),cases,default_body:vec![ret(i(0))]}]);
        let mut body=Vec::new();for index in 0..3{if initial&(1<<index)!=0{body.push(store(0,index as i64));}}
        body.push(e(call("h",vec![view(0,3),i(count as i64)])));
        let mut initialized=[false;3];for(index,bit)in initialized.iter_mut().enumerate(){*bit=initial&(1<<index)!=0;}
        let mut safe=true;for n in (1..=count).rev(){let read=(n+seed)%3;let write=(2*n+seed)%3;
            if seed&1!=0{initialized[write]=true;}safe&=initialized[read];if seed&1==0{initialized[write]=true;}
        }
        for output in 0..3{let mut body=body.clone();body.push(ret(direct(0,output as i64)));let test=p(vec![array(3)],body,vec![h.clone()]);assert_eq!(verify_program(&test).is_ok(),safe&&initialized[output],"seed={seed} count={count} init={initial} out={output}");}
    }}}
}
#[test]
fn mutually_recursive_read_contexts_do_not_require_unread_tail_bytes(){
    let mut h=helper(vec![slice()],vec![e(get(v(0),1)),e(call("other",vec![v(0)])),ret(i(0))]);
    let mut other=h.clone();other.name="other".into();other.body=vec![e(get(v(0),1)),e(call("h",vec![v(0)])),ret(i(0))];h.name="h".into();
    let mut test=p(vec![array(4)],vec![store(0,1),e(call("h",vec![view(0,4)])),ret(direct(0,1))],vec![h,other]);good(&test);
    test.funcs[0].body[0]=store(0,0);bad(&test);
}
#[test]
fn merged_view_capacity_is_not_the_full_read_footprint_of_every_return_arm(){
    let mut h=helper(vec![slice(),Type::Bool],vec![SirStmt::If {cond:v(1),then_body:vec![ret(sub(v(0),0,1))],else_body:vec![ret(sub(v(0),0,2))]}]);h.ret_ty=slice();
    let mut q=p(vec![Type::Bool,array(2),slice()],vec![store(1,0),bind(2,call("h",vec![view(1,2),v(0)])),ret(c(StdFn::SliceSum {elem_size:1,signed:false,bits:8},vec![v(2)]))],vec![h]);
    q.funcs[0].params=vec![("flag".into(),Type::Bool,0)];bad(&q);
    q.funcs[0].body.insert(1,store(1,1));good(&q);
}
fn metadata_bin(op:BinOp,a:SirExpr,b:SirExpr)->SirExpr{SirExpr::Binary {op,lhs:Box::new(a),rhs:Box::new(b),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()}}
fn metadata_get(x:SirExpr,index:SirExpr)->SirExpr{c(StdFn::SliceGet {elem_size:1,signed:false,bits:8,is_f32:false},vec![x,index])}
fn metadata_struct()->Type{Type::Struct("Metadata".into())}
fn metadata_field(slot:usize,index:usize)->SirExpr{SirExpr::FieldLoad {base_slot:slot,offset_slots:index}}
fn metadata_program(types:Vec<Type>,body:Vec<SirStmt>,helpers:Vec<SirFunc>)->CompiledProgram{
    let mut q=p(types,body,helpers);q.structs.push(StructDef {name:"Metadata".into(),fields:vec![("index".into(),Type::int()),("sibling".into(),Type::int())],span:Span::new(0,0)});
    for f in &mut q.funcs{for l in &mut f.locals{if l.ty==metadata_struct(){l.qword_count=2;}}}q
}
#[test]
fn aggregate_local_copy_is_a_field_snapshot_not_a_late_read_of_the_source(){
    for copied in [false,true]{
        let h=function("h",vec![slice(),metadata_struct(),metadata_struct()],1,Type::int(),vec![
            bind(1,SirExpr::StructLit {slot:1,fields:vec![i(0),i(99)]}),bind(2,v(1)),
            SirStmt::FieldAssign {base_slot:1,offset_slots:0,val:i(1)},
            ret(metadata_get(v(0),metadata_field(if copied{2}else{1},0)))
        ]);
        let q=metadata_program(vec![array(2)],vec![store(0,0),ret(call("h",vec![view(0,2)]))],vec![h]);
        if copied{good(&q)}else{bad(&q)}
    }
}
#[test]
fn aggregate_field_updates_follow_cfg_guards_and_preserve_sibling_fields(){
    for flag in [false,true]{
        let h=function("h",vec![slice(),Type::Bool,metadata_struct()],2,Type::int(),vec![
            bind(2,SirExpr::StructLit {slot:2,fields:vec![i(0),i(0)]}),
            SirStmt::If {cond:v(1),then_body:vec![SirStmt::FieldAssign {base_slot:2,offset_slots:1,val:i(1)}],else_body:vec![SirStmt::FieldAssign {base_slot:2,offset_slots:0,val:i(1)}]},
            ret(metadata_get(v(0),metadata_field(2,0)))
        ]);
        let q=metadata_program(vec![array(2)],vec![store(0,0),ret(call("h",vec![view(0,2),SirExpr::Bool(flag)]))],vec![h]);if flag{good(&q)}else{bad(&q)}
    }
}
#[test]
fn recursive_calls_keep_aggregate_derived_index_snapshots_per_invocation(){
    for index in [0,1]{for depth in [0,1,7,16]{
        let h=function("h",vec![slice(),Type::int(),Type::int(),metadata_struct(),Type::int()],3,Type::int(),vec![
            bind(3,SirExpr::StructLit {slot:3,fields:vec![v(1),i(99)]}),
            SirStmt::If {cond:metadata_bin(BinOp::Eq,v(2),i(0)),then_body:vec![ret(metadata_get(v(0),metadata_field(3,0)))],else_body:vec![bind(4,call("h",vec![v(0),metadata_field(3,0),metadata_bin(BinOp::Sub,v(2),i(1))])),ret(v(4))]}
        ]);
        let q=metadata_program(vec![array(2)],vec![store(0,0),ret(call("h",vec![view(0,2),i(index),i(depth)]))],vec![h]);if index==0{good(&q)}else{bad(&q)}
    }}
}
#[test]
fn by_value_aggregate_actual_fields_enter_the_context_snapshot(){
    for index in [0,1]{
        let h=function("h",vec![slice(),metadata_struct()],2,Type::int(),vec![ret(metadata_get(v(0),metadata_field(1,0)))]);
        let q=metadata_program(vec![array(2),metadata_struct()],vec![store(0,0),bind(1,SirExpr::StructLit {slot:1,fields:vec![i(index),i(99)]}),ret(call("h",vec![view(0,2),v(1)]))],vec![h]);
        if index==0{good(&q)}else{bad(&q)}
    }
}
#[test]
fn a_callee_mutates_its_by_value_aggregate_copy_not_the_callers_fields(){
    let h=function("h",vec![metadata_struct()],1,Type::int(),vec![SirStmt::FieldAssign {base_slot:0,offset_slots:0,val:i(1)},ret(i(0))]);
    let q=metadata_program(vec![array(2),metadata_struct()],vec![store(0,0),bind(1,SirExpr::StructLit {slot:1,fields:vec![i(0),i(99)]}),e(call("h",vec![v(1)])),ret(metadata_get(view(0,2),metadata_field(1,0)))],vec![h]);good(&q);
}
#[test]
fn aggregate_copy_and_field_schedules_match_an_independent_last_store_model(){
    for schedule in 0..64usize{for copied in [false,true]{
        let mut live=[0i64;2];let mut saved=[0i64;2];let mut code=schedule;
        let mut body=vec![bind(1,SirExpr::StructLit {slot:1,fields:vec![i(0),i(0)]}),bind(2,v(1))];
        for step in 0..3{let op=code%4;code/=4;let field=op/2;let value=(op%2) as i64;live[field]=value;body.push(SirStmt::FieldAssign {base_slot:1,offset_slots:field,val:i(value)});if step==1{saved=live;body.push(bind(2,v(1)));}}
        body.push(ret(metadata_get(v(0),metadata_field(if copied{2}else{1},0))));
        let h=function("h",vec![slice(),metadata_struct(),metadata_struct()],1,Type::int(),body);
        let q=metadata_program(vec![array(2)],vec![store(0,0),ret(call("h",vec![view(0,2)]))],vec![h]);
        let expected=if copied{saved[0]}else{live[0]};assert_eq!(verify_program(&q).is_ok(),expected==0,"schedule={schedule} copied={copied}");
    }}
}
#[test]
fn unknown_guard_joins_aggregate_fields_independently_without_inventing_an_index(){
    for same_index in [false,true]{
        let h=function("h",vec![slice(),Type::Bool,metadata_struct()],2,Type::int(),vec![
            bind(2,SirExpr::StructLit {slot:2,fields:vec![i(0),i(0)]}),
            SirStmt::If {cond:v(1),then_body:vec![SirStmt::FieldAssign {base_slot:2,offset_slots:1,val:i(99)}],else_body:vec![SirStmt::FieldAssign {base_slot:2,offset_slots:usize::from(same_index),val:i(1)}]},
            ret(metadata_get(v(0),metadata_field(2,0)))
        ]);
        let mut q=metadata_program(vec![Type::Bool,array(2)],vec![store(1,0),ret(call("h",vec![view(1,2),v(0)]))],vec![h]);q.funcs[0].params=vec![("flag".into(),Type::Bool,0)];if same_index{good(&q)}else{bad(&q)}
    }
}
#[test]
fn unknown_allocation_extent_does_not_erase_the_owner_read_fallback_arm(){
    let mut h=function("h",vec![slice(),Type::int(),Type::OwnedBuf,Type::int()],2,Type::int(),vec![
        bind(2,c(StdFn::AllocBuf,vec![v(1)])),bind(3,c(StdFn::BufRead,vec![v(2),i(1),i(1)])),
        SirStmt::If {cond:metadata_bin(BinOp::Eq,v(3),i(0)),then_body:vec![put(v(0),i(0))],else_body:vec![put(v(0),i(1))]},
        e(c(StdFn::FreeBuf,vec![v(2)])),ret(i(0))
    ]);h.locals[2].qword_count=1;
    let mut q=p(vec![Type::int(),array(2)],vec![e(call("h",vec![view(1,2),v(0)])),ret(get(view(1,2),0))],vec![h]);q.funcs[0].params=vec![("capacity".into(),Type::int(),0)];bad(&q);
}
#[test]
fn returning_recursive_byte_effects_are_inductive_not_an_empty_return(){
    for word in 0..2{for written in 0..2{
        let h=helper(vec![slice(),Type::Bool],vec![SirStmt::If {cond:v(1),then_body:vec![put(v(0),i(written)),ret(i(0))],else_body:vec![ret(call("h",vec![v(0),v(1)]))]}]);
        let mut q=p(vec![array(2),Type::Bool],vec![e(call("h",vec![view(0,2),v(1)])),ret(direct(0,word))],vec![h]);q.funcs[0].params=vec![("flag".into(),Type::Bool,1)];if word==written{good(&q)}else{bad(&q)}
    }}
}
#[test]
fn recursive_read_before_the_call_is_checked_even_without_a_returning_path(){
    let h=helper(vec![slice()],vec![e(get(v(0),0)),ret(call("h",vec![v(0)]))]);
    let q=p(vec![array(2)],vec![ret(call("h",vec![view(0,2)]))],vec![h]);bad(&q);
}

#[path = "support/spawn.rs"]
mod spawn;
