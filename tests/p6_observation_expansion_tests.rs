//! Slice 2 (coordinator decisions a/b/c): HeapWrite with the SHARED
//! allocation ordinal across tree oracle, bytecode VM and memory_oracle;
//! HostCall/HostWrite RAW variants (emitted only on real host execution —
//! no oracle engine executes print-class StdFns today); memory_oracle
//! observations field (additive).
//!
//! Ordinal scheme under test (see HeapState docs): program strings first
//! (one pre-allocated object each in memory_oracle), then one ordinal per
//! local slot at frame entry, then AllocBuf/DmaAlloc in execution order.
//! Program A proves the pre-allocation mapping: 1 string + 3 locals put
//! the first heap buffer at ordinal 4 in ALL three engines.
#![forbid(unsafe_code)]
use golda::ast::*;
use golda::memory_oracle::{execute, Limits, OracleError};
use golda::oracle_vm::{PreparedProgram, Scratch};
use golda::reference_eval::{compare_call_observed, evaluate_observed, EvalError, ExecutionRecord, Observation, ObservedComparison, Value};
use golda::span::Span;
use golda::stdlib::StdFn;

const FUEL: usize = 1_000_000;

fn i(n: i64) -> SirExpr { SirExpr::Int(n) }
fn v(s: usize) -> SirExpr { SirExpr::Var(s) }
fn c(func: StdFn, args: Vec<SirExpr>) -> SirExpr { SirExpr::StdCall { func, args } }
fn e(x: SirExpr) -> SirStmt { SirStmt::Expr(x) }
fn bind(slot: usize, init: SirExpr) -> SirStmt { SirStmt::Let { slot, init } }
fn ret(x: SirExpr) -> SirStmt { SirStmt::Return(Some(x)) }
fn add(a: SirExpr, b: SirExpr) -> SirExpr {
    SirExpr::Binary { op: BinOp::Add, lhs: Box::new(a), rhs: Box::new(b), lhs_iv: Interval::full_i64(), rhs_iv: Interval::full_i64() }
}
fn prog(types: Vec<Type>, body: Vec<SirStmt>, strings: Vec<String>) -> CompiledProgram {
    let locals: Vec<_> = types.into_iter().enumerate().map(|(n, ty)| LocalSlot {
        name: format!("v{n}"),
        qword_count: if matches!(ty, Type::Struct(_)) { 4 } else { ty.byte_size(&[]).div_ceil(8).max(1) },
        ty,
    }).collect();
    let f = SirFunc {
        name: "main".into(), params: vec![], ret_ty: Type::int(), is_pure: false, is_async: false,
        locals, body, span: Span::new(0, 0),
    };
    CompiledProgram { funcs: vec![f], strings, structs: vec![], enums: vec![], report: SuperoptReport::default() }
}

/// main: buf=AllocBuf(2); buf[0]=41; buf[1]=42; buf[9]=99 (OOB no-op);
/// tmp=buf_read(0,-1); sum=tmp+buf_read(1,-1); free; return sum (=83).
/// Locals: v0 buf, v1 sum, v2 tmp. With one pre-allocated string the heap
/// buffer ordinal is 1(string)+3(locals) = 4 in every engine.
fn program_a(first_index: i64, extra_write: bool) -> CompiledProgram {
    let mut body = vec![
        bind(0, c(StdFn::AllocBuf, vec![i(2)])),
        e(c(StdFn::BufWrite, vec![v(0), i(first_index), i(41)])),
        e(c(StdFn::BufWrite, vec![v(0), i(1), i(42)])),
    ];
    if extra_write {
        body.push(e(c(StdFn::BufWrite, vec![v(0), i(0), i(7)])));
    }
    body.extend([
        e(c(StdFn::BufWrite, vec![v(0), i(9), i(99)])),
        bind(2, c(StdFn::BufRead, vec![v(0), i(0), i(-1)])),
        bind(1, add(v(2), c(StdFn::BufRead, vec![v(0), i(1), i(-1)]))),
        e(c(StdFn::FreeBuf, vec![v(0)])),
        ret(v(1)),
    ]);
    prog(vec![Type::OwnedBuf, Type::int(), Type::int()], body, vec!["reserved-string".to_string()])
}

fn expected_a() -> Vec<Observation> {
    vec![
        Observation::HeapWrite { buffer: 4, offset: 0, value: Value::Int(41) },
        Observation::HeapWrite { buffer: 4, offset: 8, value: Value::Int(42) },
    ]
}

#[test]
fn three_engine_agree_on_heap_program_with_preallocation_alignment() {
    let p = program_a(0, false);
    // Tree oracle.
    let tree = evaluate_observed(&p, "main", &[], &mut { FUEL });
    assert_eq!(tree.outcome, Ok(Value::Int(83)));
    assert_eq!(tree.observations, expected_a(), "ordinal proof: 1 string + 3 locals => buffer 4");
    // Bytecode VM: full record equality (outcome + observations + fuel).
    let vm = PreparedProgram::new(&p).unwrap();
    let vm_record = vm.replay_record("main", &[], FUEL, &mut Scratch::default());
    assert_eq!(vm_record, tree);
    // memory_oracle: same ordinal (its object ids), same stream, additive field.
    let exec = execute(&p, &[], Limits::default()).unwrap();
    assert_eq!(exec.return_code, 83);
    assert_eq!(exec.allocations, 1, "allocations counts heap objects only; buffer ordinal is the unified sequence");
    assert_eq!(exec.observations, expected_a());
}

