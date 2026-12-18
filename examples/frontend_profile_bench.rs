//! Repeatable frontend-only benchmark for Golda.
//!
//! Run from the repository root:
//! `cargo run --release --example frontend_profile_bench -- [samples]`
//!
//! The timed region is `SinglePassCompiler::compile_unoptimized()`. Lexing-only
//! token counts are collected outside the timed region. This intentionally does
//! not include optimizer, verifier-after-lowering, codegen, CLI startup, or disk I/O.
use golda::ast::TargetOs;
use golda::frontend::SinglePassCompiler;
use golda::lexer::{Lexer, TokenKind};
use std::hint::black_box;
use std::time::Instant;

struct Case {
    name: &'static str,
    source: String,
}

fn identifier_chain(count: usize) -> String {
    let mut source = String::with_capacity(count * 48 + 64);
    source.push_str("fn main() -> int {\n");
    for i in 0..count {
        if i == 0 {
            source.push_str("let value_00000 = 0\n");
        } else {
            source.push_str(&format!("let value_{i:05} = value_{:05} + 1\n", i - 1));
        }
    }
    source.push_str(&format!("return value_{:05}\n}}\n", count - 1));
    source
}

fn function_corpus(count: usize, call_functions: bool) -> String {
    let mut source = String::with_capacity(count * 96 + count * 32 + 128);
    for i in 0..count {
        source.push_str(&format!(
            "fn func_{i}(x: int) -> int {{ let mut y = x + 1; if y > 3 {{ y += 2 }} return y }}\n"
        ));
    }
    source.push_str("fn main() -> int { let mut total = 0\n");
    if call_functions {
        for i in 0..count {
            source.push_str(&format!("total += func_{i}(1)\n"));
        }
    }
    source.push_str("return total }\n");
    source
}

fn token_count(source: &str) -> usize {
    let mut lexer = Lexer::new(source);
    let mut count = 0;
    loop {
        let token = lexer.next_token().expect("benchmark source must lex");
        if token.kind == TokenKind::Eof {
            return count;
        }
        count += 1;
    }
}

fn percentile(sorted: &[u128], numerator: usize, denominator: usize) -> u128 {
    // Nearest-rank percentile, with one-based rank and clamping for tiny samples.
    let rank = (sorted.len() * numerator).div_ceil(denominator).max(1);
    sorted[rank.min(sorted.len()) - 1]
}

fn main() {
    let mut args = std::env::args().skip(1);
    let samples = args
        .next()
        .map(|s| s.parse::<usize>().expect("samples must be a positive integer"))
        .unwrap_or(15);
    let case_filter = args.next();
    assert!(samples >= 3, "use at least 3 measured samples");

    let cases = [
        Case {
            name: "tiny_hello",
            source: include_str!("../examples/01_hello.gld").to_owned(),
        },
        Case {
            name: "identifier_chain_512",
            source: identifier_chain(512),
        },
        Case {
            name: "unused_functions_400",
            source: function_corpus(400, false),
        },
        Case {
            name: "called_functions_400",
            source: function_corpus(400, true),
        },
        Case {
            name: "generics_adts_defer",
            source: include_str!("../examples/14_v08_generics_adts_defer_tests.gld").to_owned(),
        },
        Case {
            name: "traits_impls_views",
            source: include_str!("../examples/15_v09_traits_impls_and_zerocopy_adts.gld").to_owned(),
        },
        Case {
            name: "super_comptime",
            source: include_str!("../examples/16_v10_super_comptime_and_selfhost_kit.gld").to_owned(),
        },
    ];

    println!(
        "case,bytes,tokens,functions,lex_p50_us,frontend_p50_us,frontend_p95_us,frontend_min_us,frontend_max_us"
    );
    for case in cases
        .into_iter()
        .filter(|case| case_filter.as_deref().map_or(true, |filter| case.name == filter))
    {
        let tokens = token_count(&case.source);
        let mut lex_timings = Vec::with_capacity(samples);
        for _ in 0..samples {
            let start = Instant::now();
            let observed = token_count(black_box(&case.source));
            lex_timings.push(start.elapsed().as_nanos());
            assert_eq!(observed, tokens, "lexer output changed during benchmark");
        }
        lex_timings.sort_unstable();

        let compile = || {
            SinglePassCompiler::new(black_box(&case.source), TargetOs::LinuxX86_64)
                .compile_unoptimized()
                .unwrap_or_else(|error| {
                    panic!(
                        "frontend benchmark case {} failed with {}: {}",
                        case.name, error.code, error.title
                    )
                })
        };

        // Warm allocator/code paths, but report only independent frontend invocations.
        black_box(compile());
        black_box(compile());

        let mut timings = Vec::with_capacity(samples);
        let mut functions = 0;
        for _ in 0..samples {
            let start = Instant::now();
            let program = compile();
            timings.push(start.elapsed().as_nanos());
            functions = program.funcs.len();
            black_box(program);
        }
        timings.sort_unstable();
        println!(
            "{},{},{},{},{:.3},{:.3},{:.3},{:.3},{:.3}",
            case.name,
            case.source.len(),
            tokens,
            functions,
            percentile(&lex_timings, 50, 100) as f64 / 1_000.0,
            percentile(&timings, 50, 100) as f64 / 1_000.0,
            percentile(&timings, 95, 100) as f64 / 1_000.0,
            timings[0] as f64 / 1_000.0,
            timings[timings.len() - 1] as f64 / 1_000.0,
        );
    }
}
