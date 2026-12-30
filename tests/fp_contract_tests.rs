#![forbid(unsafe_code)]
//! Bitwise FP lowering regressions. Rust f64 arithmetic/mul_add is a separate
//! reference for these finite cases, not a general backend-equivalence proof.
use golda::{ast::*,cpu::CpuFeatures,span::Span,stdlib::StdFn};
fn i(x:i64)->SirExpr {SirExpr::Int(x)}
fn fl(x:f64)->SirExpr {SirExpr::FloatBits(x.to_bits())}
fn v(s:usize)->SirExpr {SirExpr::Var(s)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr {SirExpr::StdCall {func,args}}
fn bin(op:BinOp,a:SirExpr,b:SirExpr,fast_math:bool)->SirExpr {SirExpr::FloatBin {op,lhs:Box::new(a),rhs:Box::new(b),fast_math}}
fn fma(a:SirExpr,b:SirExpr,c:SirExpr)->SirExpr {SirExpr::Fma {a:Box::new(a),b:Box::new(b),c:Box::new(c)}}
fn done()->SirStmt {SirStmt::Return(Some(i(0)))}
fn print(e:SirExpr)->SirStmt {SirStmt::Expr(c(StdFn::Println,vec![i(0),c(StdFn::FloatToBits,vec![e])]))}
fn local(ty:Type,words:usize)->LocalSlot {LocalSlot {name:"x".into(),ty,qword_count:words}}
fn function(name:&str,ret_ty:Type,locals:Vec<LocalSlot>,body:Vec<SirStmt>)->SirFunc {SirFunc {name:name.into(),params:vec![],ret_ty,is_pure:false,is_async:false,locals,body,span:Span::new(0,0)}}
fn program(locals:Vec<LocalSlot>,body:Vec<SirStmt>)->CompiledProgram {CompiledProgram {funcs:vec![function("main",Type::int(),locals,body)],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}}
fn has_fma(e:&SirExpr)->bool {matches!(e,SirExpr::Fma {..})||golda::sir_verify::expr_children(e).any(has_fma)}
fn cancellation()->(f64,f64,f64) {(1.0+2.0f64.powi(-27),1.0-2.0f64.powi(-27),-1.0)}
#[test]
fn egraph_requires_permission_and_hardware_for_contraction() {
    for enabled in [false,true] {for outer in [false,true] {for inner in [false,true] {
        let mut cpu=CpuFeatures::baseline();cpu.fma=enabled;
        let expression=bin(BinOp::Add,bin(BinOp::Mul,v(0),v(1),inner),v(2),outer);
        let mut fun=function("calculate",Type::float(),vec![local(Type::float(),1);3],vec![SirStmt::Return(Some(expression))]);
        let mut report=SuperoptReport::default();golda::egraph::saturate_function_egraph(&mut fun,&cpu,&mut report);
        let SirStmt::Return(Some(expr))=&fun.body[0] else {unreachable!()};
        assert_eq!(has_fma(expr),enabled&&outer&&inner,"hardware={enabled}, outer={outer}, inner={inner}");
    }}}
}
#[test]
fn exact_fma_receipt_supports_hardware_and_software_profiles() {
    let p=program(vec![],vec![print(fma(fl(1.0),fl(2.0),fl(3.0))),done()]);
    for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64] {
        let seal=golda::verified::VerifiedProgram::new(&p).unwrap().for_target(target).unwrap();
        assert_eq!(seal.stats().exact_fma_operations,1);
        for diagnostic in [false,true] {
            golda::codegen_x86_64::CodegenX86_64::emit_verified(&seal,&CpuFeatures::baseline(),false,diagnostic).unwrap();
            let mut cpu=CpuFeatures::baseline();cpu.fma=true;
            golda::codegen_x86_64::CodegenX86_64::emit_verified(&seal,&cpu,false,diagnostic).unwrap();
            // Same architecture receipt selects a real software implementation
            // after a profile change, never emits unsupported instructions.
            cpu.fma=false;
            golda::codegen_x86_64::CodegenX86_64::emit_verified(&seal,&cpu,false,diagnostic).unwrap();
        }
    }
}
#[test]
fn exact_fma_software_lowering_covers_cfg_terminators_and_vector_loops() {
    let p=program(vec![],vec![SirStmt::CfgGraph {entry:0,blocks:vec![SirCfgBlock {id:0,stmts:vec![],term:SirCfgTerm::Return(Some(c(StdFn::FloatToInt,vec![fma(fl(1.0),fl(2.0),fl(3.0))])))}]}]);
    golda::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).unwrap();
    let p=loop_program(VecLoopKind::FmaF64,5);
    assert_eq!(golda::sir_verify::verify_program_with_stats(&p).unwrap().exact_fma_operations,1);
    golda::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).unwrap();
}
#[test]
fn baseline_source_fast_math_and_exact_runtime_fma_are_available() {
    let src="fn calculate(a: float, b: float, c: float) -> float { return @fast_math((a * b) + c) }\nfn main() -> int { println(calculate(black_box(1.5), black_box(2.5), black_box(3.5))); return 0 }";
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        golda::compile_source_with_options(src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
    }
    let exact="fn main() -> int { println(fma(black_box(1.5), black_box(2.5), black_box(3.5))); return 0 }";
    golda::compile_source(exact,TargetOs::LinuxX86_64).unwrap();
    // Constant folding uses Rust mul_add and needs no runtime instruction.
    golda::compile_source("fn main() -> int { println(fma(1.5, 2.5, 3.5)); return 0 }",TargetOs::LinuxX86_64).unwrap();
}
fn loop_program(kind:VecLoopKind,len:usize)->CompiledProgram {
    let (a,b,d)=cancellation();let arr=Type::Array(Box::new(Type::float()),len);
    let locals=vec![local(arr,len);3];
    let init=|slot,x|SirStmt::Let {slot,init:SirExpr::ArrayRepeat {slot,val:Box::new(fl(x)),len}};
    let mut body=vec![init(0,d),init(1,a),init(2,b),SirStmt::SimdVecLoop {kind,dst_slot:0,src_a:1,src_b:matches!(kind,VecLoopKind::FmaF64).then_some(2),len,non_temporal:false}];
    for index in 0..len {body.push(print(SirExpr::Index {base_slot:0,idx:Box::new(i(index as i64)),elem_size:8}));}body.push(done());program(locals,body)
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn native(bytes:Vec<u8>)->String {
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicUsize,Ordering}};
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    let dir=std::env::temp_dir().join(format!("golda_fp_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");
    std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;'golda_spawn_4: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path)))  {

        Ok(r)=>{result=Some(r);break 'golda_spawn_4;},Err(e)=>panic!("{e}"),

    }
}
    std::fs::remove_dir_all(dir).unwrap();let out=result.unwrap();assert_eq!(out.status.code(),Some(0),"native FP crash");String::from_utf8(out.stdout).unwrap()
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_scalar_fma_is_fused_for_leaves_calls_and_register_accumulators() {
    if !std::arch::is_x86_feature_detected!("fma") {return;}
    let mut cpu=CpuFeatures::baseline();cpu.fma=true;
    let mut body=Vec::new();let mut expected=String::new();
    let cases=[cancellation(),(f64::MAX,2.0,-f64::MAX),(f64::MIN_POSITIVE,0.5,0.0),(-0.0,2.0,-0.0),(f64::from_bits(1),1.0,0.0)];
    for (a,b,d) in cases {
        let bits=a.mul_add(b,d).to_bits() as i64;
        body.push(print(fma(fl(a),fl(b),fl(d))));expected+=&format!("{bits}\n");
        let call=|x|SirExpr::Call {func_name:"id".into(),args:vec![fl(x)]};
        body.push(print(fma(call(a),call(b),call(d))));expected+=&format!("{bits}\n");
        body.push(SirStmt::Let {slot:0,init:fl(d)});
        body.push(SirStmt::Assign {slot:0,val:fma(fl(a),fl(b),v(0))});body.push(print(v(0)));expected+=&format!("{bits}\n");
    }
    body.push(done());let mut p=program(vec![local(Type::float(),1)],body);
    let mut id=function("id",Type::float(),vec![local(Type::float(),1)],vec![SirStmt::Return(Some(v(0)))]);id.params.push(("x".into(),Type::float(),0));p.funcs.push(id);
    for diagnostic in [false,true] {
        let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&p,TargetOs::LinuxX86_64,&cpu,false,diagnostic).unwrap();assert_eq!(native(bytes),expected,"diagnostic={diagnostic}");
    }
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_loop_fusion_and_scale_bias_rounding_agree_across_chunks_and_tails() {
    let (a,b,d)=cancellation();assert_ne!((a*b+d).to_bits(),a.mul_add(b,d).to_bits());
    let mut cpus=vec![CpuFeatures::baseline()];
    if std::arch::is_x86_feature_detected!("avx2") {let mut cpu=CpuFeatures::baseline();cpu.avx2=true;cpus.push(cpu);}
    if std::arch::is_x86_feature_detected!("fma") {let mut cpu=CpuFeatures::baseline();cpu.fma=true;cpus.push(cpu.clone());if std::arch::is_x86_feature_detected!("avx2"){cpu.avx2=true;cpus.push(cpu);}}
    for len in [1,3,4,5,9] {for cpu in &cpus {for fused in [false,true] {
        let kind=if fused {VecLoopKind::FmaF64} else {VecLoopKind::ScaleBiasF64 {mul_bits:b.to_bits(),add_bits:d.to_bits(),dyn_len_slot:None}};
        let p=loop_program(kind,len);
        let expected=format!("{}\n",if fused {a.mul_add(b,d)} else {a*b+d}.to_bits() as i64).repeat(len);
        let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_cpu(&p,TargetOs::LinuxX86_64,cpu).unwrap();
        assert_eq!(native(bytes),expected,"len={len}, avx2={}, fma={}, fused={fused}",cpu.avx2,cpu.fma);
        // Legacy interpreter is only a regression cross-check, not the independent
        // bounded VM (which still reports Unsupported for FP).
        assert_eq!(golda::trust::eval_sir_program(&p,100000).stdout,expected);
    }}}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_strict_source_does_not_change_when_cpu_gains_fma() {
    let (a,b,d)=cancellation();let expected=format!("{}\n",(a*b+d).to_bits() as i64);
    let src=format!("fn calculate(a: float, b: float, c: float) -> float {{ return (a * b) + c }}\nfn main() -> int {{ println(float_to_bits(calculate(black_box(bits_to_float({})),black_box(bits_to_float({})),black_box(bits_to_float({}))))); return 0 }}",a.to_bits() as i64,b.to_bits() as i64,d.to_bits() as i64);
    let mut cpus=vec![CpuFeatures::baseline()];if std::arch::is_x86_feature_detected!("fma"){let mut cpu=CpuFeatures::baseline();cpu.fma=true;cpus.push(cpu);}
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {for cpu in &cpus {
        let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,cpu.clone(),tier,None).unwrap();assert_eq!(native(art.bytes),expected,"tier={tier:?}, fma={}",cpu.fma);
    }}
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_strict_fp_preserves_subnormal_inputs_results_and_signed_zero() {
    let cases=[(f64::MIN_POSITIVE,0.5),(f64::from_bits(1),1.0),(-0.0,2.0)];let mut body=Vec::new();let mut expected=String::new();
    for (a,b) in cases {body.push(print(bin(BinOp::Mul,fl(a),fl(b),false)));expected+=&format!("{}\n",(a*b).to_bits() as i64);}
    body.push(done());let p=program(vec![],body);
    assert_eq!(native(golda::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).unwrap()),expected);
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_nested_scalar_fma_preserves_live_temporaries() {
    fn tree(depth:usize,seed:u64)->(SirExpr,f64) {
        if depth==0 {let x=(seed%17) as f64*0.125-1.0;return (fl(x),x);}
        let (a,av)=tree(depth-1,seed*3+1);let (b,bv)=tree(depth-1,seed*3+2);let (c,cv)=tree(depth-1,seed*3+3);
        (fma(a,b,c),av.mul_add(bv,cv))
    }
    let mut body=Vec::new();let mut expected=String::new();
    for depth in 1..=5 {let (e,x)=tree(depth,1);body.push(print(e));expected+=&format!("{}\n",x.to_bits() as i64);}
    fn mixed(depth:usize,seed:u64)->(SirExpr,f64) {
        if depth==0 {let x=(seed%11) as f64*0.125-0.5;return (fl(x),x);}
        let (a,av)=mixed(depth-1,seed*3+1);let (b,bv)=mixed(depth-1,seed*3+2);
        if seed%2==0 {(bin(BinOp::Add,a,b,false),av+bv)} else {
            let (c,cv)=mixed(depth-1,seed*3+3);(fma(a,b,c),av.mul_add(bv,cv))
        }
    }
    for depth in 1..=5 {
        let (e,x)=mixed(depth,1);body.push(print(e));expected+=&format!("{}\n",x.to_bits() as i64);
        let (a,av)=mixed(depth,2);let (b,bv)=mixed(depth,3);
        let cond=bin(BinOp::Lt,a,b,false);
        body.push(print(SirExpr::Select {cond:Box::new(cond),then_val:Box::new(fl(1.0)),else_val:Box::new(fl(0.0))}));
        expected+=&format!("{}\n",(if av<bv {1.0f64} else {0.0f64}).to_bits() as i64);
    }
    body.push(done());let p=program(vec![],body);
    let mut cpus=vec![CpuFeatures::baseline()];if std::arch::is_x86_feature_detected!("fma"){let mut cpu=CpuFeatures::baseline();cpu.fma=true;cpus.push(cpu);}
    for cpu in cpus{for diagnostic in [false,true] {
        let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&p,TargetOs::LinuxX86_64,&cpu,false,diagnostic).unwrap();assert_eq!(native(bytes),expected,"diagnostic={diagnostic}, hardware={}",cpu.fma);
    }}
}

