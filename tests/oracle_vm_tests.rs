#![forbid(unsafe_code)]
use golda::ast::*;
use golda::oracle_vm::{Limits, PreparedProgram, Scratch};
use golda::reference_eval::{self, Comparison, EvalError, Value};

fn program() -> CompiledProgram {
    golda::compile_to_sir_with_tier("pure fn f(a: int,b: int) -> int { return a }\nfn main() -> int { return f(0, 0) }",OptTier::O0).unwrap()
}
fn function(p: &mut CompiledProgram) -> &mut SirFunc { p.funcs.iter_mut().find(|f|f.name=="f").unwrap() }
fn bin(op: BinOp, a: SirExpr, b: SirExpr) -> SirExpr {
    SirExpr::Binary { op, lhs:Box::new(a), rhs:Box::new(b), lhs_iv:Interval::full_i64(),rhs_iv:Interval::full_i64() }
}
fn check(p: &CompiledProgram, name:&str, args:&[Value], fuel:usize) {
    let vm=PreparedProgram::new(p).unwrap();
    let mut a=fuel;let mut b=fuel;
    let tree=reference_eval::evaluate(p,name,args,&mut a);
    let bytecode=vm.execute(name,args,&mut b,&mut Scratch::default());
    assert_eq!(tree,bytecode,"{name}({args:?}) fuel={fuel}");
    assert_eq!(a,b,"semantic fuel units differ: {name}({args:?}), fuel={fuel}");
}

#[test]
fn integer_and_boolean_boundary_operations_tree_vm_agree() {
    let mut p=program();
    for op in [BinOp::Add,BinOp::Sub,BinOp::Mul,BinOp::Div,BinOp::Rem,BinOp::SafeDiv,
        BinOp::BitAnd,BinOp::BitOr,BinOp::BitXor,BinOp::Shl,BinOp::Shr,
        BinOp::Eq,BinOp::Ne,BinOp::Lt,BinOp::Le,BinOp::Gt,BinOp::Ge] {
        let f=function(&mut p);
        f.ret_ty=if matches!(op,BinOp::Eq|BinOp::Ne|BinOp::Lt|BinOp::Le|BinOp::Gt|BinOp::Ge) {Type::Bool} else {Type::int()};
        f.body=vec![SirStmt::Return(Some(bin(op,SirExpr::Var(0),SirExpr::Var(1))))];
        let vm=PreparedProgram::new(&p).unwrap();let mut scratch=Scratch::default();
        for a in [i64::MIN,i64::MIN+1,-65,-1,0,1,63,64,i64::MAX] {
            for b in [i64::MIN,-65,-1,0,1,63,64,65,i64::MAX] {
                let args=[Value::Int(a),Value::Int(b)];
                let tree=reference_eval::evaluate(&p,"f",&args,&mut 100);
                assert_eq!(tree,vm.execute("f",&args,&mut 100,&mut scratch),"{op:?}: {a}, {b}");
            }
        }
    }
    for op in [BinOp::And,BinOp::Or,BinOp::Eq,BinOp::Ne] {
        let f=function(&mut p);f.ret_ty=Type::Bool;
        f.body=vec![SirStmt::Return(Some(bin(op,SirExpr::Bool(true),SirExpr::Bool(false))))];
        for fuel in 0..10 { check(&p,"f",&[Value::Int(0),Value::Int(0)],fuel); }
    }
}

