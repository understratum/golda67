// O2 harness task "fib" (Rust). Same semantics and output as golda.gld.
use std::hint::black_box;

fn fib(n: i64) -> i64 {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn main() {
    let n = black_box(35i64);
    println!("fib({}) = {}", n, fib(n));
}
