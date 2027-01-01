#![forbid(unsafe_code)]
use golda::ast::*;
use golda::cpu::CpuFeatures;
use golda::reference_eval::{evaluate,EvalError,Value};
use golda::sir_verify::{verify_program,verify_target};

fn execute_retry(path:&std::path::Path)->std::process::Output {
    crate::spawn::try_output_command(crate::spawn::executable_command(path), path)
        .unwrap_or_else(|error| panic!("execute {}: {error}", path.display()))
}

fn sir(src:&str)->CompiledProgram { golda::compile_to_sir_with_tier(src,OptTier::O0).unwrap() }
fn simple()->CompiledProgram { sir("pure fn f(a: int) -> int { return a }\nfn main() -> int { return f(7) }") }

#[test]
fn stale_foreign_and_nominal_arena_handles() {
    use golda::checked_arena::CheckedArena;
    struct Slot(usize);
    struct Block(usize);
    let mut slots=CheckedArena::new().unwrap();
    let mut foreign=CheckedArena::new().unwrap();
    let h=slots.insert(Slot(1));
    assert!(foreign.get(h).is_none());
    let other=foreign.insert(Slot(8));
    assert!(slots.get(other).is_none());
    assert_eq!(slots.remove(h).unwrap().0,1);
    let fresh=slots.insert(Slot(2));
    assert!(slots.get(h).is_none());
    assert!(slots.remove(h).is_none());
    assert!(slots.get_mut(h).is_none());
    slots.get_mut(fresh).unwrap().0=3;
    // Growth cannot invalidate a live handle, but no mutable borrow can coexist
    // with insert/remove under Rust's borrow checker.
    for n in 0..10_000 { slots.insert(Slot(n)); }
    assert_eq!(slots.get(fresh).unwrap().0,3);
    let mut blocks=CheckedArena::new().unwrap();
    let block=blocks.insert(Block(9));
    assert_eq!(blocks.get(block).unwrap().0,9);
    // slots.get(block) is intentionally a Rust type error.
}

#[test]
fn verifier_rejects_corrupt_representation_before_emission() {
    let p=simple();
    verify_program(&p).unwrap();
    let mut q=p.clone();
    q.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::Var(usize::MAX)))];
    assert_eq!(verify_program(&q).unwrap_err().code,"E0901");
    assert_eq!(golda::codegen_aarch64::emit_linux_aarch64_elf(&q).unwrap_err().code,"E0901");
    assert_eq!(golda::codegen_x86_64::CodegenX86_64::emit_binary(&q,TargetOs::LinuxX86_64).unwrap_err().code,"E0901");
    let mut q=p.clone();
    q.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::Call { func_name:"missing".into(),args:vec![] }))];
    assert!(verify_program(&q).is_err());
    let mut q=p.clone();
    q.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::Call { func_name:"f".into(),args:vec![] }))];
    assert!(verify_program(&q).is_err());
    let mut q=p.clone();
    q.funcs[0].params[0].2=usize::MAX;
    assert!(verify_program(&q).is_err());
    let mut q=p.clone();
    q.funcs[0].locals[0].qword_count=usize::MAX;
    assert!(verify_program(&q).is_err());
    let mut q=p.clone();
    q.funcs[0].body=vec![SirStmt::Break];
    assert!(verify_program(&q).is_err());
    let mut q=p.clone();
    q.funcs[0].body=vec![SirStmt::CfgGraph { entry:0,blocks:vec![SirCfgBlock { id:0,stmts:vec![],term:SirCfgTerm::Jump(1) }] }];
    assert!(verify_program(&q).is_err());
    let mut q=p.clone();
    q.funcs[0].body=vec![SirStmt::Return(None)];
    assert!(verify_program(&q).is_err());
    let mut q=p;
    q.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StrId(usize::MAX)))];
    assert!(verify_program(&q).is_err());
}

