#![forbid(unsafe_code)]
//! Storage encodings are not scalar register classes. Corrupt-IR tests for
//! typed aggregate/slice boundaries; not a whole pointer-provenance proof.
use golda::{ast::*,sir_verify::verify_program,span::Span,stdlib::StdFn};
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr {SirExpr::StdCall {func,args}}
fn v(slot:usize)->SirExpr {SirExpr::Var(slot)}
fn i(n:i64)->SirExpr {SirExpr::Int(n)}
fn ret(e:SirExpr)->SirStmt {SirStmt::Return(Some(e))}
fn local(ty:Type,words:usize)->LocalSlot {LocalSlot {name:"x".into(),ty,qword_count:words}}
fn f(name:&str,ty:Type,locals:Vec<LocalSlot>,body:Vec<SirStmt>)->SirFunc {SirFunc {name:name.into(),params:vec![],ret_ty:ty,is_pure:false,is_async:false,locals,body,span:Span::new(0,0)}}
fn p(f:SirFunc)->CompiledProgram {CompiledProgram {funcs:vec![f],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
fn slice(elem:Type,mutable:bool)->Type {Type::Slice {elem:Box::new(elem),mutable}}
fn param(name:&str,ty:Type,result:Type,body:Vec<SirStmt>)->SirFunc {let mut out=f(name,result,vec![local(ty.clone(),2)],body);out.params.push(("x".into(),ty,0));out}
fn good(p:&CompiledProgram) {verify_program(p).unwrap();}
fn bad(p:&CompiledProgram,part:&str) {let e=verify_program(p).expect_err("incompatible storage accepted");assert_eq!(e.code,"E0901");assert!(e.title.contains(part),"{} (expected {part})",e.title);}
#[test]
fn independent_storage_encoding_matrix_at_returns_and_calls() {
    // Tuple keys are an independent expected-encoding catalogue, not produced
    // by the verifier's compatibility/type-normalization routines.
    let mut types=vec![(Type::int(),(0,64,true)),(Type::F32,(1,32,false)),(Type::float(),(1,64,false)),(Type::Bool,(2,1,false))];
    for bits in 1..=64 {for signed in [false,true] {types.push((Type::BitInt {signed,bits},(0,bits,signed)));}}
    // 132^2 * 2 = 34,848 complete-verifier comparisons.
    for (a,ak) in &types {for (b,bk) in &types {
        let source=slice(a.clone(),false);let target=slice(b.clone(),false);
        let returned=p(param("id",source.clone(),target.clone(),vec![ret(v(0))]));
        let mut called=p(param("caller",source,Type::int(),vec![ret(SirExpr::Call {func_name:"callee".into(),args:vec![v(0)]})]));
        called.funcs.push(param("callee",target,Type::int(),vec![ret(i(0))]));
        for test in [&returned,&called] {if ak==bk {good(test)} else {bad(test,"storage element")}}
    }}
}
#[test]
fn nested_arrays_cannot_change_element_width_at_storage_boundaries() {
    let a=Type::Array(Box::new(Type::Array(Box::new(Type::BitInt {signed:false,bits:8}),2)),2);
    let b=Type::Array(Box::new(Type::Array(Box::new(Type::BitInt {signed:false,bits:64}),2)),2);
    let mut test=p(param("nested",a.clone(),b,vec![ret(v(0))]));
    test.funcs[0].locals[0].qword_count=4;
    bad(&test,"storage element");test.funcs[0].ret_ty=a;good(&test);
}
#[test]
fn storage_layout_is_checked_on_assign_field_tail_and_select_edges() {
    let a=slice(Type::BitInt {signed:false,bits:8},false);let b=slice(Type::BitInt {signed:false,bits:64},false);
    let mut assign=param("assign",a.clone(),Type::int(),vec![SirStmt::Let {slot:1,init:v(0)},ret(i(0))]);
    assign.locals.push(local(b.clone(),2));bad(&p(assign),"storage element");
    let mut field=param("field",a.clone(),Type::int(),vec![SirStmt::FieldAssign {base_slot:1,offset_slots:0,val:v(0)},ret(i(0))]);
    field.locals.push(local(Type::Struct("S".into()),1));let mut test=p(field);
    test.structs.push(StructDef {name:"S".into(),span:Span::new(0,0),fields:vec![("s".into(),b.clone())]});bad(&test,"storage element");
    let mut tail=param("tail",a.clone(),Type::int(),vec![SirStmt::TailCallSelf {args:vec![v(1),v(0)]}]);
    tail.locals.push(local(b.clone(),2));tail.params.push(("y".into(),b.clone(),1));bad(&p(tail),"storage element");
    let mut select=param("select",a,Type::int(),vec![SirStmt::Expr(SirExpr::Select {cond:Box::new(SirExpr::Bool(true)),then_val:Box::new(v(0)),else_val:Box::new(v(1))}),ret(i(0))]);
    select.locals.push(local(b.clone(),2));select.params.push(("y".into(),b,1));bad(&p(select),"storage element");
}
#[test]
fn mutability_downgrade_is_not_nested_storage_covariance() {
    let mutable=slice(Type::int(),true);let immutable=slice(Type::int(),false);
    good(&p(param("downgrade",mutable.clone(),immutable.clone(),vec![ret(v(0))])));
    bad(&p(param("upgrade",immutable.clone(),mutable.clone(),vec![ret(v(0))])),"mutability");
    // Rebinding an element of a mutable slice-of-slices would invalidate a
    // covariant interpretation of its stored fat-pointer words.
    bad(&p(param("nested",slice(mutable,true),slice(immutable,true),vec![ret(v(0))])),"storage element");
}
fn typed_access(elem:Type,func:StdFn)->CompiledProgram {p(param("read",slice(elem,false),Type::int(),vec![SirStmt::Expr(c(func,vec![v(0),i(0)])),ret(i(0))]))}
#[test]
fn integer_load_and_sum_descriptors_require_exact_signedness_and_width() {
    for bits in 1..=64 {for signed in [false,true] {
        let elem=Type::BitInt {signed,bits};let size=bits.div_ceil(8).next_power_of_two();
        for sum in [false,true] {
            for (s,b,valid) in [(signed,bits,true),(!signed,bits,false),(signed,if bits==1 {2} else {bits-1},false)] {
                let func=if sum {StdFn::SliceSum {elem_size:size,signed:s,bits:b}} else {StdFn::SliceGet {elem_size:size,signed:s,bits:b,is_f32:false}};
                let mut test=typed_access(elem.clone(),func);
                if sum {let SirStmt::Expr(SirExpr::StdCall {args,..})=&mut test.funcs[0].body[0] else {unreachable!()};args.pop();}
                if valid {good(&test)} else {bad(&test,"descriptor")}
            }
        }
    }}
}
#[test]
fn subslice_stride_cannot_reinterpret_typed_storage() {
    for (elem,size) in [(Type::BitInt {signed:false,bits:8},1),(Type::BitInt {signed:true,bits:23},4),(Type::F32,4),(Type::float(),8)] {
        for stride in [1,2,4,8] {
            let test=p(param("sub",slice(elem.clone(),false),Type::int(),vec![SirStmt::Expr(c(StdFn::SliceSubslice {elem_size:stride},vec![v(0),i(0),i(1)])),ret(i(0))]));
            if size==stride {good(&test)} else {bad(&test,"subslice descriptor")}
        }
    }
}
#[test]
fn f32_load_flag_and_noninteger_sum_cannot_lie_about_encoding() {
    for (elem,size) in [(Type::F32,4),(Type::float(),8),(Type::Bool,8)] {
        let is_f32=elem==Type::F32;
        let correct=typed_access(elem.clone(),StdFn::SliceGet {elem_size:size,signed:false,bits:64,is_f32});good(&correct);
        if size==4 {bad(&typed_access(elem.clone(),StdFn::SliceGet {elem_size:size,signed:false,bits:32,is_f32:false}),"float encoding");}
        let sum=p(param("sum",slice(elem,false),Type::int(),vec![ret(c(StdFn::SliceSum {elem_size:size,signed:false,bits:32},vec![v(0)]))]));
        bad(&sum,if is_f32 {"float encoding"} else {"integer element"});
    }
}
fn array_view(expr:SirExpr,len:SirExpr)->SirExpr {c(StdFn::SliceFromArray,vec![expr,len])}
fn array_program(view:SirExpr)->CompiledProgram {p(f("main",Type::int(),vec![local(Type::Array(Box::new(Type::int()),2),2)],vec![SirStmt::Let {slot:0,init:SirExpr::ArrayRepeat {slot:0,val:Box::new(i(7)),len:2}},ret(c(StdFn::SliceLen,vec![view]))]))}
#[test]
fn array_view_extent_and_address_shape_match_what_emitter_evaluates() {
    good(&array_program(array_view(v(0),i(2))));
    for len in [i(-1),i(1),i(3),c(StdFn::BlackBox,vec![i(2)])] {bad(&array_program(array_view(v(0),len)),"extent");}
    let select=SirExpr::Select {cond:Box::new(SirExpr::Bool(true)),then_val:Box::new(v(0)),else_val:Box::new(v(0))};
    bad(&array_program(array_view(select,i(2))),"address operand");
    let repeat=SirExpr::ArrayRepeat {slot:0,val:Box::new(i(7)),len:2};good(&array_program(array_view(repeat,i(2))));
}
#[test]
fn scalar_register_compatibility_remains_separate_from_storage() {
    let mut source=f("scalar",Type::BitInt {signed:false,bits:8},vec![],vec![ret(i(7))]);good(&p(source.clone()));
    source.ret_ty=Type::Int(Interval::range(0,1));
    assert_eq!(golda::sir_verify::verify_program(&p(source.clone())).unwrap_err().code,"E0901");
    source.body=vec![ret(i(1))];good(&p(source)); // Same GPR class, independently valid value.
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_array_repeat_view_is_not_a_null_pointer_fallback() {
    use std::{os::unix::fs::PermissionsExt,process::Command};
    let repeat=SirExpr::ArrayRepeat {slot:0,val:Box::new(i(7)),len:2};
    let mut test=array_program(array_view(repeat,i(2)));
    let SirStmt::Return(Some(SirExpr::StdCall {args,..}))=test.funcs[0].body.pop().unwrap() else {unreachable!()};
    test.funcs[0].body.push(ret(c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![args[0].clone(),i(1)])));
    let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary(&test,TargetOs::LinuxX86_64).unwrap();
    let dir=std::env::temp_dir().join(format!("golda_p4_layout_{}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("repeat");
    std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;
    'golda_spawn_22: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path)))  {

        Ok(r)=>{result=Some(r);break 'golda_spawn_22;},Err(e)=>panic!("{e}"),

    }
}
    std::fs::remove_dir_all(dir).unwrap();assert_eq!(result.unwrap().status.code(),Some(7));
}

#[path = "support/spawn.rs"]
mod spawn;