#[test]
fn loops_calls_nested_break_continue_and_exact_fuel_units() {
    let mut p=program();
    let f=function(&mut p);
    f.body=vec![
        SirStmt::While { cond:bin(BinOp::Lt,SirExpr::Var(0),SirExpr::Var(1)), body:vec![
            SirStmt::Assign { slot:0,val:bin(BinOp::Add,SirExpr::Var(0),SirExpr::Int(1)) },
            SirStmt::If { cond:bin(BinOp::Eq,SirExpr::Var(0),SirExpr::Int(2)),then_body:vec![SirStmt::Continue],else_body:vec![] },
            SirStmt::While { cond:SirExpr::Bool(true),body:vec![SirStmt::Break] },
            SirStmt::If { cond:bin(BinOp::Gt,SirExpr::Var(0),SirExpr::Int(3)),then_body:vec![SirStmt::Break],else_body:vec![] },
        ] },
        SirStmt::Return(Some(SirExpr::Var(0))),
    ];
    p.funcs.iter_mut().find(|f|f.name=="main").unwrap().body=vec![SirStmt::Return(Some(SirExpr::Call {func_name:"f".to_owned(),args:vec![SirExpr::Int(0),SirExpr::Int(10)]}))];
    for fuel in 0..200 { check(&p,"main",&[],fuel); }
}

#[test]
fn short_circuit_and_select_do_not_execute_dead_unsupported_or_trapping_nodes() {
    let mut p=program();
    for (op,lhs) in [(BinOp::And,false),(BinOp::Or,true)] {
        let f=function(&mut p);f.ret_ty=Type::Bool;
        f.body=vec![SirStmt::Return(Some(bin(op,SirExpr::Bool(lhs),SirExpr::FloatBits(0))))];
        for fuel in 0..12 { check(&p,"f",&[Value::Int(0),Value::Int(0)],fuel); }
    }
    for cond in [false,true] {
        function(&mut p).ret_ty=Type::int();
        function(&mut p).body=vec![SirStmt::Return(Some(SirExpr::Select {
            cond:Box::new(SirExpr::Bool(cond)),
            then_val:Box::new(if cond {SirExpr::Int(42)} else {bin(BinOp::Div,SirExpr::Int(1),SirExpr::Int(0))}),
            else_val:Box::new(if cond {SirExpr::FloatBits(0)} else {SirExpr::Int(42)}),
        }))];
        for fuel in 0..12 { check(&p,"f",&[Value::Int(0),Value::Int(0)],fuel); }
    }
}

#[test]
fn scratch_reset_prevents_initialization_leaks_after_return_and_error() {
    let mut p=program();
    function(&mut p).body=vec![SirStmt::Return(Some(SirExpr::Var(0)))];
    let mut g=function(&mut p).clone();g.name="g".to_owned();g.params.clear();p.funcs.push(g);
    let vm=PreparedProgram::new(&p).unwrap();let mut scratch=Scratch::default();
    for _ in 0..10 {
        assert_eq!(vm.execute("f",&[Value::Int(99),Value::Int(0)],&mut 100,&mut scratch),Ok(Value::Int(99)));
        assert_eq!(vm.execute("g",&[],&mut 100,&mut scratch),Err(EvalError::Uninitialized));
        assert_eq!(vm.execute("f",&[Value::Bool(true),Value::Int(0)],&mut 100,&mut scratch),Err(EvalError::Type));
        assert_eq!(vm.execute("f",&[Value::Int(99),Value::Int(0)],&mut 0,&mut scratch),Err(EvalError::Fuel));
    }
}

#[test]
fn snapshot_and_transitive_callee_bodies_are_owned_not_stale_borrows() {
    let mut p=program();
    p.funcs.iter_mut().find(|f|f.name=="main").unwrap().body=vec![SirStmt::Return(Some(SirExpr::Call {func_name:"f".to_owned(),args:vec![SirExpr::Int(7),SirExpr::Int(0)]}))];
    let before=PreparedProgram::new(&p).unwrap();
    function(&mut p).body=vec![SirStmt::Return(Some(SirExpr::Int(99)))];
    let after=PreparedProgram::new(&p).unwrap();
    p.funcs.clear();
    assert!(matches!(golda::oracle_vm::compare_call(&before,&after,"main",&[],100),Comparison::Mismatch {baseline:Value::Int(7),candidate:Value::Int(99)}));
}

