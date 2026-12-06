//! Full-verifier benchmark. All safety gates enabled; preparation outside timer.
//! BENCH_ITERS/BENCH_SAMPLES tune repetitions; defaults 5000/21.
//! cargo run --release --quiet --example lifetime_bench
use golda::{ast::*,span::Span,stdlib::StdFn,sir_verify::verify_program};
use std::{hint::black_box,time::Instant};
fn main(){
    println!("case,iterations,samples,p50_ns,p95_ns");
    let mut fixtures:Vec<_> = [
        ("scalar","fn main() -> int { return 7 }"),
        ("owner","fn main() -> int { let b = alloc_buf(4)\nbuf_write(b, 0, 7)\nlet n = buf_len(b)\nfree_buf(b)\nreturn n }"),
        ("borrow","fn main() -> int { let b = alloc_buf(4)\nbuf_write(b, 0, 7)\nlet s: &[int] = slice_from_buf(b, 4)\nlet n = slice_sum(s)\nfree_buf(b)\nreturn n }"),
    ].into_iter().map(|(name,source)|(name,golda::compile_to_sir_with_tier(source,OptTier::O0).unwrap())).collect();
    fixtures.push(("indirect",indirect()));
    fixtures.push(("simd64",simd()));
    fixtures.push(("readonly_call",readonly()));
    fixtures.push(("parameter_store",parameter_store()));
    fixtures.push(("composed_snapshot",composed_snapshot()));
    let mut retained=String::new();
    for n in 0..128{retained.push_str(&format!("pure fn f{n}(a: int) -> int {{ return a ^ {n} }}\n"));}
    retained.push_str("fn main() -> int {\n");
    for n in 0..128{retained.push_str(&format!("let v{n} = f{n}(black_box({n}))\n"));}retained.push_str("return v127 }");
    let calls=golda::compile_to_sir_with_tier(&retained,OptTier::O0).unwrap();
    assert!(golda::sir_verify::verify_program_with_stats(&calls).unwrap().signature_lookups>=256);
    fixtures.push(("calls128",calls));
    let repetitions=std::env::var("BENCH_ITERS").map(|s|s.parse::<u128>().unwrap()).unwrap_or(5000).max(10);
    let count=std::env::var("BENCH_SAMPLES").map(|s|s.parse::<usize>().unwrap()).unwrap_or(21).max(3);
    for (name,p) in fixtures {
        // This retained-call stress case is much larger than the tiny fixtures.
        let iterations=if name=="calls128"{repetitions/10}else{repetitions};
        for _ in 0..50{verify_program(black_box(&p)).unwrap();}
        let mut samples=Vec::new();
        for _ in 0..count {let start=Instant::now();for _ in 0..iterations{verify_program(black_box(&p)).unwrap();}samples.push(start.elapsed().as_nanos()/iterations);}
        samples.sort_unstable();println!("{name},{iterations},{count},{},{}",samples[count/2],samples[(count*95/100).min(count-1)]);
    }
}

// Retained direct SIR: store a pointer loan in another owned buffer, reload it,
// dereference while live, then free both owners. No optimizer erases the chain.
fn indirect()->CompiledProgram {
    fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
    fn i(n:i64)->SirExpr{SirExpr::Int(n)}
    fn v(s:usize)->SirExpr{SirExpr::Var(s)}
    let raw=c(StdFn::FatPtrRawPtr,vec![c(StdFn::SliceFromBuf,vec![v(0),i(4)])]);
    let pointer=c(StdFn::BufRead,vec![v(1),i(0),i(0)]);
    let result=c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![c(StdFn::FatPtrMake,vec![pointer,i(4)]),i(0)]);
    CompiledProgram {funcs:vec![SirFunc {name:"main".into(),params:vec![],ret_ty:Type::int(),is_pure:false,is_async:false,
        locals:[Type::OwnedBuf,Type::OwnedBuf,Type::int()].into_iter().enumerate().map(|(s,ty)|LocalSlot {name:format!("v{s}"),ty,qword_count:1}).collect(),
        body:vec![SirStmt::Let {slot:0,init:c(StdFn::AllocBuf,vec![i(4)])},SirStmt::Let {slot:1,init:c(StdFn::AllocBuf,vec![i(4)])},
            SirStmt::Expr(c(StdFn::BufWrite,vec![v(0),i(0),i(7)])),SirStmt::Expr(c(StdFn::BufWrite,vec![v(1),i(0),raw])),
            SirStmt::Let {slot:2,init:result},SirStmt::Expr(c(StdFn::FreeBuf,vec![v(0)])),SirStmt::Expr(c(StdFn::FreeBuf,vec![v(1)])),SirStmt::Return(Some(i(0)))],span:Span::new(0,0)}],
        strings:vec![],structs:vec![],enums:vec![],report:SuperoptReport::default()}
}