#[test]
fn unsupported_backends_fail_closed_expressions_and_statements() {
    for target in [TargetOs::LinuxAarch64,TargetOs::LinuxRiscv64] {
        let p=simple();
        verify_target(&p,target).unwrap();
        for body in [
            vec![SirStmt::Expr(SirExpr::FloatBits(0)),SirStmt::Return(Some(SirExpr::Int(0)))],
            vec![SirStmt::While { cond:SirExpr::Bool(false),body:vec![] }],
            vec![SirStmt::Expr(SirExpr::StdCall { func:golda::stdlib::StdFn::Println,args:vec![SirExpr::Int(0),SirExpr::Int(1)] })],
        ] {
            let mut q=p.clone(); q.funcs[0].body=body;
            assert_eq!(verify_target(&q,target).unwrap_err().code,"E0902");
            let result=match target {
                TargetOs::LinuxAarch64=>golda::codegen_aarch64::emit_linux_aarch64_elf(&q),
                _=>golda::codegen_riscv64::emit_linux_riscv64_elf(&q),
            };
            assert_eq!(result.unwrap_err().code,"E0902");
        }
    }
}

#[test]
fn interval_extremes_and_exhaustive_small_domain() {
    let min=Interval::range(i128::MIN,i128::MIN);
    let all=Interval::range(i128::MIN,i128::MAX);
    for result in [min.div(Interval::exact(-1)),min.rem(min),min.div(Interval::range(-1,1)),
        min.sub(Interval::exact(1)),all.add(Interval::exact(1)),all.mul(Interval::exact(2))] {
        assert_eq!((result.lo,result.hi),(i128::MIN,i128::MAX));
        assert!(!result.non_zero);
    }
    let masked=Interval::range(0,i128::MAX).bit_and(Interval::exact(255));
    assert_eq!((masked.lo,masked.hi),(0,255));
    for a in -5..=5 { for b in a..=5 { for c in -5..=5 { for d in c..=5 {
        let x=Interval::range(a,b); let y=Interval::range(c,d);
        let results=[x.add(y),x.sub(y),x.mul(y),x.div(y),x.rem(y)];
        for i in a..=b { for j in c..=d {
            let vals=[i+j,i-j,i*j,if j==0 {0} else {i/j},if j==0 {0} else {i%j}];
            for (iv,v) in results.iter().zip(vals) {
                assert!(iv.lo<=v && v<=iv.hi,"{x:?}, {y:?}: {iv:?} misses {v}");
                assert!(!iv.non_zero || v!=0);
            }
        } }
    } } } }
}

#[test]
fn oracle_is_fuel_bounded_and_never_invents_zero() {
    let mut p=simple();
    assert_eq!(evaluate(&p,"f",&[Value::Int(-7)],&mut 100).unwrap(),Value::Int(-7));
    assert_eq!(evaluate(&p,"f",&[],&mut 100),Err(EvalError::Arity));
    assert_eq!(evaluate(&p,"f",&[Value::Int(0)],&mut 0),Err(EvalError::Fuel));
    p.funcs[0].params.clear();
    assert_eq!(evaluate(&p,"f",&[],&mut 100),Err(EvalError::Uninitialized));
    p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::FloatBits(0)))];
    assert_eq!(evaluate(&p,"f",&[],&mut 100),Err(EvalError::Type));
    p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall {func:golda::stdlib::StdFn::ClockNs,args:vec![]}))];
    assert_eq!(evaluate(&p,"f",&[],&mut 100),Err(EvalError::Unsupported));
    p.funcs[0].body=vec![SirStmt::While { cond:SirExpr::Bool(true),body:vec![] }];
    assert_eq!(evaluate(&p,"f",&[],&mut 100),Err(EvalError::Fuel));
}