#[test]
fn limits_are_checked_during_preparation_and_execution() {
    let p=program();
    for limits in [
        Limits { functions:0,..Limits::default() },
        Limits { instructions:1,..Limits::default() },
        Limits { preparation_tasks:0,..Limits::default() },
        Limits { locals_per_frame:0,..Limits::default() },
        Limits { symbol_bytes:0,..Limits::default() },
    ] { assert!(matches!(PreparedProgram::with_limits(&p,limits),Err(EvalError::ResourceLimit))); }
    for limits in [
        Limits { frames:0,..Limits::default() },
        Limits { live_locals:0,..Limits::default() },
        Limits { values:1,..Limits::default() },
    ] {
        let vm=PreparedProgram::with_limits(&p,limits).unwrap();
        assert_eq!(vm.execute("f",&[Value::Int(0),Value::Int(0)],&mut 100,&mut Scratch::default()),Err(EvalError::ResourceLimit));
    }
}

#[test]
fn deep_preparation_and_recursion_use_explicit_stacks() {
    let mut p=program();let f=function(&mut p);
    let mut e=SirExpr::Int(7);
    for _ in 0..1500 { e=SirExpr::Unary {op:UnaryOp::Neg,expr:Box::new(e)}; }
    f.body=vec![SirStmt::Return(Some(e))];
    assert!(matches!(PreparedProgram::new(&p),Err(EvalError::ResourceLimit)));
    let vm=PreparedProgram::with_limits(&p,Limits {nesting:2000,..Limits::default()}).unwrap();
    assert_eq!(vm.execute("f",&[Value::Int(0),Value::Int(0)],&mut 10_000,&mut Scratch::default()),Ok(Value::Int(7)));
    function(&mut p).body=vec![SirStmt::Return(Some(SirExpr::Call {func_name:"f".to_owned(),args:vec![SirExpr::Var(0),SirExpr::Var(1)]}))];
    let vm=PreparedProgram::with_limits(&p,Limits {frames:2000,..Limits::default()}).unwrap();
    assert_eq!(vm.execute("f",&[Value::Int(0),Value::Int(0)],&mut 50_000,&mut Scratch::default()),Err(EvalError::ResourceLimit));
}

#[test]
fn errors_and_fuel_exhaustion_never_become_equivalence() {
    let mut p=program();function(&mut p).body=vec![SirStmt::Return(Some(SirExpr::StdCall {func:golda::stdlib::StdFn::ClockNs,args:vec![]}))];
    let vm=PreparedProgram::new(&p).unwrap();
    assert!(matches!(golda::oracle_vm::compare_call(&vm,&vm,"f",&[Value::Int(0),Value::Int(0)],100),Comparison::Inconclusive {baseline:Err(EvalError::Unsupported),candidate:Err(EvalError::Unsupported)}));
    assert!(matches!(golda::oracle_vm::compare_call(&vm,&vm,"main",&[],0),Comparison::Inconclusive {baseline:Err(EvalError::Fuel),candidate:Err(EvalError::Fuel)}));
    assert!(matches!(golda::oracle_vm::compare_call(&vm,&vm,"missing",&[],100),Comparison::Inconclusive {baseline:Err(EvalError::MissingFunction),candidate:Err(EvalError::MissingFunction)}));
}

#[test]
fn raw_type_bounds_arity_missing_callee_and_unary_errors_match_tree() {
    let mut p=program();
    for expr in [
        SirExpr::Var(usize::MAX),
        SirExpr::Unary {op:UnaryOp::Not,expr:Box::new(SirExpr::Int(0))},
        SirExpr::Unary {op:UnaryOp::BitNot,expr:Box::new(SirExpr::Int(i64::MIN))},
        SirExpr::Unary {op:UnaryOp::Neg,expr:Box::new(SirExpr::Int(i64::MIN))},
        bin(BinOp::Add,SirExpr::Bool(true),SirExpr::Int(0)),
        bin(BinOp::And,SirExpr::Bool(true),SirExpr::Int(0)),
        SirExpr::Call {func_name:"missing".to_owned(),args:vec![SirExpr::Int(0)]},
        SirExpr::Call {func_name:"main".to_owned(),args:vec![SirExpr::Int(0)]},
    ] {
        function(&mut p).body=vec![SirStmt::Return(Some(expr))];
        for fuel in 0..12 {check(&p,"f",&[Value::Int(0),Value::Int(0)],fuel);}
    }
    for fuel in 0..10 {
        check(&p,"f",&[],fuel);
        check(&p,"missing",&[],fuel);
    }
}

