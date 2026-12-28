#![forbid(unsafe_code)]
use golda::{ast::*,span::Span,stdlib::StdFn,sir_verify::{verify_program,verify_target}};
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn bin(op:BinOp,a:SirExpr,b:SirExpr)->SirExpr{SirExpr::Binary {op,lhs:Box::new(a),rhs:Box::new(b),lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64()}}
fn sum(xs:Vec<SirExpr>)->SirExpr{xs.into_iter().fold(i(0),|a,b|bin(BinOp::Add,a,b))}
fn ret(e:SirExpr)->SirStmt{SirStmt::Return(Some(e))}
fn local(ty:Type)->LocalSlot{let qword_count=ty.byte_size(&[]).div_ceil(8).max(1);LocalSlot {name:"x".into(),ty,qword_count}}
fn f(name:&str,types:Vec<Type>,params:usize,body:Vec<SirStmt>)->SirFunc{let locals:Vec<_>=types.into_iter().map(local).collect();SirFunc {name:name.into(),params:locals.iter().take(params).enumerate().map(|(s,l)|(format!("a{s}"),l.ty.clone(),s)).collect(),ret_ty:Type::int(),locals,body,is_pure:false,is_async:false,span:Span::new(0,0)}}
fn p(funcs:Vec<SirFunc>)->CompiledProgram{CompiledProgram {funcs,strings:vec!["abcde".into()],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
fn arr(n:usize)->Type{Type::Array(Box::new(Type::BitInt {signed:false,bits:8}),n)}
fn idx(s:usize,n:usize,size:usize)->SirExpr{SirExpr::Index {base_slot:s,idx:Box::new(i(n as i64)),elem_size:size}}
fn call(args:Vec<SirExpr>)->SirExpr{SirExpr::Call {func_name:"work".into(),args}}
fn native(test:&CompiledProgram,expected:i32,label:&str){
    verify_program(test).unwrap();
    let reference=golda::memory_oracle::execute(test,&[],Default::default()).unwrap_or_else(|e|panic!("{label} memory oracle: {e:?}"));
    assert_eq!(reference.return_code,expected as i64,"{label} memory oracle");
    for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64]{verify_target(test,target).unwrap();}
    #[cfg(all(unix,target_arch="x86_64"))]{
        use std::{os::unix::fs::PermissionsExt,process::Command};
        let dir=std::env::temp_dir().join(format!("golda_physical_{}_{}",std::process::id(),label));std::fs::create_dir_all(&dir).unwrap();
        for diagnostic in [false,true]{
            let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(test,TargetOs::LinuxX86_64,&golda::cpu::CpuFeatures::baseline(),false,diagnostic).unwrap();
            let file=dir.join(if diagnostic{"diagnostic"}else{"normal"});std::fs::write(&file,bytes).unwrap();std::fs::set_permissions(&file,std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut out=None;'golda_spawn_17: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&file))), std::path::Path::new(&(&file))) {
Ok(r)=>{out=Some(r);break 'golda_spawn_17;},Err(e)=>panic!("{e}")
    }
}
            let out=out.unwrap();assert_eq!(out.status.code(),Some(expected&255),"{label}, diagnostic={diagnostic}, stderr={}",String::from_utf8_lossy(&out.stderr));
        }std::fs::remove_dir_all(dir).unwrap();
    }
}
#[test]
fn aggregate_argument_matrix_crosses_register_and_stack_boundaries(){
    for n in [0usize,1,3,8,9,17]{for prefix in 0..9{
        let mut types=vec![Type::int();prefix];types.extend([arr(n),Type::Str,Type::int()]);
        let mut values=Vec::new();let mut expected=0i32;
        for s in 0..prefix{values.push(bin(BinOp::Mul,v(s),i(s as i64+1)));expected+=((s+1)*(s+3)) as i32;}
        for q in 0..n{values.push(bin(BinOp::Mul,idx(prefix,q,1),i(q as i64+1)));expected+=((q+1)*(q+1)) as i32;}
        values.extend([c(StdFn::StrLen,vec![v(prefix+1)]),v(prefix+2)]);expected+=16;
        let work=f("work",types.clone(),types.len(),vec![ret(sum(values))]);
        let mut args:Vec<_>=(0..prefix).map(|s|i(s as i64+3)).collect();args.extend([v(0),SirExpr::StrId(0),i(11)]);
        let main=f("main",vec![arr(n)],0,vec![SirStmt::Let {slot:0,init:SirExpr::ArrayLit {slot:0,elems:(0..n).map(|q|i(q as i64+1)).collect()}},ret(call(args))]);
        native(&p(vec![main,work]),expected,&format!("matrix_{n}_{prefix}"));
    }}
}
#[test]
fn aggregate_constructor_select_and_black_box_use_storage_not_last_rax(){
    for flag in [false,true]{
        let work=f("work",vec![arr(3)],1,vec![ret(sum(vec![idx(0,0,1),idx(0,1,1),idx(0,2,1)]))]);
        let select=SirExpr::Select {cond:Box::new(SirExpr::Bool(flag)),then_val:Box::new(SirExpr::ArrayLit {slot:0,elems:vec![i(1),i(2),i(3)]}),else_val:Box::new(SirExpr::ArrayRepeat {slot:1,val:Box::new(i(7)),len:3})};
        let main=f("main",vec![arr(3),arr(3)],0,vec![ret(call(vec![c(StdFn::BlackBox,vec![select])]))]);
        native(&p(vec![main,work]),if flag{6}else{21},if flag{"constructor_yes"}else{"constructor_no"});
    }
}
#[test]
fn by_value_array_parameter_mutation_does_not_alias_the_caller(){
    let work=f("work",vec![arr(3)],1,vec![SirStmt::IndexAssign {base_slot:0,idx:i(0),val:i(9)},ret(idx(0,0,1))]);
    let main=f("main",vec![arr(3),Type::int()],0,vec![SirStmt::Let {slot:0,init:SirExpr::ArrayRepeat {slot:0,val:Box::new(i(1)),len:3}},SirStmt::Let {slot:1,init:call(vec![v(0)])},ret(sum(vec![bin(BinOp::Mul,v(1),i(10)),idx(0,0,1)]))]);
    native(&p(vec![main,work]),91,"by_value");
}
#[test]
fn aggregate_select_assignment_copies_all_bytes(){
    for flag in [false,true]{
        let main=f("main",vec![arr(9),arr(9),arr(9)],0,vec![
            SirStmt::Let {slot:0,init:SirExpr::ArrayRepeat {slot:0,val:Box::new(i(3)),len:9}},
            SirStmt::Let {slot:1,init:SirExpr::ArrayRepeat {slot:1,val:Box::new(i(7)),len:9}},
            SirStmt::Let {slot:2,init:SirExpr::Select {cond:Box::new(SirExpr::Bool(flag)),then_val:Box::new(v(0)),else_val:Box::new(v(1))}},
            ret(sum(vec![idx(2,0,1),idx(2,8,1)])),
        ]);native(&p(vec![main]),if flag{6}else{14},if flag{"assign_yes"}else{"assign_no"});
    }
}
#[test]
fn flat_struct_parameters_pass_all_fields_by_value(){
    let ty=Type::Struct("S".into());let field=|q|SirExpr::FieldLoad {base_slot:0,offset_slots:q};
    let mut work=f("work",vec![],0,vec![ret(sum(vec![field(0),bin(BinOp::Mul,field(1),i(2)),bin(BinOp::Mul,field(2),i(3))]))]);
    work.locals=vec![LocalSlot {name:"s".into(),ty:ty.clone(),qword_count:3}];work.params=vec![("s".into(),ty.clone(),0)];
    let mut main=f("main",vec![],0,vec![ret(call(vec![SirExpr::StructLit {slot:0,fields:vec![i(2),i(3),i(5)]}]))]);main.locals=work.locals.clone();main.params.clear();
    let mut test=p(vec![main,work]);test.structs.push(StructDef {name:"S".into(),fields:vec![("a".into(),Type::int()),("b".into(),Type::int()),("c".into(),Type::int())],span:Span::new(0,0)});native(&test,23,"struct");
}
#[test]
fn tail_self_aggregate_argument_is_a_parallel_storage_snapshot(){
    let mut work=f("work",vec![arr(9),arr(9),Type::Bool],3,vec![SirStmt::If {cond:v(2),then_body:vec![ret(sum(vec![idx(0,8,1),bin(BinOp::Mul,idx(1,8,1),i(10))]))],else_body:vec![SirStmt::TailCallSelf {args:vec![v(1),v(0),SirExpr::Bool(true)]}]}]);work.is_pure=false;
    let main=f("main",vec![arr(9),arr(9)],0,vec![SirStmt::Let {slot:0,init:SirExpr::ArrayRepeat {slot:0,val:Box::new(i(3)),len:9}},SirStmt::Let {slot:1,init:SirExpr::ArrayRepeat {slot:1,val:Box::new(i(7)),len:9}},ret(call(vec![v(0),v(1),SirExpr::Bool(false)]))]);native(&p(vec![main,work]),37,"tail");
}
#[test]
fn aggregate_results_fail_closed_until_sret_lowered(){
    let mut work=f("work",vec![arr(3)],1,vec![ret(v(0))]);work.ret_ty=arr(3);
    let test=p(vec![work]);verify_program(&test).unwrap();for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64]{assert_eq!(verify_target(&test,target).unwrap_err().code,"E0902");}
}
#[test]
fn fat_field_and_nested_array_cannot_be_silently_truncated_to_a_word(){
    let mut test=p(vec![f("main",vec![],0,vec![ret(i(0))])]);test.funcs[0].locals=vec![LocalSlot {name:"s".into(),ty:Type::Struct("S".into()),qword_count:1}];
    test.structs.push(StructDef {name:"S".into(),fields:vec![("s".into(),Type::Str)],span:Span::new(0,0)});
    verify_program(&test).unwrap();assert_eq!(verify_target(&test,TargetOs::LinuxX86_64).unwrap_err().code,"E0902");
    test.funcs[0].locals=vec![local(Type::Array(Box::new(arr(3)),2))];assert_eq!(verify_target(&test,TargetOs::LinuxX86_64).unwrap_err().code,"E0902");
}
#[test]
fn padding_metadata_and_frame_arithmetic_are_not_abi_authority(){
    for words in [2usize,usize::MAX/8+1]{let mut test=p(vec![f("main",vec![arr(1)],0,vec![ret(i(0))])]);test.funcs[0].locals[0].qword_count=words;if words==2{verify_program(&test).unwrap();}else{assert_eq!(verify_program(&test).unwrap_err().code,"E0901");}assert_eq!(verify_target(&test,TargetOs::LinuxX86_64).unwrap_err().code,"E0902");}
}
#[test]
fn runtime_source_array_calls_work_at_all_optimization_tiers(){
    let source="fn weighted(a: [int; 3]) -> int { return a[0] + a[1]*2 + a[2]*3 } fn mixed(x: int, a: [int; 3], s: str, y: float, b: [int; 3]) -> int { return x + weighted(a) + len(s) + float_to_int(y) + b[0] } fn main() -> int { let a = [black_box(2), black_box(3), black_box(5)]; let b = [black_box(10), black_box(20), black_box(30)]; return mixed(black_box(7), a, black_box(\"abc\"), black_box(4.0), b) }";
    for (n,tier) in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3].into_iter().enumerate(){let test=golda::compile_to_sir_with_tier(source,tier).unwrap();native(&test,47,&format!("source_O{n}"));}
}

#[path = "support/spawn.rs"]
mod spawn;
