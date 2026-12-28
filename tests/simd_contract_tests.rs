#![forbid(unsafe_code)]
use golda::{ast::*,sir_verify::{verify_program,verify_target},span::Span,stdlib::StdFn};
fn arr(float:bool,n:usize)->Type{Type::Array(Box::new(if float{Type::Float(0)}else{Type::int()}),n)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn i(n:i64)->SirExpr{SirExpr::Int(n)}
fn ret()->SirStmt{SirStmt::Return(Some(i(0)))}
fn init(slot:usize,float:bool,len:usize)->SirStmt{SirStmt::Let {slot,init:SirExpr::ArrayRepeat {slot,val:Box::new(if float{SirExpr::FloatBits(0)}else{i(0)}),len}}}
fn op(kind:VecLoopKind,len:usize,b:Option<usize>)->SirStmt{SirStmt::SimdVecLoop {kind,dst_slot:0,src_a:1,src_b:b,len,non_temporal:false}}
fn p(types:Vec<Type>,body:Vec<SirStmt>)->CompiledProgram{
    CompiledProgram {funcs:vec![SirFunc {name:"main".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,locals:types.into_iter().enumerate().map(|(s,ty)|LocalSlot {name:format!("v{s}"),qword_count:if let Type::Array(_,n)=&ty{*n}else{1},ty}).collect(),body,span:Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}
}
fn bad(p:&CompiledProgram,part:&str){let err=verify_program(p).expect_err("corrupt SIMD accepted");assert_eq!(err.code,"E0901");assert!(err.title.contains(part),"{}; expected {part}",err.title);}
fn good(p:&CompiledProgram){verify_program(p).unwrap();}
fn kinds()->Vec<(VecLoopKind,bool,bool,bool)>{
    use VecLoopKind::*;
    vec![(AddI64,false,true,false),(SubI64,false,true,false),(XorI64,false,true,false),(CopyFillI64,false,false,false),(AddF64,true,true,false),(FmaF64,true,true,false),(DotI64,false,true,true),(DotF64,true,true,true),(DynAddI64 {len_slot:3},false,true,false),(DynAddF64 {len_slot:3},true,true,false),(ScaleBiasI64 {mul_k:3,add_b:7,dyn_len_slot:None},false,false,false),(ScaleBiasF64 {mul_bits:1.0f64.to_bits(),add_bits:0,dyn_len_slot:None},true,false,false)]
}
fn fixture(kind:VecLoopKind,float:bool,binary:bool,reduction:bool)->CompiledProgram{
    let dst=if reduction{if float{Type::Float(0)}else{Type::int()}}else{arr(float,4)};
    let mut body=vec![init(1,float,4),init(2,float,4),SirStmt::Let {slot:3,init:i(2)}];
    if !reduction{body.push(init(0,float,4));}
    body.extend([op(kind,4,binary.then_some(2)),ret()]);
    p(vec![dst,arr(float,4),arr(float,4),Type::int()],body)
}
#[test]
fn every_operation_checks_second_source_arity(){
    for (kind,float,binary,reduction) in kinds(){
        let mut q=fixture(kind,float,binary,reduction);good(&q);
        let SirStmt::SimdVecLoop {src_b,..}=&mut q.funcs[0].body.iter_mut().find(|s|matches!(s,SirStmt::SimdVecLoop {..})).unwrap() else{unreachable!()};
        *src_b=if binary{None}else{Some(2)};bad(&q,"second source");
    }
}
#[test]
fn array_extents_and_lane_kinds_are_mandatory(){
    let float_kinds=[Type::Float(0),Type::F32,Type::Bool,Type::BitInt {bits:32,signed:true},Type::Array(Box::new(Type::int()),1)];
    for lane in float_kinds {
        let mut q=fixture(VecLoopKind::AddI64,false,true,false);
        q.funcs[0].locals[1].ty=Type::Array(Box::new(lane),4);
        // No assignment mismatch should mask the SIMD contract under test.
        q.funcs[0].body.remove(0);bad(&q,"SIMD");
    }
    for slot in 0..3 {
        let mut q=fixture(VecLoopKind::AddI64,false,true,false);
        q.funcs[0].locals[slot].ty=arr(false,3);
        q.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let {slot:s,..} if *s==slot));bad(&q,"extent");
    }
    let mut q=fixture(VecLoopKind::AddI64,false,true,false);
    q.funcs[0].locals[2].ty=Type::int();q.funcs[0].body.remove(1);bad(&q,"array operand");
}
#[test]
fn copy_is_bitwise_but_not_an_implicit_integer_float_conversion(){
    good(&fixture(VecLoopKind::CopyFillI64,true,false,false));
    let mut q=fixture(VecLoopKind::CopyFillI64,false,false,false);
    q.funcs[0].locals[0].ty=arr(true,4);q.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let {slot:0,..}));bad(&q,"destination lane");
}
#[test]
fn dynamic_trip_count_is_an_integer_not_bool_or_float(){
    for ty in [Type::Bool,Type::Float(0),Type::BitInt {bits:8,signed:false}] {
        let mut q=fixture(VecLoopKind::DynAddI64 {len_slot:3},false,true,false);
        q.funcs[0].locals[3].ty=ty;q.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let {slot:3,..}));bad(&q,"dynamic trip count");
    }
    let mut q=fixture(VecLoopKind::DynAddI64 {len_slot:3},false,true,false);
    q.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let {slot:3,..}));bad(&q,"initialization");
}
#[test]
fn reductions_require_scalar_destination_and_unimplemented_backend_is_rejected(){
    for float in [false,true] {
        let kind=if float{VecLoopKind::DotF64}else{VecLoopKind::DotI64};
        let mut q=fixture(kind,float,true,true);good(&q);
        for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64] {
            let err=verify_target(&q,target).unwrap_err();assert_eq!(err.code,"E0902");assert!(err.title.contains("dot reduction"));
            let err=golda::codegen_x86_64::CodegenX86_64::emit_binary(&q,target).unwrap_err();assert_eq!(err.code,"E0902");
        }
        q.funcs[0].locals[0].ty=arr(float,4);q.funcs[0].locals[0].qword_count=4;bad(&q,"scalar qword");
    }
}
#[test]
fn prefix_write_initializes_only_the_written_words(){
    let mut q=p(vec![arr(false,4),arr(false,4)],vec![
        SirStmt::IndexAssign {base_slot:1,idx:i(0),val:i(7)},op(VecLoopKind::CopyFillI64,1,None),
        SirStmt::Return(Some(SirExpr::Index {base_slot:0,idx:Box::new(i(0)),elem_size:8}))]);
    good(&q);
    *q.funcs[0].body.last_mut().unwrap()=SirStmt::Return(Some(SirExpr::Index {base_slot:0,idx:Box::new(i(1)),elem_size:8}));bad(&q,"initialization");
}
#[test]
fn dynamic_write_does_not_prove_even_the_first_word_initialized(){
    let mut q=p(vec![arr(false,4),arr(false,4),Type::int()],vec![init(1,false,4),SirStmt::Let {slot:2,init:i(4)},
        op(VecLoopKind::ScaleBiasI64 {mul_k:1,add_b:0,dyn_len_slot:Some(2)},4,None),
        SirStmt::Return(Some(SirExpr::Index {base_slot:0,idx:Box::new(i(0)),elem_size:8}))]);bad(&q,"initialization");
    q.funcs[0].body.insert(0,init(0,false,4));good(&q);
}
#[test]
fn fma_reads_the_existing_destination(){
    let mut q=fixture(VecLoopKind::FmaF64,true,true,false);q.funcs[0].body.retain(|s|!matches!(s,SirStmt::Let {slot:0,..}));bad(&q,"initialization");
}
#[test]
fn zero_cap_is_noop_not_an_uninitialized_read_or_write(){
    let q=p(vec![arr(false,1),arr(false,1)],vec![op(VecLoopKind::CopyFillI64,0,None),ret()]);good(&q);
    let mut q=q.clone();*q.funcs[0].body.last_mut().unwrap()=SirStmt::Return(Some(SirExpr::Index {base_slot:0,idx:Box::new(i(0)),elem_size:8}));bad(&q,"initialization");
}
#[test]
fn vector_copy_cannot_launder_a_frame_pointer_through_a_word_load(){
    let pointer=c(StdFn::FatPtrRawPtr,vec![c(StdFn::SliceFromArray,vec![v(2),i(1)])]);
    let mut q=p(vec![arr(false,1),arr(false,1),arr(false,1)],vec![init(2,false,1),SirStmt::Let {slot:1,init:SirExpr::ArrayRepeat {slot:1,val:Box::new(pointer),len:1}},op(VecLoopKind::CopyFillI64,1,None),
        SirStmt::Return(Some(SirExpr::Index {base_slot:0,idx:Box::new(i(0)),elem_size:8}))]);
    bad(&q,"regions");
    // The same rule must apply through raw pointer descriptors, not only Index.
    let value=c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![c(StdFn::SliceFromArray,vec![v(0),i(1)]),i(0)]);
    *q.funcs[0].body.last_mut().unwrap()=SirStmt::Return(Some(value));bad(&q,"regions");
}

