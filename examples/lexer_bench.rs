//! Small reproducible lexer microbenchmark; run with `cargo run --release --example lexer_bench`.
//! This measures lexing/checkpointing only, not total compile time or generated code.
use golda::lexer::{Lexer, TokenKind};
use std::hint::black_box;
use std::time::Instant;

fn main() {
    let mut src = String::new();
    for i in 0..5000 {
        src.push_str(&format!("let value_{i} = 12.345 + 1_234.5_6e-3\n"));
    }
    let start = Instant::now();
    let mut tokens = 0;
    for _ in 0..30 {
        let mut lexer = Lexer::new(black_box(&src));
        loop {
            let token = lexer.next_token().unwrap();
            if token.kind == TokenKind::Eof { break; }
            tokens += 1;
        }
    }
    println!("{} bytes, {} tokens, {:.3} ms", src.len(), tokens, start.elapsed().as_secs_f64() * 1000.0);

    // Both approaches preserve the same cursor, but cloning copies the source.
    let mut lexer = Lexer::new(&src);
    lexer.peek().unwrap();
    let start = Instant::now();
    for _ in 0..5000 {
        let saved = black_box(&lexer).clone();
        black_box(saved);
    }
    let clone_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    for _ in 0..5000 {
        let saved = black_box(&lexer).save_cursor();
        black_box(saved);
    }
    let cursor_ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("5000 snapshots: clone {:.3} ms, cursor {:.3} ms", clone_ms, cursor_ms);

    let string_source = format!("\"{}\"", "привет hello ".repeat(500));
    let start = Instant::now();
    for _ in 0..1000 {
        let mut lexer = Lexer::new(black_box(&string_source));
        black_box(lexer.next_token().unwrap());
    }
    println!("1000 unescaped Unicode strings ({} bytes): {:.3} ms", string_source.len(), start.elapsed().as_secs_f64() * 1000.0);
}
