#![forbid(unsafe_code)]
//! Both engines are independent of production FP policy, CTFE and emitters.
use golda::{ast::*,span::Span,stdlib::StdFn,reference_eval::{self,Value,EvalError,Comparison},oracle_vm::{PreparedProgram,Scratch}};
fn v(s:usize)->SirExpr{SirExpr::Var(s)}
fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
fn fbin(op:BinOp)->SirExpr{SirExpr::FloatBin {op,lhs:Box::new(v(0)),rhs:Box::new(v(1)),fast_math:false}}
fn p(ret:Type,n:usize,expr:SirExpr)->CompiledProgram{
    let locals:Vec<_>=(0..n).map(|s|LocalSlot {name:format!("a{s}"),ty:Type::float(),qword_count:1}).collect();
    CompiledProgram {funcs:vec![SirFunc {name:"f".into(),params:locals.iter().enumerate().map(|(s,l)|(l.name.clone(),l.ty.clone(),s)).collect(),ret_ty:ret,locals,body:vec![SirStmt::Return(Some(expr))],is_pure:true,is_async:false,span:Span::new(0,0)}],strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}
}
fn cases()->Vec<u64>{
    let mut out=vec![0,1,0x000f_ffff_ffff_ffff,0x0010_0000_0000_0000,0.5f64.to_bits(),1.0f64.to_bits(),1.5f64.to_bits(),2.5f64.to_bits(),4503599627370495.5f64.to_bits(),4503599627370496.0f64.to_bits(),(i64::MAX as f64).to_bits(),f64::MAX.to_bits(),f64::INFINITY.to_bits(),0x7ff8_0000_1234_5678,0x7ff0_0000_8765_4321];let negatives:Vec<_>=out.iter().map(|b|b|1<<63).collect();out.extend(negatives);out
}
fn check(p:&CompiledProgram,vm:&PreparedProgram,args:&[Value],fuel:usize)->Result<Value,EvalError>{let mut a=fuel;let mut b=fuel;let tree=reference_eval::evaluate(p,"f",args,&mut a);let bytecode=vm.execute("f",args,&mut b,&mut Scratch::default());assert_eq!(tree,bytecode,"args={args:?}, fuel={fuel}");assert_eq!(a,b,"fuel mismatch for {args:?}");tree}
#[test]
fn binary64_arithmetic_comparisons_and_exact_fuel_agree_between_engines(){
    let cases=cases();for op in [BinOp::Add,BinOp::Sub,BinOp::Mul,BinOp::Div,BinOp::Eq,BinOp::Ne,BinOp::Lt,BinOp::Le,BinOp::Gt,BinOp::Ge]{
        let ret=if matches!(op,BinOp::Add|BinOp::Sub|BinOp::Mul|BinOp::Div){Type::float()}else{Type::Bool};let p=p(ret,2,fbin(op));let vm=PreparedProgram::new(&p).unwrap();
        for a in &cases{for b in &cases{for fuel in [0,1,3,5,10]{let _=check(&p,&vm,&[Value::FloatBits(*a),Value::FloatBits(*b)],fuel);}}}
    }
}
#[test]
fn scalar_intrinsics_match_tree_and_vm_on_payload_and_boundary_matrix(){
    for op in [StdFn::FloatToBits,StdFn::FloatToInt,StdFn::Fsqrt,StdFn::RsqrtFast,StdFn::Fabs,StdFn::Ffloor,StdFn::Fceil,StdFn::Ftrunc,StdFn::Fround]{
        let ret=if matches!(op,StdFn::FloatToBits|StdFn::FloatToInt){Type::int()}else{Type::float()};let p=p(ret,1,c(op,vec![v(0)]));let vm=PreparedProgram::new(&p).unwrap();
        for b in cases(){for fuel in 0..9{let _=check(&p,&vm,&[Value::FloatBits(b)],fuel);}}
    }
    for op in [StdFn::Fmin,StdFn::Fmax,StdFn::Copysign]{let p=p(Type::float(),2,c(op,vec![v(0),v(1)]));let vm=PreparedProgram::new(&p).unwrap();for a in cases(){for b in cases(){let _=check(&p,&vm,&[Value::FloatBits(a),Value::FloatBits(b)],30);}}}
}
#[test]
fn independent_integer_mantissa_rounding_matches_host_over_deterministic_bit_patterns(){
    for op in [StdFn::Ffloor,StdFn::Fceil,StdFn::Ftrunc,StdFn::Fround]{
        let p=p(Type::float(),1,c(op,vec![v(0)]));let vm=PreparedProgram::new(&p).unwrap();let mut seed=0x46505f4f5241434cu64;
        for _ in 0..12000{seed^=seed<<13;seed^=seed>>7;seed^=seed<<17;let value=check(&p,&vm,&[Value::FloatBits(seed)],30).unwrap();
            let expected=op.eval_comptime(&[ComptimeVal::FloatBits(seed)]).unwrap();assert_eq!(value,if let ComptimeVal::FloatBits(b)=expected{Value::FloatBits(b)}else{panic!()});
        }
    }
}
#[test]
fn minmax_ctfe_is_checked_against_both_independent_engines(){
    for op in [StdFn::Fmin,StdFn::Fmax]{let p=p(Type::float(),2,c(op,vec![v(0),v(1)]));let vm=PreparedProgram::new(&p).unwrap();for a in cases(){for b in cases(){
        let result=check(&p,&vm,&[Value::FloatBits(a),Value::FloatBits(b)],30).unwrap();let ComptimeVal::FloatBits(expected)=op.eval_comptime(&[ComptimeVal::FloatBits(a),ComptimeVal::FloatBits(b)]).unwrap()else{panic!()};assert_eq!(result,Value::FloatBits(expected));
    }}}
}
#[test]
fn fma_is_single_rounding_in_both_oracles_and_not_a_mul_add_alias(){
    let (a,b,c)=(1.0+2.0f64.powi(-27),1.0-2.0f64.powi(-27),-1.0);
    let p=p(Type::float(),3,SirExpr::Fma {a:Box::new(v(0)),b:Box::new(v(1)),c:Box::new(v(2))});let vm=PreparedProgram::new(&p).unwrap();let args=[a,b,c].map(|x|Value::FloatBits(x.to_bits()));assert_eq!(check(&p,&vm,&args,100).unwrap(),Value::FloatBits((-2.0f64.powi(-54)).to_bits()));
    let mut separate=p.clone();separate.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::FloatBin {op:BinOp::Add,lhs:Box::new(SirExpr::FloatBin {op:BinOp::Mul,lhs:Box::new(v(0)),rhs:Box::new(v(1)),fast_math:false}),rhs:Box::new(v(2)),fast_math:false}))];
    assert!(matches!(golda::oracle_vm::compare_call(&vm,&PreparedProgram::new(&separate).unwrap(),"f",&args,100),Comparison::Mismatch {..}));
}
#[test]
fn unspecified_nan_payloads_and_failed_runs_remain_inconclusive(){
    let p=p(Type::float(),2,fbin(BinOp::Div));let vm=PreparedProgram::new(&p).unwrap();let args=[Value::FloatBits(0),Value::FloatBits(0)];
    assert_eq!(check(&p,&vm,&args,30),Err(EvalError::Unsupported));assert!(matches!(golda::oracle_vm::compare_call(&vm,&vm,"f",&args,30),Comparison::Inconclusive {..}));
    let report=golda::oracle_capsule::ScalarCapsule::capture(&p,&p,"f",&[golda::oracle_capsule::Case {id:1,arguments:args.to_vec(),fuel:30}]).unwrap().replay();assert!(matches!(report.cases[0].verdict,golda::oracle_capsule::Verdict::Inconclusive));
}
#[test]
fn floating_inputs_calls_short_circuit_and_scratch_snapshots_are_owned(){
    let mut p=p(Type::float(),1,c(StdFn::Fround,vec![v(0)]));let mut caller=p.funcs[0].clone();caller.name="caller".into();caller.body=vec![SirStmt::Return(Some(SirExpr::Call {func_name:"f".into(),args:vec![v(0)]}))];p.funcs.push(caller);
    let vm=PreparedProgram::new(&p).unwrap();let mut scratch=Scratch::default();for x in [-0.0f64,0.5,1.5,2.5,1.0e200]{let arg=Value::FloatBits(x.to_bits());assert_eq!(vm.execute("caller",&[arg],&mut 30,&mut scratch),Ok(Value::FloatBits(x.round_ties_even().to_bits())));}
    p.funcs[0].body=vec![SirStmt::Return(Some(SirExpr::FloatBits(99.0f64.to_bits())))];assert_eq!(vm.execute("f",&[Value::FloatBits(1.5f64.to_bits())],&mut 30,&mut scratch),Ok(Value::FloatBits(2.0f64.to_bits())));
}
#[test]
fn malformed_float_arity_and_types_are_errors_not_fabricated_results(){
    for expr in [c(StdFn::Fmin,vec![v(0)]),c(StdFn::Fround,vec![SirExpr::Bool(false)]),SirExpr::FloatBin {op:BinOp::Add,lhs:Box::new(v(0)),rhs:Box::new(SirExpr::Int(1)),fast_math:false}]{let p=p(Type::float(),1,expr);let vm=PreparedProgram::new(&p).unwrap();for fuel in 0..12{assert!(check(&p,&vm,&[Value::FloatBits(0)],fuel).is_err());}}
}