// Retained qword SIMD statement, including per-word origin transfers.
fn simd()->CompiledProgram {
    let mut p=indirect();let f=&mut p.funcs[0];
    f.locals=(0..3).map(|s|LocalSlot {name:format!("v{s}"),ty:Type::Array(Box::new(Type::int()),64),qword_count:64}).collect();
    f.body=vec![
        SirStmt::Let {slot:1,init:SirExpr::ArrayRepeat {slot:1,val:Box::new(SirExpr::Int(2)),len:64}},
        SirStmt::Let {slot:2,init:SirExpr::ArrayRepeat {slot:2,val:Box::new(SirExpr::Int(3)),len:64}},
        SirStmt::SimdVecLoop {kind:VecLoopKind::AddI64,dst_slot:0,src_a:1,src_b:Some(2),len:64,non_temporal:false},
        SirStmt::Return(Some(SirExpr::Int(0)))];p
}

// A read-only callee must not copy the second argument's pointer loan into
// the first argument's numeric payload. The result remains conservative.
fn readonly()->CompiledProgram {
    fn c(func:StdFn,args:Vec<SirExpr>)->SirExpr{SirExpr::StdCall {func,args}}
    fn i(n:i64)->SirExpr{SirExpr::Int(n)}
    fn v(s:usize)->SirExpr{SirExpr::Var(s)}
    let mut p=indirect();let main=&mut p.funcs[0];
    let raw=c(StdFn::FatPtrRawPtr,vec![c(StdFn::SliceFromBuf,vec![v(0),i(4)])]);
    main.body=vec![
        SirStmt::Let {slot:0,init:c(StdFn::AllocBuf,vec![i(4)])},SirStmt::Let {slot:1,init:c(StdFn::AllocBuf,vec![i(4)])},
        SirStmt::Expr(c(StdFn::BufWrite,vec![v(1),i(0),i(7)])),
        SirStmt::Expr(SirExpr::Call {func_name:"peek".into(),args:vec![c(StdFn::SliceFromBuf,vec![v(1),i(4)]),raw]}),
        SirStmt::Expr(c(StdFn::FreeBuf,vec![v(0)])),SirStmt::Expr(c(StdFn::BufRead,vec![v(1),i(0),i(0)])),
        SirStmt::Expr(c(StdFn::FreeBuf,vec![v(1)])),SirStmt::Return(Some(i(0)))];
    let slice=Type::Slice {elem:Box::new(Type::int()),mutable:true};
    p.funcs.push(SirFunc {name:"peek".into(),params:vec![("s".into(),slice.clone(),0),("word".into(),Type::int(),1)],ret_ty:Type::int(),is_pure:false,is_async:false,
        locals:vec![LocalSlot {name:"s".into(),ty:slice,qword_count:2},LocalSlot {name:"word".into(),ty:Type::int(),qword_count:1}],
        body:vec![SirStmt::Expr(c(StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},vec![v(0),i(0)])),SirStmt::Return(Some(i(0)))],span:Span::new(0,0)});p
}

fn parameter_store()->CompiledProgram {
    let mut p=readonly();
    let SirStmt::Expr(SirExpr::Call {args,..})=&mut p.funcs[0].body[3] else{unreachable!()};
    args.insert(1,SirExpr::Int(7));
    let f=&mut p.funcs[1];
    f.locals.push(LocalSlot {name:"ignored".into(),ty:Type::int(),qword_count:1});
    f.params.push(("ignored".into(),Type::int(),2));
    f.body=vec![SirStmt::Expr(SirExpr::StdCall {func:StdFn::SliceSet {elem_size:8,is_f32:false},args:vec![SirExpr::Var(0),SirExpr::Int(0),SirExpr::Var(1)]}),SirStmt::Return(Some(SirExpr::Int(0)))];p
}

fn composed_snapshot()->CompiledProgram {
    fn call(name:&str,args:Vec<SirExpr>)->SirExpr{SirExpr::Call {func_name:name.into(),args}}
    fn v(s:usize)->SirExpr{SirExpr::Var(s)}
    let mut p=readonly();
    let SirStmt::Expr(call_expr)=p.funcs[0].body[3].clone() else{unreachable!()};
    p.funcs[0].body[3]=SirStmt::Let {slot:2,init:call_expr};p.funcs[0].body[5]=SirStmt::Expr(v(2));
    let mut load=p.funcs[1].clone();load.name="load".into();load.params.truncate(1);load.locals.truncate(1);
    load.body=vec![SirStmt::Return(Some(SirExpr::StdCall {func:StdFn::SliceGet {elem_size:8,signed:true,bits:64,is_f32:false},args:vec![v(0),SirExpr::Int(0)]}))];
    let mut store=p.funcs[1].clone();store.name="store".into();
    store.body=vec![SirStmt::Expr(SirExpr::StdCall {func:StdFn::SliceSet {elem_size:8,is_f32:false},args:vec![v(0),SirExpr::Int(0),v(1)]}),SirStmt::Return(Some(SirExpr::Int(0)))];
    let f=&mut p.funcs[1];f.locals.push(LocalSlot {name:"snapshot".into(),ty:Type::int(),qword_count:1});
    f.body=vec![SirStmt::Let {slot:2,init:call("load",vec![v(0)])},SirStmt::Expr(call("store",vec![v(0),v(1)])),SirStmt::Return(Some(v(2)))];
    p.funcs.extend([load,store]);p
}
