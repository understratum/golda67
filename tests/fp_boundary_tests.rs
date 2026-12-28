#![forbid(unsafe_code)]
use golda::{ast::*,cpu::CpuFeatures,span::Span,stdlib::StdFn};
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn bits(n:u64)->SirExpr{SirExpr::FloatBits(n)}
fn fl(n:f64)->SirExpr{bits(n.to_bits())}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn program(values:Vec<SirExpr>)->CompiledProgram{
    let mut body:Vec<_>=values.into_iter().map(|v|SirStmt::Expr(c(StdFn::Println,vec![i(0),v]))).collect();body.push(SirStmt::Return(Some(i(0))));
    CompiledProgram {funcs:vec![SirFunc {name:"main".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,locals:vec![],body,span:Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}
}
fn native(p:&CompiledProgram,cpu:&CpuFeatures,expected:&[i64],label:&str){
    #[cfg(all(target_os="linux",target_arch="x86_64"))]{
        use std::{os::unix::fs::PermissionsExt,process::Command};
        let dir=std::env::temp_dir().join(format!("golda_fp_boundary_{}_{label}",std::process::id()));std::fs::create_dir_all(&dir).unwrap();
        for diagnostic in [false,true]{
            let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(p,TargetOs::LinuxX86_64,cpu,false,diagnostic).unwrap();
            let file=dir.join(if diagnostic{"diagnostic"}else{"normal"});std::fs::write(&file,bytes).unwrap();std::fs::set_permissions(&file,std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut out=None;'golda_spawn_3: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&file))), std::path::Path::new(&(&file))) {
Ok(r)=>{out=Some(r);break 'golda_spawn_3;},Err(e)=>panic!("{e}")
    }
}
            let out=out.unwrap();assert!(out.status.success(),"{label} {diagnostic}: {:?}",out.status);
            let text=String::from_utf8(out.stdout).unwrap();let actual:Vec<i64>=text.lines().map(|s|s.parse().unwrap()).collect();assert_eq!(actual,expected,"{label}, diagnostic={diagnostic}");
        }std::fs::remove_dir_all(dir).unwrap();
    }
}
fn values()->Vec<u64>{
    let mut values=vec![0,1,0x000f_ffff_ffff_ffff,f64::MIN_POSITIVE.to_bits(),0.1f64.to_bits(),0.49999999999999994f64.to_bits(),0.5f64.to_bits(),0.5000000000000001f64.to_bits(),1.0f64.to_bits(),1.5f64.to_bits(),2.5f64.to_bits(),3.5f64.to_bits(),4503599627370495.5f64.to_bits(),4503599627370496.0f64.to_bits(),(i64::MAX as f64).to_bits(),f64::MAX.to_bits(),f64::INFINITY.to_bits(),0x7ff8_0000_0000_1234,0x7ff0_0000_0000_1234];
    let negatives:Vec<_>=values.iter().map(|b|b|1<<63).collect();values.extend(negatives);values
}
fn rounded(op:StdFn,b:u64)->u64{let x=f64::from_bits(b);if x.is_nan(){return b;}match op{StdFn::Ffloor=>x.floor(),StdFn::Fceil=>x.ceil(),StdFn::Ftrunc=>x.trunc(),StdFn::Fround=>x.round_ties_even(),_=>unreachable!()}.to_bits()}
#[test]
fn rounding_preserves_large_values_specials_and_signed_zero(){
    for op in [StdFn::Ffloor,StdFn::Fceil,StdFn::Ftrunc,StdFn::Fround]{
        let all=values();let expected:Vec<_>=all.iter().map(|b|rounded(op,*b) as i64).collect();let p=program(all.iter().map(|b|c(StdFn::FloatToBits,vec![c(op,vec![bits(*b)])])).collect());
        native(&p,&CpuFeatures::baseline(),&expected,&format!("round_base_{op:?}"));
        if CpuFeatures::native().sse4_2{let mut cpu=CpuFeatures::baseline();cpu.sse4_2=true;native(&p,&cpu,&expected,&format!("round_sse_{op:?}"));}
    }
}
#[test]
fn float_to_int_is_saturating_with_nan_zero_like_constant_evaluation(){
    let all=values();let expected:Vec<_>=all.iter().map(|b|f64::from_bits(*b) as i64).collect();let p=program(all.iter().map(|b|c(StdFn::FloatToInt,vec![bits(*b)])).collect());native(&p,&CpuFeatures::baseline(),&expected,"saturating_conversion");
}
fn minmax(op:StdFn,a:u64,b:u64)->u64{
    let(x,y)=(f64::from_bits(a),f64::from_bits(b));
    if x.is_nan(){return if y.is_nan(){a|1<<51}else{b};}if y.is_nan(){return a;}
    if x==y{return if op==StdFn::Fmin{a|b}else{a&b};}
    if (x<y)==(op==StdFn::Fmin){a}else{b}
}
#[test]
fn minimum_maximum_have_explicit_nan_and_zero_tie_rules(){
    let all=[0,1<<63,1.0f64.to_bits(),(-2.0f64).to_bits(),f64::INFINITY.to_bits(),f64::NEG_INFINITY.to_bits(),0x7ff8_0000_0000_1234,0xfff0_0000_0000_5678];
    for op in [StdFn::Fmin,StdFn::Fmax]{let mut values=Vec::new();let mut expected=Vec::new();for a in all{for b in all{values.push(c(StdFn::FloatToBits,vec![c(op,vec![bits(a),bits(b)])]));expected.push(minmax(op,a,b) as i64);}}native(&program(values),&CpuFeatures::baseline(),&expected,&format!("minmax_{op:?}"));}
}
#[test]
fn reciprocal_square_root_does_not_overflow_the_f32_seed_domain(){
    let all=[f64::from_bits(1),f64::MIN_POSITIVE,1.0e-200,1.0e-40,1.0,2.0,1.0e40,1.0e200,f64::MAX,f64::INFINITY,0.0,-0.0];
    let expected:Vec<_>=all.iter().map(|x|(1.0/x.sqrt()).to_bits() as i64).collect();let p=program(all.iter().map(|x|c(StdFn::FloatToBits,vec![c(StdFn::RsqrtFast,vec![fl(*x)])])).collect());native(&p,&CpuFeatures::baseline(),&expected,"rsqrt_domain");
}
#[test]
fn nan_comparison_materialization_branch_and_select_match_independent_oracles(){
    use golda::{reference_eval::{self,Value},oracle_vm::{PreparedProgram,Scratch}};
    let all=values();
    for op in [BinOp::Eq,BinOp::Ne,BinOp::Lt,BinOp::Le,BinOp::Gt,BinOp::Ge]{for context in 0..3{
        let condition=SirExpr::FloatBin {op,lhs:Box::new(SirExpr::Var(0)),rhs:Box::new(SirExpr::Var(1)),fast_math:false};
        let (ret_ty,body)=match context{
            0=>(Type::Bool,vec![SirStmt::Return(Some(condition))]),
            1=>(Type::int(),vec![SirStmt::If {cond:condition,then_body:vec![SirStmt::Return(Some(i(1)))],else_body:vec![SirStmt::Return(Some(i(0)))]}]),
            _=>(Type::int(),vec![SirStmt::Return(Some(SirExpr::Select {cond:Box::new(condition),then_val:Box::new(i(1)),else_val:Box::new(i(0))}))]),
        };
        let helper=SirFunc {name:"compare".into(),params:vec![("a".into(),Type::float(),0),("b".into(),Type::float(),1)],ret_ty,locals:vec![LocalSlot {name:"x".into(),ty:Type::float(),qword_count:1};2],is_pure:true,is_async:false,body,span:Span::new(0,0)};
        let mut p=program(vec![]);p.funcs.push(helper);let oracle=PreparedProgram::new(&p).unwrap();let mut expected=Vec::new();let mut output=Vec::new();
        for a in &all{for b in &all{
            let args=[Value::FloatBits(*a),Value::FloatBits(*b)];let tree=reference_eval::evaluate(&p,"compare",&args,&mut 100).unwrap();let vm=oracle.execute("compare",&args,&mut 100,&mut Scratch::default()).unwrap();assert_eq!(tree,vm);
            expected.push(match tree{Value::Bool(b)=>i64::from(b),Value::Int(n)=>n,_=>panic!()});
            let call=SirExpr::Call {func_name:"compare".into(),args:vec![bits(*a),bits(*b)]};output.push(if context==0{SirExpr::Select {cond:Box::new(call),then_val:Box::new(i(1)),else_val:Box::new(i(0))}}else{call});
        }}
        p.funcs[0]=program(output).funcs.remove(0);native(&p,&CpuFeatures::baseline(),&expected,&format!("oracle_cmp_{op:?}_{context}"));
    }}
}
#[test]
fn software_fma_is_fused_and_handles_full_exponent_range(){
    let mut input=vec![(1.0+2.0f64.powi(-27),1.0-2.0f64.powi(-27),-1.0),(f64::MAX,2.0,-f64::MAX),(f64::MIN_POSITIVE,0.5,0.0),(f64::from_bits(1),0.5,0.0),(f64::from_bits(3),0.5,0.0),(-0.0,2.0,-0.0),(f64::MAX,f64::MAX,-1.0)];
    let mut seed=0x534f4654464d4131u64;let mut next=||{seed^=seed<<13;seed^=seed>>7;seed^=seed<<17;f64::from_bits(seed)};
    // Cancellation exercises exact products spanning the whole exponent range,
    // including final rounding after catastrophic leading-bit cancellation.
    for exponent in (-1000..1000).step_by(17){
        let a=(1.0+2.0f64.powi(-27))*2.0f64.powi(exponent);
        let b=1.0-2.0f64.powi(-27);let d=-2.0f64.powi(exponent);
        input.push((a,b,d));input.push((-a,b,-d));
    }
    for _ in 0..3000{let(a,b,c)=(next(),next(),next());if !a.mul_add(b,c).is_nan(){input.push((a,b,c));}}
    let mut expected=Vec::new();let mut values=Vec::new();for(a,b,d)in input{expected.push(a.mul_add(b,d).to_bits() as i64);values.push(c(StdFn::FloatToBits,vec![SirExpr::Fma {a:Box::new(fl(a)),b:Box::new(fl(b)),c:Box::new(fl(d))}]));}
    native(&program(values),&CpuFeatures::baseline(),&expected,"software_fma");
}

#[path = "support/spawn.rs"]
mod spawn;