#[test]
fn deterministic_scalar_differential_oracle_o0_o3_and_native_execution() {
    use std::os::unix::fs::PermissionsExt;
    let mut seed=0x414245u64;
    for case in 0..32 {
        seed=seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let a=((seed>>32)%200) as i64-100;
        let b=(seed%17) as i64+1;
        let op=["+","-","*","^","&","|"][case%6];
        let src=format!("pure fn calc(a: int,b: int) -> int {{ return ((a {op} b) ^ (a >> 3)) & 255 }}\nfn main() -> int {{ return calc({a},{b}) }}");
        let p=sir(&src);
        let expected=evaluate(&p,"main",&[],&mut 10000).unwrap();
        for tier in [OptTier::O0,OptTier::O3] {
            let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
            assert_eq!(evaluate(&art.program,"main",&[],&mut 10000).unwrap(),expected,"case {case} {tier:?}");
            let path=std::env::temp_dir().join(format!("golda_safety_{}_{}_{tier:?}",std::process::id(),case));
            std::fs::write(&path,&art.bytes).unwrap();
            std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
            let mut output=None;
            'golda_spawn_19: {
    match  crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&path))), std::path::Path::new(&(&path)))  {

                    Ok(o)=> { output=Some(o);break 'golda_spawn_19; }

                    Err(e)=>panic!("native execution: {e}"),

    }
}
            std::fs::remove_file(&path).unwrap();
            let Value::Int(expected)=expected else { panic!("integer result"); };
            assert_eq!(output.unwrap().status.code(),Some(expected as i32),"case {case} {tier:?}");
        }
    }
}

#[test]
fn safe_division_min_and_zero_agree_with_diagnostic_native() {
    use std::os::unix::fs::PermissionsExt;
    let src="pure fn f(a: int,b: int) -> int { return a /? b }\nfn main() -> int { return f(0x8000000000000000,-1) }";
    let p=sir(src);
    for (a,b,want) in [(i64::MIN,-1,0),(12,0,0),(-12,3,-4)] {
        assert_eq!(evaluate(&p,"f",&[Value::Int(a),Value::Int(b)],&mut 100).unwrap(),Value::Int(want));
    }
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
    let art=golda::compile_source_with_options(src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
    let path=std::env::temp_dir().join(format!("golda_safety_div_{}_{tier:?}",std::process::id()));
    std::fs::write(&path,&art.bytes).unwrap();
    std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
    let out=execute_retry(&path);
    std::fs::remove_file(path).unwrap();
    assert_eq!(out.status.code(),Some(0),"{tier:?}");
    }
}

#[test]
fn bounded_validation_never_counts_skipped_work_as_a_proof() {
    let p=simple();
    assert_eq!(golda::trust::validate_translation_equivalence(&p,&p).unwrap(),1);
    let mut q=p.clone();
    q.funcs.iter_mut().find(|f|f.name=="main").unwrap().body=vec![SirStmt::Return(Some(SirExpr::Int(99)))];
    assert!(golda::trust::validate_translation_equivalence(&p,&q).is_err());
    let mut q=p.clone();
    q.funcs.iter_mut().find(|f|f.name=="main").unwrap().body=vec![SirStmt::Expr(SirExpr::FloatBits(0))];
    assert_eq!(golda::trust::validate_translation_equivalence(&p,&q).unwrap(),0);
    q.funcs.iter_mut().find(|f|f.name=="main").unwrap().body=vec![SirStmt::While { cond:SirExpr::Bool(true),body:vec![] }];
    assert_eq!(golda::trust::validate_translation_equivalence(&p,&q).unwrap(),0);
}

#[test]
fn recursive_oracle_has_an_independent_depth_limit() {
    let mut p=simple();
    p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::Call { func_name:"f".into(),args:vec![SirExpr::Var(0)] }))];
    let mut fuel=usize::MAX;
    assert_eq!(evaluate(&p,"f",&[Value::Int(0)],&mut fuel),Err(EvalError::ResourceLimit));
}

