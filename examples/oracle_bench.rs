//! Scalar tree/bytecode oracle benchmark, no disabled safety gates.
//! cargo run --release --example oracle_bench
//! Preparation is measured separately and in one-shot end-to-end execution.
use golda::ast::*;
use golda::oracle_vm::{PreparedProgram,Scratch};
use golda::reference_eval::{self,Value};
use std::{hint::black_box,time::Instant};
fn samples(mut run:impl FnMut(),iterations:u32)->(u128,u128) {
    let mut times=Vec::new();
    for _ in 0..21 {
        let start=Instant::now();for _ in 0..iterations {run();}
        times.push(start.elapsed().as_nanos()/u128::from(iterations));
    }
    times.sort_unstable();(times[10],times[19])
}
fn main() {
    println!("case,mode,iterations,samples,p50_ns,p95_ns");
    for (name,source,args,iterations) in [
        ("tiny","pure fn work(a: int) -> int { return a }\nfn main() -> int { return 0 }",vec![Value::Int(7)],5000),
        ("loop100","pure fn work(a: int) -> int { let mut n = a\nlet mut s = 0\nwhile n > 0 { s = s + n\nn = n - 1 }\nreturn s }\nfn main() -> int { return 0 }",vec![Value::Int(100)],500),
        ("calls32","pure fn step(a: int) -> int { return a ^ 123 }\npure fn work(a: int) -> int { let mut n = 32\nlet mut s = a\nwhile n > 0 { s = step(s)\nn = n - 1 }\nreturn s }\nfn main() -> int { return 0 }",vec![Value::Int(7)],500),
    ] {
        let program=golda::compile_to_sir_with_tier(source,OptTier::O0).unwrap();
        let prepared=PreparedProgram::new(&program).unwrap();let mut scratch=Scratch::default();
        let expected=reference_eval::evaluate(&program,"work",&args,&mut 100_000).unwrap();
        assert_eq!(prepared.execute("work",&args,&mut 100_000,&mut scratch).unwrap(),expected);
        for mode in ["tree","prepare","vm_reused","vm_one_shot"] {
            let (p50,p95)=samples(|| match mode {
                "tree"=>{black_box(reference_eval::evaluate(black_box(&program),"work",black_box(&args),&mut 100_000).unwrap());},
                "prepare"=>{black_box(PreparedProgram::new(black_box(&program)).unwrap());},
                "vm_reused"=>{black_box(prepared.execute("work",black_box(&args),&mut 100_000,&mut scratch).unwrap());},
                "vm_one_shot"=>{let p=PreparedProgram::new(black_box(&program)).unwrap();black_box(p.execute("work",black_box(&args),&mut 100_000,&mut Scratch::default()).unwrap());},
                _=>unreachable!(),
            },iterations);
            println!("{name},{mode},{iterations},21,{p50},{p95}");
        }
    }
}