#[test]
fn repeated_vector_origin_expansion_has_a_fail_closed_budget(){
    let mut body=vec![init(0,false,4096),init(1,false,4096)];
    body.extend((0..65).map(|_|op(VecLoopKind::CopyFillI64,4096,None)));body.push(ret());
    bad(&p(vec![arr(false,4096),arr(false,4096)],body),"origin-transfer budget");
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
fn native(q:&CompiledProgram,avx2:bool)->Vec<u8>{
    use std::{os::unix::fs::PermissionsExt,process::Command,sync::atomic::{AtomicUsize,Ordering}};
    static NEXT:AtomicUsize=AtomicUsize::new(0);
    let mut cpu=golda::cpu::CpuFeatures::baseline();cpu.avx2=avx2;cpu.fma=std::arch::is_x86_feature_detected!("fma");
    let bytes=golda::codegen_x86_64::CodegenX86_64::emit_binary_with_cpu(q,TargetOs::LinuxX86_64,&cpu).unwrap();
    let dir=std::env::temp_dir().join(format!("golda_simd_{}_{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();let path=dir.join("test");std::fs::write(&path,bytes).unwrap();std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut result=None;'golda_spawn_21: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path))) {
Ok(r)=>{result=Some(r);break 'golda_spawn_21;},Err(e)=>panic!("{e}")
    }
}
    let _=std::fs::remove_dir_all(dir);let result=result.unwrap();assert_eq!(result.status.code(),Some(0),"native SIMD crash (avx2={avx2})");result.stdout
}
#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_integer_simd_matches_independent_scalar_model(){
    use VecLoopKind::*;
    let mut modes=vec![false];if std::arch::is_x86_feature_detected!("avx2"){modes.push(true);}
    for kind in [AddI64,SubI64,XorI64,CopyFillI64,ScaleBiasI64 {mul_k:3,add_b:-7,dyn_len_slot:None},ScaleBiasI64 {mul_k:-9,add_b:13,dyn_len_slot:Some(3)},DynAddI64 {len_slot:3}] {
        for cap in [0,1,3,4,5,7,8,9] {for count in [-1,0,2,99] {for alias in [false,true] {
            if kind.dyn_len_slot().is_none()&&count!=99 {continue;}
            let n=cap.max(1);let a:Vec<i64>=(0..n).map(|i|if i%2==0{i64::MAX-i as i64}else{-(i as i64)-2}).collect();
            let b:Vec<i64>=(0..n).map(|i|(i as i64)*5+3).collect();let mut expected=if alias{a.clone()}else{vec![42;n]};
            let run=if kind.dyn_len_slot().is_some(){(count.max(0) as usize).min(cap)}else{cap};
            for j in 0..run {expected[j]=match kind{AddI64|DynAddI64 {..}=>a[j].wrapping_add(b[j]),SubI64=>a[j].wrapping_sub(b[j]),XorI64=>a[j]^b[j],CopyFillI64=>a[j],ScaleBiasI64 {mul_k,add_b,..}=>a[j].wrapping_mul(mul_k).wrapping_add(add_b),_=>unreachable!()};}
            let lit=|slot,values:&[i64]|SirStmt::Let {slot,init:SirExpr::ArrayLit {slot,elems:values.iter().copied().map(i).collect()}};
            let binary=matches!(kind,AddI64|SubI64|XorI64|DynAddI64 {..});
            let mut body=vec![lit(0,&vec![42;n]),lit(1,&a),lit(2,&b),SirStmt::Let {slot:3,init:i(count)}];
            body.push(SirStmt::SimdVecLoop {kind,dst_slot:if alias{1}else{0},src_a:1,src_b:binary.then_some(2),len:cap,non_temporal:cap>=4});
            for j in 0..n {body.push(SirStmt::Expr(c(StdFn::Println,vec![i(0),SirExpr::Index {base_slot:if alias{1}else{0},idx:Box::new(i(j as i64)),elem_size:8}])));}
            body.push(ret());let q=p(vec![arr(false,n),arr(false,n),arr(false,n),Type::int()],body);
            let expected:String=expected.iter().map(|v|format!("{v}\n")).collect();
            for &avx2 in &modes{assert_eq!(native(&q,avx2),expected.as_bytes(),"{kind:?}, cap={cap}, count={count}, alias={alias}, avx2={avx2}");}
        }}}
    }
}

#[cfg(all(target_os="linux",target_arch="x86_64"))]
#[test]
fn native_f64_loops_and_bitwise_copy_preserve_qword_lanes(){
    use VecLoopKind::*;
    let mut modes=vec![false];if std::arch::is_x86_feature_detected!("avx2"){modes.push(true);}
    // Exactly representable operands: this checks lane/stride/tail handling,
    // not general fused/nonfused IEEE-754 equivalence or a fast-math contract.
    for kind in [AddF64,FmaF64,CopyFillI64,DynAddF64 {len_slot:3},ScaleBiasF64 {mul_bits:2.0f64.to_bits(),add_bits:1.0f64.to_bits(),dyn_len_slot:None}] {
        if matches!(kind,FmaF64)&&!std::arch::is_x86_feature_detected!("fma"){continue;}
        for cap in [1,3,4,5,9] {
            let a:Vec<_>=(0..cap).map(|j|(j as f64)+1.0).collect();let b:Vec<_>=(0..cap).map(|j|-(j as f64)-2.0).collect();
            let run=if kind.dyn_len_slot().is_some(){2.min(cap)}else{cap};let mut expected=vec![7.0f64;cap];
            for j in 0..run{expected[j]=match kind{AddF64|DynAddF64 {..}=>a[j]+b[j],FmaF64=>a[j].mul_add(b[j],7.0),CopyFillI64=>a[j],ScaleBiasF64 {..}=>a[j]*2.0+1.0,_=>unreachable!()};}
            let lit=|slot,values:&[f64]|SirStmt::Let {slot,init:SirExpr::ArrayLit {slot,elems:values.iter().map(|v|SirExpr::FloatBits(v.to_bits())).collect()}};
            let mut body=vec![lit(0,&vec![7.0;cap]),lit(1,&a),lit(2,&b),SirStmt::Let {slot:3,init:i(2)},op(kind,cap,matches!(kind,AddF64|FmaF64|DynAddF64 {..}).then_some(2))];
            for j in 0..cap{body.push(SirStmt::Expr(c(StdFn::Println,vec![i(0),c(StdFn::FloatToBits,vec![SirExpr::Index {base_slot:0,idx:Box::new(i(j as i64)),elem_size:8}])])));}
            body.push(ret());let q=p(vec![arr(true,cap),arr(true,cap),arr(true,cap),Type::int()],body);
            let expected:String=expected.iter().map(|v|format!("{}\n",v.to_bits() as i64)).collect();
            for &avx2 in &modes{assert_eq!(native(&q,avx2),expected.as_bytes(),"{kind:?}, cap={cap}, avx2={avx2}");}
        }
    }
}

#[path = "support/spawn.rs"]
mod spawn;