#[test]
fn rv64_branch_range_is_rejected_not_truncated() {
    let mut p=simple();
    p.funcs[0].body=vec![
        SirStmt::If { cond:SirExpr::Bool(true),then_body:vec![SirStmt::Expr(SirExpr::Int(i64::MAX));600],else_body:vec![] },
        SirStmt::Return(Some(SirExpr::Int(0))),
    ];
    let d=golda::codegen_riscv64::emit_linux_riscv64_elf(&p).unwrap_err();
    assert_eq!(d.code,"E0902");
    assert!(d.title.contains("branch"));
}

#[test]
fn borrowed_seals_preserve_exact_object_and_target() {
    use golda::verified::VerifiedProgram;
    let mut p=simple();
    let seal=VerifiedProgram::new(&p).unwrap();
    assert!(std::ptr::eq(seal.program(),&p));
    assert!(seal.stats().expressions>0);
    let seal=seal.for_target(TargetOs::LinuxX86_64).unwrap();
    assert_eq!(seal.target(),TargetOs::LinuxX86_64);
    let raw=golda::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).unwrap();
    let checked=golda::codegen_x86_64::CodegenX86_64::emit_verified(&seal,&CpuFeatures::baseline(),false,false).unwrap();
    assert_eq!(raw,checked);
    assert_eq!(golda::codegen_aarch64::emit_verified(&seal).unwrap_err().code,"E0902");
    assert_eq!(golda::codegen_riscv64::emit_verified(&seal).unwrap_err().code,"E0902");
    // Once no receipt is used again, mutation is legal; it cannot revive a seal.
    p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::Var(usize::MAX)))];
    assert_eq!(VerifiedProgram::new(&p).err().unwrap().code,"E0901");
}

#[test]
fn child_iterator_is_exact_bidirectional_and_borrows_wide_nodes() {
    use golda::sir_verify::expr_children;
    let e=SirExpr::Call { func_name:"f".into(),args:vec![SirExpr::Int(1),SirExpr::Int(2),SirExpr::Int(3)] };
    let mut i=expr_children(&e);
    assert_eq!(i.len(),3);
    assert_eq!(i.next(),Some(&SirExpr::Int(1)));
    assert_eq!(i.next_back(),Some(&SirExpr::Int(3)));
    assert_eq!(i.len(),1);
    assert_eq!(i.next_back(),Some(&SirExpr::Int(2)));
    assert_eq!(i.len(),0);
    assert!(i.next().is_none());
    let e=SirExpr::Lea { base:None,index:Box::new(SirExpr::Int(4)),scale:1,disp:0 };
    assert_eq!(expr_children(&e).len(),1);
    assert_eq!(expr_children(&e).next_back(),Some(&SirExpr::Int(4)));
    assert_eq!(expr_children(&SirExpr::Int(9)).len(),0);
}

#[test]
fn iterative_verifier_enforces_depth_width_and_visit_budgets() {
    use golda::sir_verify::{verify_program_with_limits,verify_program_with_stats,VerificationLimits};
    let mut p=simple();
    // Frontend may fold f(7); construct a retained call to measure both lookups.
    p.funcs.iter_mut().find(|f|f.name=="main").unwrap().body=vec![SirStmt::Return(Some(SirExpr::Call { func_name:"f".into(),args:vec![SirExpr::Int(7)] }))];
    let stats=verify_program_with_stats(&p).unwrap();
    assert_eq!(stats.functions,2);
    assert_eq!(stats.expressions,3); // f Var; main Call + Int
    assert_eq!(stats.statements,2);
    assert_eq!(stats.signature_lookups,2); // arity and result/argument checking
    assert!(verify_program_with_limits(&p,VerificationLimits { max_nodes:1,max_depth:256 }).is_err());
    let mut e=SirExpr::Int(1);
    for _ in 0..300 { e=SirExpr::Unary { op:UnaryOp::Neg,expr:Box::new(e) }; }
    p.funcs[0].body=vec![SirStmt::Return(Some(e))];
    // Input-driven verifier depth exhaustion is the E0905 resource class.
    let e=verify_program(&p).unwrap_err();
    assert_eq!(e.code,"E0905","{e:?}");
    assert!(e.label.contains("depth"),"{e:?}");
    let mut p=simple();
    p.funcs[0].body=vec![SirStmt::Expr(SirExpr::Int(0));100];
    assert!(verify_program_with_limits(&p,VerificationLimits { max_nodes:20,max_depth:256 }).is_err());
}