#[test]
fn slice_writes_agree_across_three_engines() {
    // No strings: locals v0 buf, v1 view, v2 r take ordinals 0,1,2; AllocBuf -> 3.
    let slice_ty = Type::Slice { elem: Box::new(Type::int()), mutable: true };
    let p = prog(vec![Type::OwnedBuf, slice_ty, Type::int()], vec![
        bind(0, c(StdFn::AllocBuf, vec![i(1)])),
        bind(1, c(StdFn::SliceFromBuf, vec![v(0), i(1)])),
        e(c(StdFn::SliceSet { elem_size: 8, is_f32: false }, vec![v(1), i(0), i(77)])),
        e(c(StdFn::SliceSet { elem_size: 1, is_f32: false }, vec![v(1), i(0), i(300)])),
        bind(2, c(StdFn::SliceGet { elem_size: 1, signed: false, bits: 8, is_f32: false }, vec![v(1), i(0)])),
        e(c(StdFn::SliceSet { elem_size: 1, is_f32: false }, vec![v(1), i(7), i(1)])), // OOB index: Bounds error (slice 1; was a silent no-op)
        e(c(StdFn::FreeBuf, vec![v(0)])),
        ret(v(2)),
    ], vec![]);
    let expected = vec![
        Observation::HeapWrite { buffer: 3, offset: 0, value: Value::Int(77) },
        Observation::HeapWrite { buffer: 3, offset: 0, value: Value::Int(44) }, // 300 truncated to u8
    ];
    let tree = evaluate_observed(&p, "main", &[], &mut { FUEL });
    // Slice 1 made OOB SliceSet a trapping Bounds error in reference/VM
    // (Invalid in memory_oracle) instead of the old silent no-op; the two
    // in-bounds writes still precede the trap.
    assert_eq!(tree.outcome, Err(EvalError::Bounds));
    assert_eq!(tree.observations, expected);
    let vm = PreparedProgram::new(&p).unwrap();
    assert_eq!(vm.replay_record("main", &[], FUEL, &mut Scratch::default()), tree);
    // VM portable replay roundtrip carries the heap ops faithfully.
    let back = PreparedProgram::from_bytes(&vm.to_bytes()).unwrap();
    assert_eq!(back.replay_record("main", &[], FUEL, &mut Scratch::default()), tree);
    assert!(matches!(execute(&p, &[], Limits::default()), Err(OracleError::Invalid(_))),
        "memory oracle traps OOB SliceSet as Invalid (slice 1)");
}

#[test]
fn offset_and_sequence_divergence_are_caught_as_mismatch() {
    let base = program_a(0, false);
    // Offset divergence: first write lands at byte 8 instead of byte 0.
    let cand_offset = program_a(1, false);
    match compare_call_observed(&base, &cand_offset, "main", &[], FUEL) {
        ObservedComparison::Mismatch { .. } => {}
        other => panic!("offset divergence must be Mismatch, got {other:?}"),
    }
    // Sequence divergence: an extra write changes the stream length.
    let cand_seq = program_a(0, true);
    match compare_call_observed(&base, &cand_seq, "main", &[], FUEL) {
        ObservedComparison::Mismatch { .. } => {}
        other => panic!("sequence divergence must be Mismatch, got {other:?}"),
    }
    // Stream-equality primitive: a one-field difference (offset, or an
    // appended HostCall) already distinguishes records.
    let r1 = ExecutionRecord { outcome: Ok(Value::Int(0)), fuel_used: 5,
        observations: vec![Observation::HeapWrite { buffer: 4, offset: 0, value: Value::Int(41) }] };
    let r2 = ExecutionRecord { outcome: Ok(Value::Int(0)), fuel_used: 5,
        observations: vec![Observation::HeapWrite { buffer: 4, offset: 8, value: Value::Int(41) }] };
    assert_ne!(r1, r2);
    let r3 = ExecutionRecord { outcome: Ok(Value::Int(0)), fuel_used: 5,
        observations: vec![
            Observation::HeapWrite { buffer: 4, offset: 0, value: Value::Int(41) },
            Observation::HostCall { name: "print".to_string(), args: vec![Value::Int(1)] },
        ] };
    assert_ne!(r1, r3);
}

#[test]
fn host_call_is_unsupported_in_all_three_engines_no_fabricated_observation() {
    // Decision (b): HostCall/HostWrite exist RAW, but are emitted only where
    // an engine really executes a host operation. None of tree/VM/memory
    // executes Print today — it stays Unsupported everywhere (inconclusive),
    // never a fabricated HostCall stream.
    let p = prog(vec![Type::int()], vec![
        e(c(StdFn::Print, vec![i(1)])),
        ret(i(0)),
    ], vec![]);
    let tree = evaluate_observed(&p, "main", &[], &mut { FUEL });
    assert_eq!(tree.outcome, Err(EvalError::Unsupported));
    assert!(tree.observations.is_empty());
    let vm = PreparedProgram::new(&p).unwrap();
    let mut fuel = FUEL;
    let (outcome, obs) = vm.execute_observed("main", &[], &mut fuel, &mut Scratch::default());
    assert_eq!(outcome, Err(EvalError::Unsupported));
    assert!(obs.is_empty());
    match execute(&p, &[], Limits::default()) {
        Err(OracleError::Unsupported(_)) => {}
        other => panic!("memory_oracle must stay Unsupported on Print, got {other:?}"),
    }
    match compare_call_observed(&p, &p, "main", &[], FUEL) {
        ObservedComparison::Inconclusive { .. } => {}
        other => panic!("error pair must be Inconclusive, got {other:?}"),
    }
}
