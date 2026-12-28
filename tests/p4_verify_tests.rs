#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn};
fn local(name:&str,ty:Type,n:usize)->LocalSlot{LocalSlot{name:name.into(),ty,qword_count:n}}
fn function(name:&str,ret_ty:Type,locals:Vec<LocalSlot>,body:Vec<SirStmt>)->SirFunc{
    SirFunc{name:name.into(),params:vec![],ret_ty,is_pure:false,is_async:false,locals,body,span:Span::new(0,0)}
}
fn program(f:SirFunc)->CompiledProgram{CompiledProgram{funcs:vec![f],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
fn intlocal()->LocalSlot{local("x",Type::int(),1)}
fn ret(e:SirExpr)->SirStmt{SirStmt::Return(Some(e))}
fn assign(slot:usize)->SirStmt{SirStmt::Assign{slot,val:SirExpr::Int(7)}}
fn bad(p:&CompiledProgram,part:&str){let e=verify_program(p).expect_err("corrupt SIR accepted");assert_eq!(e.code,"E0901");assert!(e.title.contains(part),"{} (expected {part})",e.title);}
fn stdcall(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall{func,args}}
fn array()->Type{Type::Array(Box::new(Type::int()),2)}

#[test]
fn initialization_is_not_inferred_from_local_metadata(){
    let mut p=program(function("main",Type::int(),vec![intlocal()],vec![ret(SirExpr::Var(0))]));
    bad(&p,"initialization");p.funcs[0].body.insert(0,assign(0));verify_program(&p).unwrap();
    p.funcs[0].body[0]=SirStmt::Assign{slot:0,val:SirExpr::Var(0)};bad(&p,"initialization");
}
#[test]
fn diamond_meets_and_terminated_predecessors(){
    let branch=|otherwise|SirStmt::If{cond:SirExpr::Bool(true),then_body:vec![assign(0)],else_body:otherwise};
    let mut p=program(function("main",Type::int(),vec![intlocal()],vec![branch(vec![]),ret(SirExpr::Var(0))]));
    bad(&p,"initialization");p.funcs[0].body[0]=branch(vec![assign(0)]);verify_program(&p).unwrap();
    p.funcs[0].body[0]=branch(vec![ret(SirExpr::Int(0))]);verify_program(&p).unwrap();
}
#[test]
fn loops_do_not_initialize_the_zero_iteration_path(){
    let mut p=program(function("main",Type::int(),vec![intlocal()],vec![SirStmt::While{cond:SirExpr::Bool(true),body:vec![assign(0),SirStmt::Break]},ret(SirExpr::Var(0))]));
    bad(&p,"initialization");p.funcs[0].body.insert(0,assign(0));verify_program(&p).unwrap();
    p.funcs[0].body=vec![SirStmt::While{cond:SirExpr::Bool(true),body:vec![SirStmt::Expr(SirExpr::Var(0)),assign(0)]},ret(SirExpr::Int(0))];bad(&p,"initialization");
}
#[test]
fn cfg_backedges_diamonds_and_unreachable_blocks(){
    let block=|id,stmts,term|SirCfgBlock{id,stmts,term};
    let blocks=vec![
        block(0,vec![],SirCfgTerm::Branch{cond:SirExpr::Bool(true),then_bb:1,else_bb:2}),
        block(1,vec![assign(0)],SirCfgTerm::Jump(3)),
        block(2,vec![],SirCfgTerm::Jump(3)),
        block(3,vec![],SirCfgTerm::Return(Some(SirExpr::Var(0)))),
        block(4,vec![SirStmt::Expr(SirExpr::Var(1))],SirCfgTerm::ExitCfg),
    ];
    let mut p=program(function("main",Type::int(),vec![intlocal(),intlocal()],vec![SirStmt::CfgGraph{entry:0,blocks}]));
    bad(&p,"initialization");
    let SirStmt::CfgGraph{blocks,..}=&mut p.funcs[0].body[0] else{unreachable!()};blocks[2].stmts.push(assign(0));
    verify_program(&p).unwrap();
    let SirStmt::CfgGraph{blocks,..}=&mut p.funcs[0].body[0] else{unreachable!()};
    blocks[0].stmts.push(SirStmt::Expr(SirExpr::Var(0)));blocks[3].term=SirCfgTerm::Jump(0);bad(&p,"initialization");
}
#[test]
fn struct_words_are_initialized_independently(){
    let mut p=program(function("main",Type::int(),vec![local("s",Type::Struct("S".into()),2)],vec![SirStmt::FieldAssign{base_slot:0,offset_slots:0,val:SirExpr::Int(1)},ret(SirExpr::FieldLoad{base_slot:0,offset_slots:0})]));
    p.structs.push(StructDef{span:Span::new(0,0),name:"S".into(),fields:vec![("a".into(),Type::int()),("b".into(),Type::int())]});
    verify_program(&p).unwrap();p.funcs[0].body[1]=ret(SirExpr::FieldLoad{base_slot:0,offset_slots:1});bad(&p,"initialization");
    p.funcs[0].body[1]=SirStmt::Expr(SirExpr::Var(0));bad(&p,"initialization");
}
#[test]
fn array_words_and_dynamic_stores(){
    let load=|i|SirExpr::Index{base_slot:0,idx:Box::new(SirExpr::Int(i)),elem_size:8};
    let mut p=program(function("main",Type::int(),vec![local("a",array(),2)],vec![SirStmt::IndexAssign{base_slot:0,idx:SirExpr::Int(0),val:SirExpr::Int(2)},ret(load(0))]));
    verify_program(&p).unwrap();p.funcs[0].body[1]=ret(load(1));bad(&p,"initialization");
    p.funcs[0].body[0]=SirStmt::IndexAssign{base_slot:0,idx:stdcall(StdFn::BlackBox,vec![SirExpr::Int(0)]),val:SirExpr::Int(1)};p.funcs[0].body[1]=ret(load(0));bad(&p,"initialization");
}
#[test]
fn checked_load_width_and_nominal_field_storage(){
    let mut p=program(function("main",Type::int(),vec![local("a",array(),2)],vec![SirStmt::Let{slot:0,init:SirExpr::ArrayRepeat{slot:0,val:Box::new(SirExpr::Int(0)),len:2}},ret(SirExpr::Index{base_slot:0,idx:Box::new(SirExpr::Int(0)),elem_size:1})]));
    bad(&p,"descriptor");p.funcs[0].body[1]=ret(SirExpr::FieldLoad{base_slot:0,offset_slots:0});bad(&p,"declared struct field");
}
#[test]
fn all_known_scalar_kinds_are_distinct(){
    for e in [SirExpr::Bool(true),SirExpr::FloatBits(1.0f64.to_bits())]{
        bad(&program(function("main",Type::int(),vec![],vec![ret(e)])),"mismatch");
    }
    let p=program(function("main",Type::Bool,vec![],vec![ret(SirExpr::Binary{op:BinOp::And,lhs:Box::new(SirExpr::Int(1)),rhs:Box::new(SirExpr::Int(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()})]));bad(&p,"mismatch");
    let p=program(function("main",Type::Float(0),vec![],vec![ret(SirExpr::Fma{a:Box::new(SirExpr::Int(1)),b:Box::new(SirExpr::FloatBits(0)),c:Box::new(SirExpr::FloatBits(0))})]));bad(&p,"mismatch");
}
#[test]
fn print_tags_and_intrinsic_operands_are_typed(){
    for expr in [stdcall(StdFn::PrintBool,vec![SirExpr::Int(1)]),stdcall(StdFn::Fsqrt,vec![SirExpr::Bool(false)]),stdcall(StdFn::FreeBuf,vec![SirExpr::Int(0)]),stdcall(StdFn::Println,vec![SirExpr::Int(2),SirExpr::Int(1)])]{
        bad(&program(function("main",Type::Void,vec![],vec![SirStmt::Expr(expr)])),"");
    }
    for source in ["fn main() { print_bool(1) }","fn main() { let x = fsqrt(true) }","fn main() { let x = str_len(7) }"]{
        assert!(golda::compile_to_sir_with_tier(source,OptTier::O0).unwrap_err().contains("E0113"));
    }
}
#[test]
fn call_abi_keeps_nominal_types_and_mutability(){
    let mut callee=function("callee",Type::int(),vec![local("s",Type::Struct("A".into()),1)],vec![ret(SirExpr::Int(0))]);
    callee.params.push(("s".into(),Type::Struct("A".into()),0));
    let mut p=program(function("main",Type::int(),vec![local("s",Type::Struct("B".into()),1)],vec![SirStmt::Let{slot:0,init:SirExpr::StructLit{slot:0,fields:vec![SirExpr::Int(0)]}},ret(SirExpr::Call{func_name:"callee".into(),args:vec![SirExpr::Var(0)]})]));
    p.funcs.push(callee);for name in ["A","B"]{p.structs.push(StructDef{span:Span::new(0,0),name:name.into(),fields:vec![("x".into(),Type::int())]});}bad(&p,"nominal");
    let immutable=Type::Slice{elem:Box::new(Type::int()),mutable:false};let mutable=Type::Slice{elem:Box::new(Type::int()),mutable:true};
    let mut caller=function("caller",Type::int(),vec![local("s",immutable.clone(),2)],vec![ret(SirExpr::Call{func_name:"callee".into(),args:vec![SirExpr::Var(0)]})]);caller.params.push(("s".into(),immutable,0));
    let mut callee=function("callee",Type::int(),vec![local("s",mutable.clone(),2)],vec![ret(SirExpr::Int(0))]);callee.params.push(("s".into(),mutable,0));
    let mut p=program(caller);p.funcs.push(callee);bad(&p,"mutability");
}
#[test]
fn metadata_cycles_unknown_types_widths_and_overflow_fail_closed(){
    let base=program(function("main",Type::int(),vec![],vec![ret(SirExpr::Int(0))]));
    let mut p=base.clone();p.structs.push(StructDef{span:Span::new(0,0),name:"S".into(),fields:vec![("s".into(),Type::Struct("S".into()))]});bad(&p,"cyclic");
    for ty in [Type::Struct("missing".into()),Type::Enum("missing".into()),Type::BitInt{signed:false,bits:0},Type::Array(Box::new(Type::int()),usize::MAX)]{
        let mut p=base.clone();p.funcs[0].locals.push(local("bad",ty,1));bad(&p,"");
    }
    let mut p=base.clone();p.funcs[0].locals.push(local("short",Type::Str,1));bad(&p,"storage smaller");
    let mut p=base;p.funcs[0].locals.push(local("retired",Type::int(),0));p.funcs[0].body[0]=ret(SirExpr::Var(0));bad(&p,"retired");
}
#[test]
fn future_result_metadata_obeys_layout_limits_and_linear_field_guards(){
    use golda::sir_verify::{verify_program_with_limits,VerificationLimits};
    let base=program(function("main",Type::int(),vec![],vec![ret(SirExpr::Int(0))]));
    let future=|inner|Type::Future(Box::new(inner),FuturePhase::Pending);
    let mut valid=base.clone();valid.funcs[0].locals.push(local("future",future(Type::int()),1));
    verify_program(&valid).unwrap();
    for inner in [Type::BitInt{signed:false,bits:0},Type::Struct("missing".into()),Type::Enum("missing".into())] {
        let mut p=base.clone();p.funcs[0].locals.push(local("future",future(inner),1));bad(&p,"");
    }
    let mut nested=Type::int();for _ in 0..20{nested=future(nested);}
    let mut p=base.clone();p.funcs[0].locals.push(local("nested",nested,1));
    let e=verify_program_with_limits(&p,VerificationLimits{max_nodes:1000,max_depth:8}).expect_err("future nesting bypassed metadata depth limit");
    assert!(e.title.contains("type metadata nesting limit"),"{e:?}");
    let mut cyclic=base.clone();cyclic.structs.push(StructDef{span:Span::new(0,0),name:"S".into(),fields:vec![("f".into(),future(Type::Struct("S".into())))]});
    bad(&cyclic,"cyclic");
    let future_ty=Type::Future(Box::new(Type::int()),FuturePhase::Scheduled);
    let mut field=program(function("main",Type::int(),vec![local("s",Type::Struct("S".into()),1)],vec![
        SirStmt::Expr(stdcall(StdFn::SchedFree,vec![SirExpr::FieldLoad{base_slot:0,offset_slots:0}])),
        ret(SirExpr::Int(0)),
    ]));
    field.funcs[0].params.push(("s".into(),Type::Struct("S".into()),0));
    field.structs.push(StructDef{span:Span::new(0,0),name:"S".into(),fields:vec![("owner".into(),future_ty)]});
    verify_program(&field).unwrap();
    let mut array=base;array.funcs[0].locals.push(local("owners",Type::Array(Box::new(future(Type::int())),2),2));
    bad(&array,"linear resource elements");
}
#[test]
fn channel_payload_metadata_is_checked_and_bounded(){
    use golda::sir_verify::{verify_program_with_limits,VerificationLimits};
    let base=program(function("main",Type::int(),vec![],vec![ret(SirExpr::Int(0))]));
    let channel=|inner|Type::Chan(Box::new(inner),ChanPhase::Open);
    let mut valid=base.clone();valid.funcs[0].locals.push(local("channel",channel(Type::int()),1));verify_program(&valid).unwrap();
    for inner in [Type::BitInt{signed:false,bits:0},Type::Struct("missing".into()),Type::Enum("missing".into())] {
        let mut p=base.clone();p.funcs[0].locals.push(local("channel",channel(inner),1));bad(&p,"");
    }
    let mut nested=Type::int();for _ in 0..20{nested=channel(nested);}
    let mut p=base.clone();p.funcs[0].locals.push(local("nested",nested,1));
    let e=verify_program_with_limits(&p,VerificationLimits{max_nodes:1000,max_depth:8}).expect_err("channel nesting bypassed metadata depth limit");
    assert!(e.title.contains("type metadata nesting limit"),"{e:?}");
    let mut cyclic=base;cyclic.structs.push(StructDef{span:Span::new(0,0),name:"S".into(),fields:vec![("c".into(),channel(Type::Struct("S".into())))]});bad(&cyclic,"cyclic");
}
fn escaping(raw:bool)->CompiledProgram{
    let slice=Type::Slice{elem:Box::new(Type::int()),mutable:false};
    let view=stdcall(StdFn::SliceFromArray,vec![SirExpr::Var(0),SirExpr::Int(2)]);
    let result=if raw{stdcall(StdFn::FatPtrMake,vec![stdcall(StdFn::FatPtrRawPtr,vec![view]),SirExpr::Int(2)])}else{view};
    program(function("bad",slice,vec![local("stack",array(),2)],vec![SirStmt::Let{slot:0,init:SirExpr::ArrayRepeat{slot:0,val:Box::new(SirExpr::Int(0)),len:2}},ret(result)]))
}
#[test]
fn local_frame_escape_is_rejected_after_raw_fat_pointer_lowering(){
    bad(&escaping(false),"regions");bad(&escaping(true),"regions");
}
#[test]
fn interprocedural_return_origins_reach_the_caller(){
    let mut p=escaping(false);p.funcs[0].name="main".into();
    let slice=p.funcs[0].ret_ty.clone();let mut identity=function("id",slice.clone(),vec![local("arg",slice.clone(),2)],vec![ret(SirExpr::Var(0))]);identity.params.push(("arg".into(),slice,0));
    let SirStmt::Return(Some(e))=p.funcs[0].body.pop().unwrap() else{unreachable!()};
    p.funcs[0].body.push(ret(SirExpr::Call{func_name:"id".into(),args:vec![e]}));p.funcs.push(identity);bad(&p,"regions");
}
#[test]
fn caller_borrow_and_local_slice_length_are_accepted(){
    let slice=Type::Slice{elem:Box::new(Type::int()),mutable:false};let mut f=function("borrow",slice.clone(),vec![local("s",slice.clone(),2)],vec![ret(SirExpr::Var(0))]);f.params.push(("s".into(),slice,0));verify_program(&program(f)).unwrap();
    let mut p=escaping(false);p.funcs[0].ret_ty=Type::int();let SirStmt::Return(Some(e))=p.funcs[0].body.pop().unwrap() else{unreachable!()};p.funcs[0].body.push(ret(stdcall(StdFn::SliceLen,vec![e])));verify_program(&p).unwrap();
}
#[test]
fn immutable_slice_store_and_mismatched_element_descriptor_fail(){
    let slice=Type::Slice{elem:Box::new(Type::int()),mutable:false};let mut f=function("f",Type::Void,vec![local("s",slice.clone(),2)],vec![SirStmt::Expr(stdcall(StdFn::SliceSet{elem_size:8,is_f32:false},vec![SirExpr::Var(0),SirExpr::Int(0),SirExpr::Int(1)]))]);f.params.push(("s".into(),slice,0));bad(&program(f),"immutable");
}

#[test]
fn partial_vector_loop_does_not_initialize_unwritten_storage(){
    let mut p=program(function("main",Type::int(),vec![local("dst",array(),2),local("src",array(),2)],vec![
        SirStmt::Let{slot:1,init:SirExpr::ArrayRepeat{slot:1,val:Box::new(SirExpr::Int(0)),len:2}},
        SirStmt::SimdVecLoop{kind:VecLoopKind::CopyFillI64,dst_slot:0,src_a:1,src_b:None,len:1,non_temporal:false},
        ret(SirExpr::Index{base_slot:0,idx:Box::new(SirExpr::Int(1)),elem_size:8}),
    ]));bad(&p,"initialization");
    let SirStmt::SimdVecLoop{len,..}=&mut p.funcs[0].body[1] else{unreachable!()};*len=2;verify_program(&p).unwrap();
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn two_word_call_abi_comes_from_callee_not_expression_syntax(){
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let mut p=golda::compile_to_sir_with_tier("fn f(s: str, x: int) -> int { return s.len() + x }\nfn main() -> int { return f(\"ok\", 7) }",OptTier::O0).unwrap();
    p.strings=vec!["ok".into(),"wrong".into()];
    let f=p.funcs.iter_mut().find(|f|f.name=="main").unwrap();
    f.body=vec![ret(SirExpr::Call{func_name:"f".into(),args:vec![SirExpr::Select{cond:Box::new(SirExpr::Bool(true)),then_val:Box::new(SirExpr::StrId(0)),else_val:Box::new(SirExpr::StrId(1))},SirExpr::Int(7)]})];
    let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).unwrap();
    let dir=std::env::temp_dir().join(format!("golda_p4_abi_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");
    std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;
    'golda_spawn_15: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(r)=>{result=Some(r);break 'golda_spawn_15;},Err(e)=>panic!("{e}")
    }
}
    let _=std::fs::remove_dir_all(dir);assert_eq!(result.unwrap().status.code(),Some(9));
}

#[path = "support/spawn.rs"]
mod spawn;