#[test]
fn iterative_verifier_checks_cfg_return_abi_not_only_edges() {
    let mut p=simple();
    p.funcs[0].body=vec![SirStmt::CfgGraph { entry:0,blocks:vec![SirCfgBlock {
        id:0,stmts:vec![],term:SirCfgTerm::Return(None),
    }] }];
    assert!(verify_program(&p).unwrap_err().title.contains("return"));
    p.funcs[0].body=vec![SirStmt::CfgGraph { entry:0,blocks:vec![SirCfgBlock {
        id:0,stmts:vec![],term:SirCfgTerm::Return(Some(SirExpr::FloatBits(0))),
    }] }];
    assert!(verify_program(&p).unwrap_err().title.contains("ABI"));
}

#[test]
fn structured_oracle_comparison_preserves_unknown_reasons() {
    use golda::reference_eval::{compare_call,Comparison};
    let p=simple();
    assert!(matches!(compare_call(&p,&p,"main",&[],100),Comparison::AgreeOnCase { value:Value::Int(7) }));
    assert!(matches!(compare_call(&p,&p,"missing",&[],100),Comparison::Inconclusive {
        baseline:Err(EvalError::MissingFunction),candidate:Err(EvalError::MissingFunction),
    }));
    assert!(matches!(compare_call(&p,&p,"main",&[],0),Comparison::Inconclusive {
        baseline:Err(EvalError::Fuel),candidate:Err(EvalError::Fuel),
    }));
    let mut q=p.clone();
    q.funcs.iter_mut().find(|f|f.name=="main").unwrap().body=vec![SirStmt::Return(Some(SirExpr::Int(99)))];
    assert!(matches!(compare_call(&p,&q,"main",&[],100),Comparison::Mismatch { baseline:Value::Int(7),candidate:Value::Int(99) }));
}

#[test]
fn intrinsic_arity_is_checked_before_constant_folding() {
    for expr in ["std.math.abs(1,2)","std.bits.popcnt()","std.math.fma(1.0,2.0)","std.crypto.crc32c(\"x\",1)"] {
        let src=format!("fn main() -> int {{ let x = {expr}\nreturn 0 }}");
        let err=golda::compile_to_sir_with_tier(&src,OptTier::O0).err().expect("invalid arity must fail");
        assert!(err.contains("E0113"),"{expr}: {err}");
    }
    for expr in ["buf_write(b,\"bad\",1)","buf_read(b,0,1.0)","std.atomic.load(b,\"bad\")","std.mem.buf_fill(b,1.0)"] {
        let src=format!("fn main() -> int {{ let b = alloc_buf(8)\n{expr}\nfree_buf(b)\nreturn 0 }}");
        let err=golda::compile_to_sir_with_tier(&src,OptTier::O0).err().expect("invalid type must fail");
        assert!(err.contains("E0113"),"{expr}: {err}");
    }
}

#[test]
fn malformed_print_pairs_and_slice_descriptors_are_rejected() {
    use golda::stdlib::StdFn;
    for e in [
        SirExpr::StdCall { func:StdFn::Print,args:vec![SirExpr::Int(0)] },
        SirExpr::StdCall { func:StdFn::Print,args:vec![SirExpr::Int(4),SirExpr::Int(0)] },
        SirExpr::StdCall { func:StdFn::SliceGet { elem_size:0,signed:true,bits:64,is_f32:false },args:vec![SirExpr::Int(0);2] },
        SirExpr::StdCall { func:StdFn::SliceSum { elem_size:1,signed:true,bits:64 },args:vec![SirExpr::Int(0)] },
        SirExpr::StdCall { func:StdFn::SliceSet { elem_size:8,is_f32:true },args:vec![SirExpr::Int(0);3] },
    ] {
        let mut p=simple();p.funcs[0].body.insert(0,SirStmt::Expr(e));
        assert_eq!(verify_program(&p).unwrap_err().code,"E0901");
        assert!(golda::codegen_x86_64::CodegenX86_64::emit_binary(&p,TargetOs::LinuxX86_64).is_err());
    }
}