#[cfg(unix)]
#[test]
fn deterministic_generated_tree_vm_o0_o3_native_corpus() {
    use golda::cpu::CpuFeatures;
    use std::os::unix::fs::PermissionsExt;
    let mut seed=0x4f5241434c45u64;
    for case in 0..32 {
        seed=seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let a=((seed>>32)%200) as i64-100;let b=(seed%31) as i64+1;
        let op=["+","-","*","^","&","|"][case%6];
        let src=format!("pure fn f(a: int,b: int) -> int {{ return ((a {op} b) ^ (a >> 3)) & 255 }}\nfn main() -> int {{ return f({a},{b}) }}");
        let baseline=golda::compile_to_sir_with_tier(&src,OptTier::O0).unwrap();
        let expected=reference_eval::evaluate(&baseline,"main",&[],&mut 10_000).unwrap();
        let vm=PreparedProgram::new(&baseline).unwrap();
        assert_eq!(vm.execute("main",&[],&mut 10_000,&mut Scratch::default()),Ok(expected.clone()));
        for tier in [OptTier::O0,OptTier::O3] {
            let art=golda::compile_source_with_options(&src,TargetOs::LinuxX86_64,CpuFeatures::baseline(),tier,None).unwrap();
            let vm=PreparedProgram::new(&art.program).unwrap();
            assert_eq!(vm.execute("main",&[],&mut 10_000,&mut Scratch::default()),Ok(expected.clone()));
            let path=std::env::temp_dir().join(format!("golda_vm_{}_{}_{tier:?}",std::process::id(),case));
            std::fs::write(&path,&art.bytes).unwrap();
            std::fs::set_permissions(&path,std::fs::Permissions::from_mode(0o700)).unwrap();
            let out=(0..20).find_map(|attempt|match std::process::Command::new(&path).output() {
                Ok(out)=>Some(out),
                Err(e) if e.raw_os_error()==Some(26) && attempt<19=>{std::thread::sleep(std::time::Duration::from_millis(2));None},
                Err(e)=>panic!("{}: {e}",path.display()),
            }).unwrap();
            std::fs::remove_file(path).unwrap();
            let Value::Int(expected)=expected else {panic!("integer result")};
            assert_eq!(out.status.code(),Some(expected as i32),"case {case} {tier:?}");
        }
    }
}

#[test]
fn capsules_are_exact_immutable_replay_not_name_only_cache() {
    use golda::oracle_capsule::{Case,ScalarCapsule,Verdict};
    let mut p=program();
    let cases=vec![
        Case {id:1,arguments:vec![Value::Int(i64::MIN),Value::Int(-1)],fuel:100},
        Case {id:2,arguments:vec![Value::Int(0),Value::Int(0)],fuel:100},
        Case {id:3,arguments:vec![Value::Int(i64::MAX),Value::Int(1)],fuel:100},
    ];
    let same=ScalarCapsule::capture(&p,&p,"f",&cases).unwrap();
    assert_eq!(same.replay().agreements(),3);
    let mut q=p.clone();function(&mut q).body=vec![SirStmt::Return(Some(SirExpr::Int(55)))];
    let changed=ScalarCapsule::capture(&p,&q,"f",&cases).unwrap();
    p.funcs.clear();q.funcs.clear();
    let report=changed.replay();
    assert!(report.has_mismatch());
    assert!(matches!(report.cases[0].verdict,Verdict::Mismatch {..}));
    assert_eq!(report,changed.replay());
    assert_eq!(same.replay().agreements(),3);
}

