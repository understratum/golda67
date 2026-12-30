#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::{verify_program,verify_target},span::Span,stdlib::StdFn};
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn e(x:SirExpr)->SirStmt{SirStmt::Expr(x)}
fn ret(x:SirExpr)->SirStmt{SirStmt::Return(Some(x))}
fn bind(slot:usize,init:SirExpr)->SirStmt{SirStmt::Let {slot,init}}
fn out()->Type{Type::Sret("S".into())}
fn st()->Type{Type::Struct("S".into())}
fn field(slot:usize,index:usize)->SirExpr{SirExpr::FieldLoad {base_slot:slot,offset_slots:index}}
fn borrow(slot:usize)->SirExpr{c(StdFn::SretBorrow,vec![v(slot)])}
fn store(slot:usize,index:usize,x:SirExpr)->SirStmt{e(c(StdFn::SretStore {field:index},vec![v(slot),x]))}
fn call(name:&str,args:Vec<SirExpr>)->SirExpr{SirExpr::Call {func_name:name.into(),args}}
fn fun(name:&str,types:Vec<Type>,params:usize,body:Vec<SirStmt>,fields:usize)->SirFunc{
    let locals:Vec<_>=types.into_iter().enumerate().map(|(slot,ty)|LocalSlot {name:format!("v{slot}"),qword_count:if matches!(ty,Type::Struct(_)){fields.max(1)}else{ty.byte_size(&[]).div_ceil(8).max(1)},ty}).collect();
    SirFunc {name:name.into(),params:locals.iter().take(params).enumerate().map(|(s,l)|(l.name.clone(),l.ty.clone(),s)).collect(),ret_ty:Type::int(),locals,body,is_pure:false,is_async:false,span:Span::new(0,0)}
}
fn program(fields:Vec<Type>,funcs:Vec<SirFunc>)->CompiledProgram{CompiledProgram {funcs,strings:vec!["hello".into()],structs:vec![StructDef {name:"S".into(),fields:fields.into_iter().enumerate().map(|(n,t)|(format!("f{n}"),t)).collect(),span:Span::new(0,0)}],enums:vec![],report:SuperoptReport::default()}}
fn good(p:&CompiledProgram){verify_program(p).unwrap();for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64]{verify_target(p,target).unwrap();}}
fn bad(p:&CompiledProgram){assert_eq!(verify_program(p).unwrap_err().code,"E0901");}
fn lanes(view:Type)->Vec<Type>{vec![Type::AbiWord {view:Box::new(view.clone()),lane:0},Type::AbiWord {view:Box::new(view),lane:1}]}
fn ptr(x:SirExpr)->SirExpr{c(StdFn::FatPtrRawPtr,vec![x])}
fn len(x:SirExpr)->SirExpr{c(StdFn::FatPtrRawLen,vec![x])}
#[test]
fn nominal_output_initializes_all_typed_fields_without_zero_prefill(){
    let work=fun("work",vec![out()],1,vec![store(0,0,SirExpr::Bool(true)),store(0,1,SirExpr::FloatBits(2.5f64.to_bits())),store(0,2,i(42)),ret(i(0))],3);
    let main=fun("main",vec![st()],0,vec![e(call("work",vec![borrow(0)])),ret(field(0,2))],3);
    let mut p=program(vec![Type::Bool,Type::Float(0),Type::int()],vec![main,work]);good(&p);
    p.funcs[1].body.remove(1);bad(&p);
}
#[test]
fn erased_int_slice_cannot_be_substituted_for_nominal_output(){
    let work=fun("work",vec![out()],1,vec![store(0,0,i(42)),ret(i(0))],1);
    let main=fun("main",vec![Type::Array(Box::new(Type::int()),1)],0,vec![e(call("work",vec![c(StdFn::SliceFromArray,vec![v(0),i(1)])])),ret(i(0))],1);
    bad(&program(vec![Type::int()],vec![main,work]));
}
#[test]
fn same_sized_different_nominal_output_schema_is_not_compatible(){
    let work=fun("work",vec![out()],1,vec![store(0,0,i(42)),ret(i(0))],1);
    let main=fun("main",vec![Type::Struct("Other".into())],0,vec![e(call("work",vec![borrow(0)])),ret(i(0))],1);
    let mut p=program(vec![Type::int()],vec![main,work]);p.structs.push(StructDef {name:"Other".into(),fields:vec![("x".into(),Type::int())],span:Span::new(0,0)});bad(&p);
}
#[test]
fn typed_output_rejects_wrong_encoding_out_of_schema_fields_and_missing_branch_writes(){
    for body in [vec![store(0,0,i(1)),ret(i(0))],vec![store(0,1,SirExpr::Bool(true)),ret(i(0))],vec![SirStmt::If {cond:SirExpr::Bool(true),then_body:vec![store(0,0,SirExpr::Bool(true))],else_body:vec![]},ret(i(0))]]{
        bad(&program(vec![Type::Bool],vec![fun("work",vec![out()],1,body,1)]));
    }
}
#[test]
fn output_parameter_cannot_be_rebound_to_discharge_another_object(){
    let work=fun("work",vec![out(),out()],2,vec![SirStmt::Assign {slot:0,val:v(1)},store(0,0,i(7)),ret(i(0))],1);
    bad(&program(vec![Type::int()],vec![work]));
}
#[test]
fn output_capability_cannot_escape_or_be_embedded_in_storage(){
    let mut work=fun("work",vec![out()],1,vec![ret(v(0))],1);work.ret_ty=out();bad(&program(vec![Type::int()],vec![work]));
    bad(&program(vec![out()],vec![fun("main",vec![],0,vec![ret(i(0))],1)]));
    bad(&program(vec![Type::int()],vec![fun("main",vec![Type::Array(Box::new(out()),1)],0,vec![ret(i(0))],1)]));
}
#[test]
fn pointer_lane_type_and_pair_order_are_independently_checked(){
    let fields=lanes(Type::Str);
    let main=fun("main",vec![st()],0,vec![bind(0,SirExpr::StructLit {slot:0,fields:vec![ptr(SirExpr::StrId(0)),len(SirExpr::StrId(0))]}),ret(i(0))],2);
    let mut p=program(fields,vec![main]);good(&p);
    p.funcs[0].body[0]=bind(0,SirExpr::StructLit {slot:0,fields:vec![i(123),i(5)]});bad(&p);
    p.structs[0].fields.swap(0,1);bad(&p);
}
#[test]
fn a_typed_output_checks_pointer_length_relation_not_just_lane_labels(){
    let work=fun("work",vec![Type::Str,Type::int(),out()],3,vec![store(2,0,ptr(v(0))),store(2,1,i(999)),ret(i(0))],2);
    bad(&program(lanes(Type::Str),vec![work]));
    let work=fun("work",vec![Type::Str,out()],2,vec![store(1,0,ptr(v(0))),store(1,1,len(v(0))),ret(i(0))],2);
    let main=fun("main",vec![st(),Type::Str],0,vec![e(call("work",vec![SirExpr::StrId(0),borrow(0)])),bind(1,c(StdFn::FatPtrMake,vec![field(0,0),field(0,1)])),ret(c(StdFn::StrLen,vec![v(1)]))],2);
    good(&program(lanes(Type::Str),vec![main,work]));
}
#[test]
fn unrelated_scalar_field_remains_readable_after_sibling_loan_is_invalidated(){
    let raw=ptr(c(StdFn::SliceFromBuf,vec![v(0),i(1)]));
    let body=vec![bind(0,c(StdFn::AllocBuf,vec![i(1)])),bind(1,SirExpr::StructLit {slot:1,fields:vec![raw,i(42)]}),e(c(StdFn::FreeBuf,vec![v(0)])),ret(field(1,1))];
    let main=fun("main",vec![Type::OwnedBuf,st()],0,body,2);let mut p=program(vec![Type::int(),Type::int()],vec![main]);good(&p);
    p.funcs[0].body[3]=ret(field(1,0));bad(&p);
}
#[test]
fn overwritten_field_is_strong_but_other_field_loans_are_not_erased(){
    let raw=ptr(c(StdFn::SliceFromBuf,vec![v(0),i(1)]));
    let main=fun("main",vec![Type::OwnedBuf,st()],0,vec![bind(0,c(StdFn::AllocBuf,vec![i(1)])),bind(1,SirExpr::StructLit {slot:1,fields:vec![raw.clone(),raw]}),SirStmt::FieldAssign {base_slot:1,offset_slots:0,val:i(42)},e(c(StdFn::FreeBuf,vec![v(0)])),e(field(1,0)),ret(i(42))],2);
    let mut p=program(vec![Type::int(),Type::int()],vec![main]);good(&p);p.funcs[0].body[4]=e(field(1,1));bad(&p);
}
#[test]
fn nested_output_effect_cannot_initialize_a_sibling_read_in_one_backend_order_only(){
    let work=fun("work",vec![out()],1,vec![store(0,0,i(42)),ret(i(0))],1);
    let nested=SirExpr::Binary {op:BinOp::Add,lhs:Box::new(call("work",vec![borrow(0)])),rhs:Box::new(field(0,0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
    bad(&program(vec![Type::int()],vec![fun("main",vec![st()],0,vec![ret(nested)],1),work]));
}
#[test]
fn empty_nominal_output_has_zero_payload_not_one_word_of_frame_padding(){
    let work=fun("work",vec![out()],1,vec![ret(i(0))],0);
    let main=fun("main",vec![st()],0,vec![e(call("work",vec![borrow(0)])),ret(i(42))],0);
    good(&program(vec![],vec![main,work]));
}
#[test]
fn exact_integer_output_tree_oracle_matches_independent_rust_values(){
    for seed in 0i64..64{
        let expected=seed.wrapping_mul(17).wrapping_sub(9);
        let work=fun("work",vec![Type::int(),out()],2,vec![store(1,0,v(0)),ret(i(0))],1);
        let main=fun("main",vec![st()],0,vec![e(call("work",vec![i(expected),borrow(0)])),ret(field(0,0))],1);
        let p=program(vec![Type::int()],vec![main,work]);good(&p);
        let result=golda::trust::eval_sir_program(&p,10_000);assert!(!result.halted_by_fuel);assert_eq!(result.return_code,expected);
    }
}
#[test]
fn two_well_typed_but_unrelated_unknown_view_lanes_do_not_prove_an_output_pair(){
    let work=fun("work",vec![Type::Str,Type::Str,out()],3,vec![store(2,0,ptr(v(0))),store(2,1,len(v(1))),ret(i(0))],2);
    bad(&program(lanes(Type::Str),vec![work]));
}
#[test]
fn aggregate_packing_rejects_a_length_from_a_larger_unrelated_string(){
    let main=fun("main",vec![st()],0,vec![bind(0,SirExpr::StructLit {slot:0,fields:vec![ptr(SirExpr::StrId(0)),len(SirExpr::StrId(1))]}),ret(i(0))],2);
    let mut p=program(lanes(Type::Str),vec![main]);p.strings=vec!["a".into(),"much longer".into()];bad(&p);
}
#[test]
fn flattened_call_arguments_must_satisfy_the_paired_entry_contract(){
    let fields=lanes(Type::Str);
    let work=fun("work",fields.clone(),2,vec![ret(i(0))],2);
    let main=fun("main",vec![],0,vec![e(call("work",vec![ptr(SirExpr::StrId(0)),len(SirExpr::StrId(1))])),ret(i(0))],2);
    let mut p=program(fields,vec![main,work]);p.strings=vec!["a".into(),"much longer".into()];bad(&p);
}
#[test]
fn an_integer_parameter_is_not_an_erased_external_pointer_certificate(){
    let forged=c(StdFn::FatPtrMake,vec![v(0),i(1)]);
    let work=fun("forge",vec![Type::int()],1,vec![ret(c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![forged,i(0)]))],1);
    bad(&program(vec![Type::int()],vec![work]));
}
#[test]
fn typed_view_return_postcondition_requires_an_explicit_checked_return(){
    for ty in [Type::Str,Type::Slice {elem:Box::new(Type::int()),mutable:false},Type::Ref(Box::new(Type::int())),Type::OwnedBuf]{
        let mut work=fun("work",vec![],0,vec![],1);work.ret_ty=ty;bad(&program(vec![Type::int()],vec![work]));
    }
}
#[test]
fn erased_integer_roundtrip_cannot_change_a_shared_referent_encoding(){
    let identity=fun("identity",vec![Type::int()],1,vec![ret(v(0))],2);
    let erased=c(StdFn::FatPtrMake,vec![v(2),i(1)]);
    let work=fun("work",vec![Type::Ref(Box::new(Type::Float(0))),st(),Type::int()],1,vec![bind(2,call("identity",vec![ptr(v(0))])),bind(1,SirExpr::StructLit {slot:1,fields:vec![ptr(erased.clone()),len(erased)]}),ret(i(0))],2);
    let diagnostic=verify_program(&program(lanes(Type::Ref(Box::new(Type::int()))),vec![work,identity])).unwrap_err();assert!(diagnostic.title.contains("referent encoding"),"{diagnostic:?}");
}
#[test]
fn opaque_heap_word_is_not_a_typed_shared_bool_referent_certificate(){
    let view=c(StdFn::SliceFromBuf,vec![v(0),i(1)]);
    let work=fun("work",vec![Type::OwnedBuf,st(),Type::int()],1,vec![bind(2,ptr(view)),bind(1,SirExpr::StructLit {slot:1,fields:vec![ptr(c(StdFn::FatPtrMake,vec![v(2),i(1)])),len(c(StdFn::FatPtrMake,vec![v(2),i(1)]))]}),e(c(StdFn::FreeBuf,vec![v(0)])),ret(i(0))],2);
    let diagnostic=verify_program(&program(lanes(Type::Ref(Box::new(Type::Bool))),vec![work])).unwrap_err();assert!(diagnostic.title.contains("referent encoding"),"{diagnostic:?}");
}
#[test]
fn inactive_null_reference_pair_cannot_be_dereferenced_as_an_active_referent(){
    let read=c(StdFn::SharedRead {kind:golda::stdlib::RefKind::Int},vec![c(StdFn::FatPtrMake,vec![field(0,0),field(0,1)])]);
    let main=fun("main",vec![st()],0,vec![bind(0,SirExpr::StructLit {slot:0,fields:vec![i(0),i(0)]}),ret(read)],2);
    let diagnostic=verify_program(&program(lanes(Type::Ref(Box::new(Type::int()))),vec![main])).unwrap_err();assert!(diagnostic.title.contains("complete scalar referent"),"{diagnostic:?}");
}
#[test]
fn multiple_outputs_require_disjoint_actual_backing_objects(){
    let work=fun("work",vec![out(),out()],2,vec![store(0,0,i(7)),store(1,0,i(42)),ret(i(0))],1);
    for alias in [false,true]{
        let main=fun("main",vec![st(),st()],0,vec![e(call("work",vec![borrow(0),borrow(if alias{0}else{1})])),ret(i(0))],1);
        let q=program(vec![Type::int()],vec![main,work.clone()]);if alias{let diagnostic=verify_program(&q).unwrap_err();assert!(diagnostic.title.contains("overlapping output"),"{diagnostic:?}");}else{good(&q)}
    }
}
#[test]
fn guarded_output_fields_keep_their_actual_origins_not_the_union_of_all_inputs(){
    let ro=Type::Slice {elem:Box::new(Type::int()),mutable:false};
    let stores=vec![store(3,0,ptr(v(0))),store(3,1,len(v(0)))];
    let work=fun("work",vec![ro.clone(),ro.clone(),Type::Bool,out()],4,vec![SirStmt::If {cond:v(2),then_body:stores.clone(),else_body:stores},ret(i(0))],2);
    let view=|s|c(StdFn::SliceFromBuf,vec![v(s),i(2)]);
    for retired in 0..2{
        let unpack=c(StdFn::FatPtrMake,vec![field(2,0),field(2,1)]);
        let main=fun("main",vec![Type::OwnedBuf,Type::OwnedBuf,st()],0,vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,c(StdFn::AllocBuf,vec![i(2)])),e(call("work",vec![view(0),view(1),SirExpr::Bool(true),borrow(2)])),e(c(StdFn::FreeBuf,vec![v(retired)])),e(c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![unpack,i(0)])),e(c(StdFn::FreeBuf,vec![v(1-retired)])),ret(i(0))],2);
        let q=program(lanes(ro.clone()),vec![main,work.clone()]);if retired==0{bad(&q)}else{good(&q)}
    }
}
#[test]
fn intermediate_nominal_output_storage_preserves_each_view_source(){
    let ro=Type::Slice {elem:Box::new(Type::int()),mutable:false};
    let inner=fun("inner",vec![ro.clone(),out()],2,vec![store(1,0,ptr(v(0))),store(1,1,len(v(0))),ret(i(0))],2);
    let work=fun("work",vec![ro.clone(),ro.clone(),out(),st()],3,vec![e(call("inner",vec![v(0),borrow(3)])),store(2,0,field(3,0)),store(2,1,field(3,1)),ret(i(0))],2);
    let view=|s|c(StdFn::SliceFromBuf,vec![v(s),i(2)]);
    let read=c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![c(StdFn::FatPtrMake,vec![field(2,0),field(2,1)]),i(0)]);
    let main=fun("main",vec![Type::OwnedBuf,Type::OwnedBuf,st()],0,vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,c(StdFn::AllocBuf,vec![i(2)])),e(call("work",vec![view(0),view(1),borrow(2)])),e(c(StdFn::FreeBuf,vec![v(1)])),e(read),e(c(StdFn::FreeBuf,vec![v(0)])),ret(i(0))],2);
    good(&program(lanes(ro),vec![main,work,inner]));
}
#[test]
fn recursive_nominal_outputs_are_alpha_renamed_without_merging_input_origins(){
    let ro=Type::Slice {elem:Box::new(Type::int()),mutable:false};
    let work=fun("work",vec![ro.clone(),ro.clone(),Type::Bool,out(),st()],4,vec![SirStmt::If {cond:v(2),then_body:vec![store(3,0,ptr(v(0))),store(3,1,len(v(0))),ret(i(0))],else_body:vec![e(call("work",vec![v(0),v(1),v(2),borrow(4)])),store(3,0,field(4,0)),store(3,1,field(4,1)),ret(i(0))]}],2);
    let view=|s|c(StdFn::SliceFromBuf,vec![v(s),i(2)]);
    for retired in 0..2{
        let read=c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![c(StdFn::FatPtrMake,vec![field(2,0),field(2,1)]),i(0)]);
        let mut main=fun("main",vec![Type::OwnedBuf,Type::OwnedBuf,st(),Type::Bool],0,vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,c(StdFn::AllocBuf,vec![i(2)])),e(call("work",vec![view(0),view(1),v(3),borrow(2)])),e(c(StdFn::FreeBuf,vec![v(retired)])),e(read),e(c(StdFn::FreeBuf,vec![v(1-retired)])),ret(i(0))],2);main.params=vec![("flag".into(),Type::Bool,3)];
        let q=program(lanes(ro.clone()),vec![main,work.clone()]);if retired==0{bad(&q)}else{good(&q)}
    }
}
#[test]
fn revision_edits_cannot_reuse_a_guarded_output_origin_or_storage_schema_receipt(){
    use golda::verified::VerifiedRevision;
    let ro=Type::Slice {elem:Box::new(Type::int()),mutable:false};
    let work=fun("work",vec![ro.clone(),ro.clone(),Type::Bool,out()],4,vec![SirStmt::If {cond:v(2),then_body:vec![store(3,0,ptr(v(1))),store(3,1,len(v(1)))],else_body:vec![store(3,0,ptr(v(1))),store(3,1,len(v(1)))]},ret(i(0))],2);
    let view=|s|c(StdFn::SliceFromBuf,vec![v(s),i(2)]);
    let mut main=fun("main",vec![Type::OwnedBuf,Type::OwnedBuf,st(),Type::Bool],0,vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,c(StdFn::AllocBuf,vec![i(2)])),e(call("work",vec![view(0),view(1),v(3),borrow(2)])),e(c(StdFn::FreeBuf,vec![v(0)])),e(c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![c(StdFn::FatPtrMake,vec![field(2,0),field(2,1)]),i(0)])),e(c(StdFn::FreeBuf,vec![v(1)])),ret(i(0))],2);main.params=vec![("flag".into(),Type::Bool,3)];
    let base=VerifiedRevision::new(program(lanes(ro),vec![main,work])).unwrap();
    for schema_edit in [false,true]{
        // whole-program: the schema_edit arm changes structs[0] (outside any single function)
        let mut tx=base.edit();let candidate=tx.whole_program_mut();
        if schema_edit{candidate.structs[0].fields=lanes(Type::Str).into_iter().enumerate().map(|(i,t)|(format!("f{i}"),t)).collect();}
        else{let SirStmt::If {then_body,..}=&mut candidate.funcs[1].body[0]else{unreachable!()};*then_body=vec![store(3,0,ptr(v(0))),store(3,1,len(v(0)))];}
        bad(candidate);
        assert!(golda::codegen_x86_64::CodegenX86_64::emit_binary(candidate,TargetOs::LinuxX86_64).is_err());
        assert!(tx.commit().is_err());
        good(base.program());base.borrowed().for_target(TargetOs::LinuxX86_64).unwrap();
    }
}
#[test]
fn changing_numeric_recursion_keeps_precise_sret_origins_beyond_unfolding_depth(){
    let ro=Type::Slice {elem:Box::new(Type::int()),mutable:false};
    let bin=|op,a,b|SirExpr::Binary {op,lhs:Box::new(a),rhs:Box::new(b),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()};
    let work=fun("work",vec![ro.clone(),ro.clone(),Type::int(),out(),st()],4,vec![SirStmt::If {
        cond:bin(BinOp::Eq,v(2),i(0)),
        then_body:vec![store(3,0,ptr(v(0))),store(3,1,len(v(0))),ret(i(0))],
        else_body:vec![e(call("work",vec![v(0),v(1),bin(BinOp::Sub,v(2),i(1)),borrow(4)])),store(3,0,field(4,0)),store(3,1,field(4,1)),ret(i(0))],
    }],2);
    let view=|s|c(StdFn::SliceFromBuf,vec![v(s),i(2)]);
    for depth in [7,31,32,33,40,1000]{for retired in 0..2{
        let read=c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![c(StdFn::FatPtrMake,vec![field(2,0),field(2,1)]),i(0)]);
        let main=fun("main",vec![Type::OwnedBuf,Type::OwnedBuf,st()],0,vec![bind(0,c(StdFn::AllocBuf,vec![i(2)])),bind(1,c(StdFn::AllocBuf,vec![i(2)])),e(call("work",vec![view(0),view(1),i(depth),borrow(2)])),e(c(StdFn::FreeBuf,vec![v(retired)])),e(read),e(c(StdFn::FreeBuf,vec![v(1-retired)])),ret(i(0))],2);
        let q=program(lanes(ro.clone()),vec![main,work.clone()]);if retired==0{bad(&q)}else{
            good(&q);
            if depth<=40{assert_eq!(golda::memory_oracle::execute(&q,&[],Default::default()).unwrap().return_code,0);}
        }
    }}
}