#[test]
fn unsupported_x86_runtime_intrinsic_never_returns_first_argument() {
    let src="fn main() -> int { return std.math.binom(black_box(8),2) }";
    for target in [TargetOs::LinuxX86_64,TargetOs::WindowsX86_64] {
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let err=golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None).err().expect("runtime Binom must fail closed");
            assert_eq!(err.code,"E0902");
            assert!(err.title.contains("Binom"));
        }
    }
}

#[test]
fn oracle_limits_expression_statement_depth_and_frame_allocation() {
    let mut p=simple();
    // D2 (Agent-4): depth ceilings aligned to the verifier canon
    // 256 (was 64 -- this pin asserted ResourceLimit at depth
    // 128). Depth 128 now computes; depth 300 still fails with
    // explicit ResourceLimit (the safety property this pin
    // guards: bounded, explicit, no crash/hang).
    let mut expr=SirExpr::Int(0);
    for _ in 0..128 { expr=SirExpr::Unary { op:UnaryOp::Neg,expr:Box::new(expr) }; }
    p.funcs[0].body=vec![SirStmt::Return(Some(expr))];
    assert_eq!(evaluate(&p,"f",&[Value::Int(0)],&mut {usize::MAX}),Ok(Value::Int(0)));
    let mut expr=SirExpr::Int(0);
    for _ in 0..300 { expr=SirExpr::Unary { op:UnaryOp::Neg,expr:Box::new(expr) }; }
    p.funcs[0].body=vec![SirStmt::Return(Some(expr))];
    assert_eq!(evaluate(&p,"f",&[Value::Int(0)],&mut {usize::MAX}),Err(EvalError::ResourceLimit));
    let mut body=vec![SirStmt::Return(Some(SirExpr::Int(0)))];
    for _ in 0..128 { body=vec![SirStmt::If { cond:SirExpr::Bool(true),then_body:body,else_body:vec![] }]; }
    p.funcs[0].body=body;
    assert_eq!(evaluate(&p,"f",&[Value::Int(0)],&mut {usize::MAX}),Ok(Value::Int(0)));
    let mut body=vec![SirStmt::Return(Some(SirExpr::Int(0)))];
    for _ in 0..300 { body=vec![SirStmt::If { cond:SirExpr::Bool(true),then_body:body,else_body:vec![] }]; }
    p.funcs[0].body=body;
    assert_eq!(evaluate(&p,"f",&[Value::Int(0)],&mut {usize::MAX}),Err(EvalError::ResourceLimit));
    let local=p.funcs[0].locals[0].clone();
    p.funcs[0].locals.resize(4097,local);
    assert_eq!(evaluate(&p,"f",&[Value::Int(0)],&mut {usize::MAX}),Err(EvalError::ResourceLimit));
}