#[test]
fn cpu_requirements_follow_immutable_revision_edits() {
    use golda::{verified::VerifiedRevision,codegen_x86_64::CodegenX86_64};
    let base=VerifiedRevision::new(program(vec![],vec![done()])).unwrap();
    let old=base.borrowed().for_target(TargetOs::LinuxX86_64).unwrap();assert_eq!(old.stats().exact_fma_operations,0);
    let f0=base.function_id(&base.program().funcs[0].name).unwrap();
    let mut tx=base.edit();tx.function_mut(&f0).unwrap().body.insert(0,print(fma(fl(1.0),fl(2.0),fl(3.0))));
    let next=tx.commit().unwrap();let receipt=next.borrowed().for_target(TargetOs::LinuxX86_64).unwrap();
    assert_eq!(receipt.stats().exact_fma_operations,1);
    CodegenX86_64::emit_verified(&receipt,&CpuFeatures::baseline(),false,false).unwrap();
    CodegenX86_64::emit_verified(&old,&CpuFeatures::baseline(),false,false).unwrap();
    let f0n=next.function_id(&next.program().funcs[0].name).unwrap();
    let mut tx=next.edit();tx.function_mut(&f0n).unwrap().body=vec![done()];let removed=tx.commit().unwrap();
    let receipt=removed.borrowed().for_target(TargetOs::LinuxX86_64).unwrap();assert_eq!(receipt.stats().exact_fma_operations,0);
    CodegenX86_64::emit_verified(&receipt,&CpuFeatures::baseline(),false,false).unwrap();
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn source_fp_edge_contracts_survive_all_optimization_tiers_on_baseline(){
    let src=r#"
fn main() -> int {
    let nan = bits_to_float(black_box(9221120237041095220))
    println(float_to_int(nan))
    println(float_to_int(black_box(1.0e200)))
    println(float_to_bits(fmin(nan, black_box(3.0))))
    println(float_to_bits(fmax(black_box(3.0), nan)))
    println(float_to_bits(fround(black_box(-0.5))))
    println(float_to_bits(ftrunc(black_box(-0.25))))
    println(float_to_bits(ffloor(black_box(1.0e200))))
    println(float_to_bits(rsqrt_fast(black_box(1.0e-200))))
    println(float_to_bits(fma(black_box(1.0000000074505806), black_box(0.9999999925494194), black_box(-1.0))))
    return 0
}
"#;
    let expected=format!("0\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n",i64::MAX,3.0f64.to_bits() as i64,3.0f64.to_bits() as i64,(-0.0f64).to_bits() as i64,(-0.0f64).to_bits() as i64,1.0e200f64.to_bits() as i64,(1.0/1.0e-200f64.sqrt()).to_bits() as i64,(-2.0f64.powi(-54)).to_bits() as i64);
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3]{
        let art=golda::compile_source_with_options(src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();assert_eq!(native(art.bytes),expected,"tier={tier:?}");
    }
}

#[path = "support/spawn.rs"]
mod spawn;