#[test]
fn capsule_limits_duplicate_case_ids_and_unknowns_are_explicit() {
    use golda::oracle_capsule::{Case,ScalarCapsule,Verdict};
    let p=program();
    let case=Case {id:1,arguments:vec![],fuel:100};
    assert!(matches!(ScalarCapsule::capture(&p,&p,"main",&[case.clone(),case.clone()]),Err(EvalError::Type)));
    assert!(matches!(ScalarCapsule::capture(&p,&p,"main",&vec![case;65]),Err(EvalError::ResourceLimit)));
    assert!(matches!(ScalarCapsule::capture(&p,&p,"main",&[Case {id:0,arguments:vec![],fuel:1_000_001}]),Err(EvalError::ResourceLimit)));
    let unknown=ScalarCapsule::capture(&p,&p,"f",&[Case {id:42,arguments:vec![Value::Int(0),Value::Int(0)],fuel:0}]).unwrap().replay();
    assert_eq!(unknown.agreements(),0);assert_eq!(unknown.inconclusive(),1);
    assert_eq!(unknown.cases[0].id,42);
    assert_eq!(unknown.cases[0].verdict,Verdict::Inconclusive);
    assert_eq!(unknown.cases[0].baseline.tree,Err(EvalError::Fuel));
    assert_eq!(unknown.cases[0].candidate.bytecode,Err(EvalError::Fuel));
    assert!(!unknown.has_mismatch());
}

#[test]
fn explicit_oracle_stacks_work_on_a_small_host_thread_stack() {
    let mut p=program();let mut e=SirExpr::Int(7);
    for _ in 0..1500 {e=SirExpr::Unary {op:UnaryOp::Neg,expr:Box::new(e)};}
    function(&mut p).body=vec![SirStmt::Return(Some(e))];
    std::thread::scope(|scope| {
        let p=&p;
        std::thread::Builder::new().stack_size(128*1024).spawn_scoped(scope,move || {
            let vm=PreparedProgram::with_limits(p,Limits {nesting:2000,..Limits::default()}).unwrap();
            assert_eq!(vm.execute("f",&[Value::Int(0),Value::Int(0)],&mut 10_000,&mut Scratch::default()),Ok(Value::Int(7)));
        }).unwrap().join().unwrap();
    });
    // Drop the input SIR outside the small-stack thread: its Box tree is still
    // recursive Rust data. The VM does not claim to fix raw SIR destruction.
}

#[test]
fn check_command_reports_dual_engine_coverage_without_upgrading_unknowns() {
    // Expectations follow the P7 hook-expansion phase-2 diagnostic:
    // `check` now prints the check_function_capsule verdict (the same
    // dual-engine replay as the O3 Phase E backstop) instead of the
    // former ScalarCapsule counts. The honesty property is unchanged:
    // an inconclusive case is reported inconclusive, never agreed.
    for (case,source,expected) in [
        ("scalar","fn main() -> int { return 7 }","tree/bytecode capsule: 1 agreed case(s)"),
        ("io","fn main() -> int { println(\"hello\")\nreturn 0 }","tree/bytecode capsule: inconclusive: CaseInconclusive { case: 0 }"),
    ] {
        let path=std::env::temp_dir().join(format!("golda_capsule_check_{}_{case}.gld",std::process::id()));
        std::fs::write(&path,source).unwrap();
        let out=std::process::Command::new(env!("CARGO_BIN_EXE_golda")).args(["check","-O3"]).arg(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
        let stdout=String::from_utf8(out.stdout).unwrap();
        assert!(stdout.contains(expected),"{stdout}");
        if case=="io" {assert!(!stdout.contains("agreed case(s)"),"inconclusive must not be upgraded to agreed: {stdout}");}
    }
}