#[test]
fn intrinsic_comptime_work_and_overflow_are_bounded() {
    use golda::stdlib::StdFn;
    use ComptimeVal::Int as I;
    assert!(StdFn::Binom.eval_comptime(&[I(i64::MAX),I(i64::MAX/2)]).is_none());
    assert!(StdFn::Binom.eval_comptime(&[I(4096),I(2048)]).is_none());
    assert!(StdFn::IsPrime.eval_comptime(&[I(2_305_843_009_213_693_951)]).is_none());
    assert!(StdFn::CosFixed.eval_comptime(&[I(i64::MAX)]).is_some());
    assert_eq!(StdFn::DivCeil.eval_comptime(&[I(i64::MAX),I(2)]),Some(I(4_611_686_018_427_387_904)));
    assert_eq!(StdFn::Base64EncodedLen.eval_comptime(&[I(i64::MAX)]),Some(I((((i64::MAX as i128+2)/3)*4) as i64)));
    assert!(StdFn::Lerp.eval_comptime(&[I(i64::MIN),I(i64::MAX),I(i64::MAX)]).is_some());
    assert!(StdFn::StrLen.eval_comptime(&[ComptimeVal::Str("x".repeat(1024*1024+1))]).is_none());
    let (mut a,mut b)=(0i64,1i64);
    for n in 0..500 {
        assert_eq!(StdFn::Fib.eval_comptime(&[I(n)]),Some(I(a)));
        (a,b)=(b,a.wrapping_add(b));
    }
    assert!(StdFn::Fib.eval_comptime(&[I(i64::MAX)]).is_some());
}

#[test]
fn integer_sqrt_native_boundary_corpus_all_tiers() {
    use std::os::unix::fs::PermissionsExt;
    let mut values=vec![i64::MIN,-1,0,1,2,3,4,15,16,17,i64::MAX];
    for r in [255i64,65535,1_000_000,3_037_000_499] {
        for d in [-1,0,1] { values.push(r*r+d); }
    }
    let mut src="fn main() -> int {\n".to_string();
    for n in values {
        // Independent division-based integer binary search, no FP or CTFE helper.
        let mut lo=0i64;let mut hi=3_037_000_500i64;
        if n>0 {
            while lo+1<hi { let mid=lo+(hi-lo)/2;if mid<=n/mid { lo=mid; } else { hi=mid; } }
        }
        let literal=if n==i64::MIN { "0x8000000000000000".to_string() } else { n.to_string() };
        src.push_str(&format!("assert_eq(std.math.isqrt(black_box({literal})),{lo})\n"));
    }
    src.push_str("return 0 }");
    for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
        let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
        let path=std::env::temp_dir().join(format!("golda_sqrt_{}_{tier:?}",std::process::id()));
        std::fs::write(&path,&art.bytes).unwrap();
        std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
        let out=execute_retry(&path);std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(),Some(0),"{tier:?}");
    }
}

#[test]
fn raw_disassembly_and_code_size_cannot_bypass_mandatory_validation(){
    use golda::codegen_x86_64::CodegenX86_64;
    let base=simple();
    let mut variants=Vec::new();
    let mut q=base.clone();q.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::Var(usize::MAX)))];variants.push(q);
    let mut q=base.clone();q.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::Var(0)))];q.funcs[0].params.clear();variants.push(q);
    let mut q=base.clone();q.funcs[0].locals[0].ty=Type::Bool;variants.push(q);
    let mut q=base.clone();q.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::StdCall {func:golda::stdlib::StdFn::DivOr,args:vec![]}))];variants.push(q);
    let mut q=base.clone();q.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::Binary {op:BinOp::Div,lhs:Box::new(SirExpr::Var(0)),rhs:Box::new(SirExpr::Int(0)),lhs_iv:Interval::full_i64(),rhs_iv:Interval::exact(0)}))];variants.push(q);
    for p in variants{
        assert!(CodegenX86_64::try_disassemble_program(&p,&CpuFeatures::baseline(),None).is_err());
        assert!(CodegenX86_64::disassemble_program(&p,&CpuFeatures::baseline(),None).starts_with("E0901:"));
        assert_eq!(CodegenX86_64::measure_function_code_size(&p,&CpuFeatures::baseline(),"f"),None);
    }
    assert!(CodegenX86_64::try_disassemble_program(&base,&CpuFeatures::baseline(),Some("f")).unwrap().contains("; === f @"));
    assert!(CodegenX86_64::measure_function_code_size(&base,&CpuFeatures::baseline(),"f").unwrap()>0);
}

#[path = "support/spawn.rs"]
mod spawn;
