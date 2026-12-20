#![forbid(unsafe_code)]

use std::path::Path;
use std::process::Command;

use golda::ast::{BinOp, TargetOs};
use golda::cpu::CpuFeatures;
use golda::ll1::verify_ll1_grammar;
use golda::pe64;
use golda::span::SourceFile;
use golda::supercompile::{
    compute_kmp_prefix_table, homeomorphic_embeds, msg_terms, subst_sym_term, SymTerm,
};
use golda::superopt::magic_signed_i64;
use golda::{
    compile_file_to_path, compile_file_to_path_with_cpu, compile_source, compile_source_with_cpu,
};

fn expect_compile_err(src: &str, expected_code: &str) -> String {
    match compile_source(src, TargetOs::LinuxX86_64) {
        Ok(_) => panic!("expected compile error `{expected_code}`, but compilation succeeded!"),
        Err(diag) => {
            assert_eq!(
                diag.code, expected_code,
                "expected code `{expected_code}`, got `{}`: {}",
                diag.code, diag.title
            );
            let sf = SourceFile::new("test.gld".to_string(), src.to_string());
            let rendered = diag.render(&sf, false);
            assert!(
                rendered.contains("fix:"),
                "diagnostic `{expected_code}` should include actionable `fix:` guidance:\n{rendered}"
            );
            rendered
        }
    }
}

fn host_target() -> TargetOs {
    // Compile for the host OS so the produced binary can actually be executed:
    // PE images for Windows hosts, ELF64 for Unix hosts.
    if cfg!(windows) { TargetOs::WindowsX86_64 } else { TargetOs::LinuxX86_64 }
}

fn host_bin_ext() -> &'static str {
    if cfg!(windows) { "exe" } else { "bin" }
}

fn exec_bin_retry_etxtbsy(bin_path: impl AsRef<std::ffi::OsStr>) -> std::process::Output {
    for attempt in 0..20 {
        match Command::new(&bin_path).output() {
            Ok(out) => return out,
            Err(e) if e.raw_os_error() == Some(26) && attempt < 19 => {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Err(e) => panic!("execute compiled binary `{:?}`: {e:?}", bin_path.as_ref()),
        }
    }
    unreachable!()
}

fn compile_and_run_linux(src: &str, tag: &str) -> (i32, String) {
    compile_and_run_host(src, tag, |path, _| exec_bin_retry_etxtbsy(path))
}

fn compile_and_run_host(
    src: &str,
    tag: &str,
    run: impl FnOnce(&Path, &golda::BuildArtifact) -> std::process::Output,
) -> (i32, String) {
    let dir = std::env::temp_dir();
    let src_path = dir.join(format!("golda_test_{tag}_{}.gld", std::process::id()));
    let bin_path = dir.join(format!("golda_test_{tag}_{}.{}", std::process::id(), host_bin_ext()));
    std::fs::write(&src_path, src).expect("write temp source");
    let artifact = compile_file_to_path(&src_path, &bin_path, host_target())
        .unwrap_or_else(|err_str| panic!("unexpected compile error in `{tag}`:\n{err_str}"));
    let output = run(&bin_path, &artifact);
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    (code, stdout)
}

fn compile_and_run_linux_with_cpu(src: &str, tag: &str, cpu: CpuFeatures) -> (i32, String) {
    let dir = std::env::temp_dir();
    let src_path = dir.join(format!("golda_test_{tag}_{}.gld", std::process::id()));
    let bin_path = dir.join(format!("golda_test_{tag}_{}.{}", std::process::id(), host_bin_ext()));
    std::fs::write(&src_path, src).expect("write temp source");
    compile_file_to_path_with_cpu(
        &src_path,
        &bin_path,
        host_target(),
        cpu,
    )
    .unwrap_or_else(|err_str| panic!("unexpected compile error in `{tag}`:\n{err_str}"));
    let output = exec_bin_retry_etxtbsy(&bin_path);
    let _ = std::fs::remove_file(&src_path);
    let _ = std::fs::remove_file(&bin_path);
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    (code, stdout)
}

#[test]
fn test_zero_unsafe_strictly_rejected() {
    let rendered = expect_compile_err(
        r#"
        fn main() -> int {
            unsafe {
                return 0
            }
        }
        "#,
        "E0001",
    );
    assert!(rendered.contains("`unsafe` is forbidden in Golda"));
}

#[test]
fn test_division_by_zero_rejected_and_narrowing_accepted() {
    // 1. Literal division by zero rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let x = 100 / 0
            return x
        }
        "#,
        "E0101",
    );

    // 2. Unproven variable divisor rejected
    expect_compile_err(
        r#"
        fn bad_div(a: int, b: int) -> int {
            return a / b
        }
        fn main() -> int { return bad_div(10, 2) }
        "#,
        "E0101",
    );

    // 3. Path-sensitive `if b > 0` and refinement parameter `int[1..1000]` proven safe!
    let (code, out) = compile_and_run_linux(
        r#"
        pure fn safe_path(a: int, b: int) -> int {
            if b > 0 {
                return a / b
            }
            return 0
        }
        pure fn refined_div(a: int, d: int[1..1000]) -> int {
            return a / d
        }
        fn main() -> int {
            println(safe_path(99, 9))
            println(safe_path(99, 0))
            println(refined_div(250, 25))
            return 0
        }
        "#,
        "div_safe",
    );
    assert_eq!(code, 0);
    assert_eq!(out, "11\n0\n10\n");
}

#[test]
fn test_static_bounds_proofs_and_rejection() {
    // Out-of-bounds constant index rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let arr = [10, 20, 30, 40]
            return arr[4]
        }
        "#,
        "E0102",
    );

    // Unbounded dynamic index rejected
    expect_compile_err(
        r#"
        fn get_elem(idx: int) -> int {
            let arr = [10, 20, 30, 40]
            return arr[idx]
        }
        fn main() -> int { return get_elem(1) }
        "#,
        "E0102",
    );

    // Bitmask `idx & 3` and loop `for i in 0..len(arr)` proven in-bounds!
    let (code, out) = compile_and_run_linux(
        r#"
        fn lookup(idx: int) -> int {
            let arr = [11, 22, 33, 44]
            return arr[idx & 3]
        }
        fn main() -> int {
            let arr = [1, 2, 3, 4, 5]
            let mut s = 0
            for i in 0..len(arr) {
                s += arr[i]
            }
            println(lookup(999))
            println(s)
            return 0
        }
        "#,
        "bounds_ok",
    );
    assert_eq!(code, 0);
    assert_eq!(out, "44\n15\n");
}

#[test]
fn test_refinement_types_and_compile_time_overflow() {
    // Passing out-of-range value to refined parameter rejected
    expect_compile_err(
        r#"
        fn set_volume(v: int[0..100]) -> int { return v }
        fn main() -> int { return set_volume(120) }
        "#,
        "E0103",
    );

    // Compile-time signed i64 overflow rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let big = 9223372036854775807 + 1
            return big
        }
        "#,
        "E0105",
    );
}

#[test]
fn test_bounded_dynamic_owned_buf_stack_promotion_preserves_runtime_length() {
    let src = r#"
fn exercise(n: int[1..8]) -> int {
    let buffer = alloc_buf(n)
    buf_write(buffer, 0, 7)
    let actual = buf_len(buffer)
    let value = buf_read(buffer, 0, -1)
    free_buf(buffer)
    return actual + value
}
fn unsafe_index(n: int[1..8]) -> int {
    let buffer = alloc_buf(n)
    let value = buf_read(buffer, 1, -3)
    free_buf(buffer)
    return value
}
fn main() -> int { return exercise(5) + unsafe_index(1) }
"#;
    let mut program = golda::frontend::SinglePassCompiler::new(src, TargetOs::LinuxX86_64)
        .compile_unoptimized()
        .unwrap();
    let before = golda::memory_oracle::execute(&program, &[], Default::default()).unwrap();
    assert_eq!(before.return_code, 9);
    assert_eq!(before.allocations, 2);

    let structs = program.structs.clone();
    let exercise = program.funcs.iter_mut().find(|func| func.name == "exercise").unwrap();
    let mut report = golda::ast::SuperoptReport::default();
    golda::sroa_escape::run_escape_and_sroa(exercise, &structs, &mut report);
    assert_eq!(report.escape_stack_promotions, 1);

    let unsafe_index = program.funcs.iter_mut().find(|func| func.name == "unsafe_index").unwrap();
    let mut unsafe_report = golda::ast::SuperoptReport::default();
    golda::sroa_escape::run_escape_and_sroa(unsafe_index, &structs, &mut unsafe_report);
    assert_eq!(unsafe_report.escape_stack_promotions, 0);

    golda::sir_verify::verify_program(&program).unwrap();
    let after = golda::memory_oracle::execute(&program, &[], Default::default()).unwrap();
    assert_eq!(after.return_code, before.return_code);
    assert_eq!(after.allocations, 1, "unsafe-length access must retain heap allocation");
}

#[test]
fn test_small_owned_buf_allocated_in_loop_is_stack_promoted() {
    let src = r#"
fn repeated(n: int) -> int {
    let mut sum = 0
    for i in 0..n {
        let buffer = alloc_buf(8)
        buf_write(buffer, 0, i + 1)
        sum = sum + buf_read(buffer, 0, -1)
        sum = sum + buf_read(buffer, 99, -7)
        free_buf(buffer)
    }
    return sum
}

fn switch_repeated(mode: int, n: int) -> int {
    let mut sum = 0
    for i in 0..n {
        match mode {
            1 => {
                let buffer = alloc_buf(8)
                buf_write(buffer, 0, i + 1)
                sum = sum + buf_read(buffer, 0, -1)
                free_buf(buffer)
            },
            _ => sum = sum + 10,
        }
    }
    return sum
}

fn main() -> int {
    assert_eq(repeated(0), 0)
    assert_eq(repeated(-3), 0)
    assert_eq(repeated(5), -20)
    assert_eq(switch_repeated(1, 5), 15)
    assert_eq(switch_repeated(2, 5), 50)
    return 0
}
"#;
    let mut sir = golda::frontend::SinglePassCompiler::new(src, TargetOs::LinuxX86_64)
        .compile_unoptimized()
        .unwrap();
    let structs = sir.structs.clone();
    let repeated = sir.funcs.iter_mut().find(|func| func.name == "repeated").unwrap();
    let mut report = golda::ast::SuperoptReport::default();
    golda::sroa_escape::run_escape_and_sroa(repeated, &structs, &mut report);
    assert_eq!(report.escape_stack_promotions, 1);

    let switch_fn = sir
        .funcs
        .iter_mut()
        .find(|func| func.name == "switch_repeated")
        .unwrap();
    let mut switch_report = golda::ast::SuperoptReport::default();
    golda::sroa_escape::run_escape_and_sroa(switch_fn, &structs, &mut switch_report);
    assert_eq!(switch_report.escape_stack_promotions, 1);
    golda::sir_verify::verify_program(&sir).unwrap();

    let (base_code, _) = compile_and_run_linux_with_cpu(
        src,
        "loop_alloc_stack_promotion",
        CpuFeatures::baseline(),
    );
    let (native_code, _) = compile_and_run_linux_with_cpu(
        src,
        "loop_alloc_stack_promotion_native",
        CpuFeatures::native(),
    );
    assert_eq!(base_code, 0, "portable loop buffer promotion failed");
    assert_eq!(native_code, 0, "native loop buffer promotion failed");
}

#[test]
fn test_small_owned_buf_promotion_rewrites_switch_and_cfg_bodies() {
    let switch_src = r#"
fn main() -> int {
    let mut result = 0
    match @black_box(1) {
        1 => {
            let buffer = alloc_buf(4)
            buf_write(buffer, 0, 42)
            result = buf_read(buffer, 0, -1)
            free_buf(buffer)
        },
        _ => result = -1,
    }
    return result
}
"#;
    let (switch_code, _) = compile_and_run_linux_with_cpu(
        switch_src,
        "switch_buffer_stack_promotion",
        CpuFeatures::baseline(),
    );
    assert_eq!(switch_code, 42, "buffer promotion inside switch failed");

    let mut switch_program = golda::frontend::SinglePassCompiler::new(
        "fn main() -> int { let buffer = alloc_buf(4)\nfree_buf(buffer)\nlet mut result = 0\nreturn result }",
        TargetOs::LinuxX86_64,
    )
    .compile_unoptimized()
    .unwrap();
    {
        let main = switch_program.funcs.iter_mut().find(|func| func.name == "main").unwrap();
        let buffer = main.locals.iter().position(|local| local.name == "buffer").unwrap();
        let result = main.locals.iter().position(|local| local.name == "result").unwrap();
        main.body = vec![
            golda::ast::SirStmt::Switch {
                scrut: golda::ast::SirExpr::Int(1),
                cases: vec![(
                    vec![1],
                    vec![
                        golda::ast::SirStmt::Let {
                            slot: buffer,
                            init: golda::ast::SirExpr::StdCall {
                                func: golda::stdlib::StdFn::AllocBuf,
                                args: vec![golda::ast::SirExpr::Int(4)],
                            },
                        },
                        golda::ast::SirStmt::Expr(golda::ast::SirExpr::StdCall {
                            func: golda::stdlib::StdFn::BufWrite,
                            args: vec![
                                golda::ast::SirExpr::Var(buffer),
                                golda::ast::SirExpr::Int(0),
                                golda::ast::SirExpr::Int(42),
                            ],
                        }),
                        golda::ast::SirStmt::Assign {
                            slot: result,
                            val: golda::ast::SirExpr::StdCall {
                                func: golda::stdlib::StdFn::BufRead,
                                args: vec![
                                    golda::ast::SirExpr::Var(buffer),
                                    golda::ast::SirExpr::Int(0),
                                    golda::ast::SirExpr::Int(-1),
                                ],
                            },
                        },
                        golda::ast::SirStmt::Expr(golda::ast::SirExpr::StdCall {
                            func: golda::stdlib::StdFn::FreeBuf,
                            args: vec![golda::ast::SirExpr::Var(buffer)],
                        }),
                    ],
                )],
                default_body: vec![golda::ast::SirStmt::Assign {
                    slot: result,
                    val: golda::ast::SirExpr::Int(-1),
                }],
            },
            golda::ast::SirStmt::Return(Some(golda::ast::SirExpr::Var(result))),
        ];
    }
    let before_switch =
        golda::memory_oracle::execute(&switch_program, &[], Default::default()).unwrap();
    assert_eq!(before_switch.return_code, 42);
    let switch_structs = switch_program.structs.clone();
    let main = switch_program
        .funcs
        .iter_mut()
        .find(|func| func.name == "main")
        .unwrap();
    let mut switch_report = golda::ast::SuperoptReport::default();
    golda::sroa_escape::run_escape_and_sroa(main, &switch_structs, &mut switch_report);
    assert_eq!(switch_report.escape_stack_promotions, 1);
    golda::sir_verify::verify_program(&switch_program).unwrap();
    let after_switch =
        golda::memory_oracle::execute(&switch_program, &[], Default::default()).unwrap();
    assert_eq!(after_switch.return_code, before_switch.return_code);
    assert_eq!(after_switch.allocations, 0);

    let cfg_src = "fn main() -> int { let buffer = alloc_buf(4)\nfree_buf(buffer)\nreturn 0 }";
    let mut program = golda::frontend::SinglePassCompiler::new(cfg_src, TargetOs::LinuxX86_64)
        .compile_unoptimized()
        .unwrap();
    {
        let main = program.funcs.iter_mut().find(|func| func.name == "main").unwrap();
        let buffer = main.locals.iter().position(|local| local.name == "buffer").unwrap();
        main.body = vec![golda::ast::SirStmt::CfgGraph {
            entry: 0,
            blocks: vec![
                golda::ast::SirCfgBlock {
                    id: 0,
                    stmts: vec![
                        golda::ast::SirStmt::Let {
                            slot: buffer,
                            init: golda::ast::SirExpr::StdCall {
                                func: golda::stdlib::StdFn::AllocBuf,
                                args: vec![golda::ast::SirExpr::Int(4)],
                            },
                        },
                        golda::ast::SirStmt::Expr(golda::ast::SirExpr::StdCall {
                            func: golda::stdlib::StdFn::BufWrite,
                            args: vec![
                                golda::ast::SirExpr::Var(buffer),
                                golda::ast::SirExpr::Int(0),
                                golda::ast::SirExpr::Int(42),
                            ],
                        }),
                    ],
                    term: golda::ast::SirCfgTerm::Branch {
                        cond: golda::ast::SirExpr::Binary {
                            op: golda::ast::BinOp::Ne,
                            lhs: Box::new(golda::ast::SirExpr::StdCall {
                                func: golda::stdlib::StdFn::BufRead,
                                args: vec![
                                    golda::ast::SirExpr::Var(buffer),
                                    golda::ast::SirExpr::Int(0),
                                    golda::ast::SirExpr::Int(-1),
                                ],
                            }),
                            rhs: Box::new(golda::ast::SirExpr::Int(0)),
                            lhs_iv: golda::ast::Interval::full_i64(),
                            rhs_iv: golda::ast::Interval::exact(0),
                        },
                        then_bb: 1,
                        else_bb: 2,
                    },
                },
                golda::ast::SirCfgBlock {
                    id: 1,
                    stmts: vec![golda::ast::SirStmt::Expr(golda::ast::SirExpr::StdCall {
                        func: golda::stdlib::StdFn::FreeBuf,
                        args: vec![golda::ast::SirExpr::Var(buffer)],
                    })],
                    term: golda::ast::SirCfgTerm::Return(Some(golda::ast::SirExpr::Int(1))),
                },
                golda::ast::SirCfgBlock {
                    id: 2,
                    stmts: vec![golda::ast::SirStmt::Expr(golda::ast::SirExpr::StdCall {
                        func: golda::stdlib::StdFn::FreeBuf,
                        args: vec![golda::ast::SirExpr::Var(buffer)],
                    })],
                    term: golda::ast::SirCfgTerm::Return(Some(golda::ast::SirExpr::Int(0))),
                },
            ],
        }];
    }
    let before = golda::memory_oracle::execute(&program, &[], Default::default()).unwrap();
    assert_eq!(before.return_code, 1);
    assert_eq!(before.allocations, 1);

    let structs = program.structs.clone();
    let main = program.funcs.iter_mut().find(|func| func.name == "main").unwrap();
    let mut report = golda::ast::SuperoptReport::default();
    golda::sroa_escape::run_escape_and_sroa(main, &structs, &mut report);
    assert_eq!(report.escape_stack_promotions, 1);
    golda::sir_verify::verify_program(&program).unwrap();

    let after = golda::memory_oracle::execute(&program, &[], Default::default()).unwrap();
    assert_eq!(after.return_code, before.return_code);
    assert_eq!(after.allocations, 0, "CFG promotion should remove heap allocation");
}

#[test]
fn test_linear_owned_buf_leak_double_free_and_branch_safety() {
    // 1. Leak on scope exit rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let buf = alloc_buf(8)
            return 0
        }
        "#,
        "E0202",
    );

    // 2. Double free rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let buf = alloc_buf(8)
            free_buf(buf)
            free_buf(buf)
            return 0
        }
        "#,
        "E0201",
    );

    // 3. Asymmetric free in `if` without `else` rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let cond = black_box(1) == 1
            let buf = alloc_buf(8)
            if cond {
                free_buf(buf)
            }
            return 0
        }
        "#,
        "E0203",
    );

    // 4. Proper linear lifecycle works cleanly at runtime
    let (code, out) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let buf = alloc_buf(4)
            buf_write(buf, 0, 7)
            buf_write(buf, 2, 42)
            let v0 = buf_read(buf, 0, -1)
            let v2 = buf_read(buf, 2, -1)
            free_buf(buf)
            println(v0 + v2)
            return 0
        }
        "#,
        "linear_ok",
    );
    assert_eq!(code, 0);
    assert_eq!(out, "49\n");
}

#[test]
fn test_deterministic_parallelism_rejects_races_io_and_non_associative_ops() {
    // 1. Outer mutation inside `par_for` rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let mut shared = 0
            par_for i in 0..10 {
                shared = shared + i
            }
            return shared
        }
        "#,
        "E0302",
    );

    // 2. I/O inside `par_for` rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            par_for i in 0..4 {
                println(i)
            }
            return 0
        }
        "#,
        "E0303",
    );

    // 3. Non-associative `-` in `par_reduce` rejected
    expect_compile_err(
        r#"
        fn main() -> int {
            let r = par_reduce(0..10, 0, -, i => i)
            return r
        }
        "#,
        "E0304",
    );

    // 4. Impure op inside `pure fn` rejected
    expect_compile_err(
        r#"
        pure fn bad_pure(x: int) -> int {
            println(x)
            return x
        }
        fn main() -> int { return bad_pure(1) }
        "#,
        "E0301",
    );
}

#[test]
fn test_exhaustive_enum_match_and_typo_suggestion() {
    expect_compile_err(
        r#"
        enum Color { Red, Green, Blue }
        fn code_of(c: Color) -> int {
            match c {
                Color::Red => return 1,
                Color::Green => return 2,
            }
        }
        fn main() -> int { return code_of(Color::Red) }
        "#,
        "E0108",
    );

    let typo_diag = expect_compile_err(
        r#"
        fn main() -> int {
            let counter = 42
            return countr
        }
        "#,
        "E0012",
    );
    assert!(typo_diag.contains("counter"));
}

#[test]
fn test_comptime_reflection_bake_table_and_hygienic_macros() {
    let (code, out) = compile_and_run_linux(
        r#"
        struct Pair {
            left: int,
            right: int,
        }

        comptime fn sq(x: int) -> int {
            return x * x
        }

        const SQUARES = @bake_table(8, sq)

        macro bump_twice(v) {
            let tmp = 5
            v = v + tmp
            v = v + tmp
        }

        comptime {
            @comptime_assert(@size_of(Pair) == 16, "Pair must be 16 bytes")
            @comptime_assert(@field_count(Pair) == 2, "Pair must have 2 fields")
            @comptime_assert(@has_field(Pair, "left"), "Pair has left")
            @comptime_assert(!@has_field(Pair, "missing"), "Pair lacks missing")
        }

        fn main() -> int {
            let mut tmp = 100
            bump_twice!(tmp)
            println(tmp)
            println(SQUARES[7])
            let mut unrolled = 0
            comptime for k in 1..=4 {
                unrolled += k * 10
            }
            println(unrolled)
            return 0
        }
        "#,
        "metaprog",
    );
    assert_eq!(code, 0);
    assert_eq!(out, "110\n49\n100\n");
}

#[test]
fn test_superoptimizer_passes_and_magic_division_exactness() {
    let src = r#"
        pure fn gauss(n: int[0..1000000]) -> int {
            let mut acc = 0
            for i in 0..n {
                acc = acc + (2 * i + 1)
            }
            return acc
        }

        pure fn bits(v: int) -> int {
            let mut x = v
            let mut c = 0
            while x != 0 {
                x = x & (x - 1)
                c = c + 1
            }
            return c
        }

        pure fn choose(x: int[0..10000]) -> int {
            let q = x / 7
            if q > 50 {
                return q * 3 + 1
            } else {
                return q * 5 + 2
            }
        }

        fn main() -> int {
            println(gauss(black_box(100)))
            println(bits(black_box(0xFF0F)))
            println(choose(black_box(700)))
            return 0
        }
    "#;

    let artifact = compile_source(src, TargetOs::LinuxX86_64).expect("superopt source compiles");
    assert!(artifact.program.report.loops_collapsed_o1 >= 1);
    assert!(artifact.program.report.hardware_idioms_synthesized >= 1);
    assert!(artifact.program.report.magic_divisions_synthesized >= 1);
    assert!(artifact.program.report.lea_fusions >= 1);
    assert!(artifact.program.report.branchless_selects >= 1);

    let (code, out) = compile_and_run_linux(src, "superopt_exec");
    assert_eq!(code, 0);
    // sum_{i=0}^{99} (2i + 1) = 100^2 = 10000; popcnt(0xFF0F) = 12; 700/7 = 100 > 50 -> 301
    assert_eq!(out, "10000\n12\n301\n");

    // Exhaustively verify Granlund-Montgomery signed magic multipliers across edge dividends & divisors!
    let divisors = [2i64, 3, 5, 6, 7, 9, 10, 11, 13, 16, 25, 97, 1000, 1_000_000_007];
    let dividends = [
        0i64,
        1,
        -1,
        2,
        -2,
        6,
        -6,
        7,
        -7,
        9,
        -9,
        10,
        -10,
        123_456_789,
        -123_456_789,
        i64::from(i32::MAX),
        i64::from(i32::MIN),
        i64::MAX,
        i64::MIN + 1,
    ];
    for d in divisors {
        let (m, shift, need_add) = magic_signed_i64(d);
        for x in dividends {
            let mut hi = ((i128::from(x) * i128::from(m)) >> 64) as i64;
            if need_add {
                hi = hi.wrapping_add(x);
            }
            if shift > 0 {
                hi >>= shift;
            }
            let sign = ((hi as u64) >> 63) as i64;
            let got = hi.wrapping_add(sign);
            let want = x / d;
            assert_eq!(
                got, want,
                "magic_signed_i64 mismatch for {x} / {d}: got {got}, want {want} (m={m}, shift={shift}, add={need_add})"
            );
        }
    }
}

#[test]
fn test_deterministic_elf64_and_windows_pe64_cross_compilation() {
    let src = r#"
        fn main() -> int {
            if @target_os() == "windows" {
                println("Hello Windows PE32+!")
            } else {
                println("Hello Linux ELF64!")
            }
            return 0
        }
    "#;

    // 1. Linux ELF64 deterministic build check
    let elf_a = compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let elf_b = compile_source(src, TargetOs::LinuxX86_64).unwrap();
    assert_eq!(elf_a.bytes, elf_b.bytes, "ELF64 builds must be 100% bit-identical");
    assert_eq!(&elf_a.bytes[0..4], b"\x7FELF");
    // e_machine == EM_X86_64 (0x3E)
    assert_eq!(u16::from_le_bytes([elf_a.bytes[18], elf_a.bytes[19]]), 0x003E);

    // 2. Windows PE32+ deterministic build & header check
    let pe_a = compile_source(src, TargetOs::WindowsX86_64).unwrap();
    let pe_b = compile_source(src, TargetOs::WindowsX86_64).unwrap();
    assert_eq!(pe_a.bytes, pe_b.bytes, "Windows PE32+ builds must be 100% bit-identical");
    assert_eq!(&pe_a.bytes[0..2], b"MZ");
    let pe_off = u32::from_le_bytes([
        pe_a.bytes[0x3C],
        pe_a.bytes[0x3D],
        pe_a.bytes[0x3E],
        pe_a.bytes[0x3F],
    ]) as usize;
    assert_eq!(&pe_a.bytes[pe_off..pe_off + 4], b"PE\0\0");
    // Machine == IMAGE_FILE_MACHINE_AMD64 (0x8664)
    assert_eq!(
        u16::from_le_bytes([pe_a.bytes[pe_off + 4], pe_a.bytes[pe_off + 5]]),
        0x8664
    );
    // OptionalHeader Magic == PE32+ (0x020B)
    assert_eq!(
        u16::from_le_bytes([pe_a.bytes[pe_off + 24], pe_a.bytes[pe_off + 25]]),
        0x020B
    );
    // Verify KERNEL32.dll import string embedded in `.rdata`
    assert!(
        pe_a.bytes
            .windows(b"KERNEL32.dll".len())
            .any(|w| w == b"KERNEL32.dll"),
        "PE32+ binary must import KERNEL32.dll"
    );
}

#[test]
fn test_all_seven_showcase_examples_compile_and_run_cleanly() {
    let examples = [
        "examples/01_hello.gld",
        "examples/02_safety_proofs.gld",
        "examples/03_comptime_metaprog.gld",
        "examples/04_deterministic_parallel.gld",
        "examples/05_superopt_showcase.gld",
        "examples/06_rich_stdlib.gld",
        "examples/07_cross_platform_app.gld",
        "examples/08_supercompilation_and_native.gld",
    ];
    for (idx, ex) in examples.iter().enumerate() {
        let src = std::fs::read_to_string(ex).unwrap_or_else(|e| panic!("read {ex}: {e}"));
        let (code, stdout) = compile_and_run_linux(&src, &format!("ex_base_{idx}"));
        assert_eq!(code, 0, "baseline example `{ex}` exited with non-zero status {code}");
        assert!(!stdout.is_empty(), "example `{ex}` produced empty output");

        let (ncode, nstdout) =
            compile_and_run_linux_with_cpu(&src, &format!("ex_nat_{idx}"), CpuFeatures::native());
        assert_eq!(ncode, 0, "-native example `{ex}` exited with non-zero status {ncode}");
        assert!(!nstdout.is_empty(), "-native example `{ex}` produced empty output");

        // Verify every example also cross-compiles cleanly to Windows x86_64 PE32+!
        let win_artifact = compile_source_with_cpu(
            &src,
            TargetOs::WindowsX86_64,
            CpuFeatures::native(),
        )
        .unwrap_or_else(|d| panic!("Windows cross-build failed on `{ex}`: {}", d.title));
        assert_eq!(&win_artifact.bytes[0..2], b"MZ");
    }
}

#[test]
fn test_formal_ll1_grammar_zero_conflicts_and_struct_literal_syntax() {
    // 1. Formal mathematical verification of Golda's complete predictive parse table M[A, t]:
    let rep = verify_ll1_grammar();
    assert!(rep.non_terminals >= 70);
    assert!(rep.productions >= 190);
    assert!(
        rep.conflicts.is_empty(),
        "Golda grammar must be strictly LL(1) with 0 FIRST/FIRST or FIRST/FOLLOW conflicts, found: {:?}",
        rep.conflicts
    );

    // 2. Both LL(1) struct literal forms (`new Struct { ... }` and `Struct::{ ... }`) parse with
    //    1-token lookahead EVEN directly inside `if` / `while` condition headers without parens!
    let src_ok = r#"
        struct Vec2 {
            x: int,
            y: int,
        }

        fn main() -> int {
            if new Vec2 { x: 42, y: 7 }.x == 42 and Vec2::{ x: 3, y: 9 }.y == 9 {
                let p = new Vec2 { x: 10, y: 20 }
                let q = Vec2::{ x: 5, y: 6 }
                println(p.x + q.x + p.y + q.y)
                return 0
            }
            return 1
        }
    "#;
    let (code, out) = compile_and_run_linux(src_ok, "ll1_struct_ok");
    assert_eq!(code, 0);
    assert_eq!(out, "41\n");

    // 3. Bare `Vec2 { ... }` is rejected with E0015 (preserving strict LL(1) `if expr { ... }`)
    expect_compile_err(
        r#"
        struct Vec2 { x: int, y: int }
        fn main() -> int {
            let p = Vec2 { x: 1, y: 2 }
            return p.x
        }
        "#,
        "E0015",
    );

    // 4. Two statements jammed on the same line without `;` are rejected with E0016
    expect_compile_err(
        r#"
        fn main() -> int {
            let a = 1 let b = 2
            return a + b
        }
        "#,
        "E0016",
    );
}

#[test]
fn test_native_cpu_isa_specialization_vs_portable_baseline_parity() {
    let src = r#"
        pure fn bit_suite(mask: int, val: int, sh: int[0..31]) -> int {
            let a = popcnt(val) + ctz(val) + clz(val)
            let b = (~mask) & (val & (val - 1))
            let c = val & (-val)
            let d = (b << sh) + (c >> 1)
            let e = if is_power_of_two(c) { 100 } else { 0 }
            let f = std.bits.parity(val)
            return a + d + e + f
        }

        fn main() -> int {
            let mut arr = [0; 64]
            for i in 0..64 {
                arr[i] = (i + 1) * 3
            }
            let v1 = black_box(0x1234_5678_9ABC_DEF0)
            let v2 = black_box(0)
            let m  = black_box(0x00FF_00FF_00FF_00FF)
            arr[0] = arr[0] + v2
            let sh: int[0..31] = 3
            let s1 = bit_suite(m, v1, sh)
            let z_ctz = ctz(v2)
            let z_clz = clz(v2)
            let arr_total = sum(arr)
            let mut dyn_str = ""
            if v1 != 0 {
                dyn_str = "Golda-Native-SSE42-CRC32C"
            }
            let crc = crc32c(dyn_str)
            println(s1)
            println(z_ctz + z_clz)
            println(arr_total)
            println(crc)
            return 0
        }
    "#;

    let base_art =
        compile_source_with_cpu(src, TargetOs::LinuxX86_64, CpuFeatures::baseline()).unwrap();
    let v3_art = compile_source_with_cpu(
        src,
        TargetOs::LinuxX86_64,
        CpuFeatures::from_name("x86-64-v3").unwrap(),
    )
    .unwrap();
    let nat_art =
        compile_source_with_cpu(src, TargetOs::LinuxX86_64, CpuFeatures::native()).unwrap();

    // Baseline binary must NOT contain post-baseline hardware opcodes (`popcnt` F3 48 0F B8,
    // SSE4.2 `crc32` F2 0F 38 F0, or AVX-512 EVEX `vmovdqu64` 62 F1 FE 48 6F):
    assert!(
        !base_art
            .bytes
            .windows(5)
            .any(|w| w == [0xF3, 0x48, 0x0F, 0xB8, 0xC0]),
        "portable baseline must use SWAR popcnt, not hardware POPCNT"
    );
    assert!(
        !base_art
            .bytes
            .windows(5)
            .any(|w| w == [0xF2, 0x0F, 0x38, 0xF0, 0x06]),
        "portable baseline must use software CRC32C, not SSE4.2 crc32"
    );
    assert!(
        !base_art
            .bytes
            .windows(5)
            .any(|w| w == [0x62, 0xF1, 0xFE, 0x48, 0x6F]),
        "portable baseline must not emit AVX-512 EVEX instructions"
    );

    // `x86-64-v3` (and `-native` on modern CPUs) MUST emit BMI1 `andn`/`blsr`/`blsi`, BMI2 `shlx`, POPCNT, SSE4.2 `crc32`:
    assert!(
        v3_art.bytes.windows(5).any(|w| {
            w[0] == 0xF3
                && (w[1] == 0x48 || w[1] == 0x49)
                && w[2] == 0x0F
                && w[3] == 0xB8
                && (w[4] & 0xC0) == 0xC0
        }),
        "v3/native must emit hardware POPCNT"
    );
    assert!(
        v3_art
            .bytes
            .windows(5)
            .any(|w| w == [0xC4, 0xE2, 0xF0, 0xF2, 0xC0]),
        "v3/native must emit BMI1 ANDN"
    );
    assert!(
        v3_art.bytes.windows(5).any(|w| {
            w[0] == 0xC4
                && (w[1] == 0xE2 || w[1] == 0xC2)
                && (w[2] & 0x87) == 0x80
                && w[3] == 0xF3
                && (w[4] & 0xF8) == 0xC8
        }),
        "v3/native must emit BMI1 BLSR"
    );
    assert!(
        v3_art
            .bytes
            .windows(5)
            .any(|w| w == [0xC4, 0xE2, 0xF1, 0xF7, 0xC0]),
        "v3/native must emit BMI2 SHLX"
    );
    assert!(
        v3_art
            .bytes
            .windows(5)
            .any(|w| w == [0xF2, 0x0F, 0x38, 0xF0, 0x06]),
        "v3/native must emit SSE4.2 CRC32"
    );
    if nat_art.cpu.avx512f {
        assert!(
            nat_art
                .bytes
                .windows(5)
                .any(|w| w == [0x62, 0xF1, 0xFE, 0x48, 0x6F]),
            "-native on AVX-512 host must emit 512-bit EVEX vmovdqu64/vpaddq"
        );
    }

    // All three CPU profiles must execute with 100% bit-identical runtime output!
    let (c_base, out_base) =
        compile_and_run_linux_with_cpu(src, "isa_base", CpuFeatures::baseline());
    let (c_v3, out_v3) = compile_and_run_linux_with_cpu(
        src,
        "isa_v3",
        CpuFeatures::from_name("x86-64-v3").unwrap(),
    );
    let (c_nat, out_nat) =
        compile_and_run_linux_with_cpu(src, "isa_nat", CpuFeatures::native());
    assert_eq!(c_base, 0);
    assert_eq!(c_v3, 0);
    assert_eq!(c_nat, 0);
    assert_eq!(out_base, out_v3, "baseline vs AVX2/BMI2 runtime output mismatch");
    assert_eq!(out_base, out_nat, "baseline vs -native AVX-512 runtime output mismatch");
    assert!(out_nat.contains("\n128\n6240\n"), "unexpected output:\n{out_nat}");
}

#[test]
fn test_turchin_homeomorphic_whistle_and_plotkin_msg() {
    // 1. Diving: `Var(0) ◁ Add(Var(0), Const(-1))`
    let s = SymTerm::Var(0);
    let t = SymTerm::Binary(
        BinOp::Add,
        Box::new(SymTerm::Var(0)),
        Box::new(SymTerm::Const(-1)),
    );
    assert!(homeomorphic_embeds(&s, &t), "Turchin whistle must fire on growing accumulator `x` -> `x - 1`");
    assert!(!homeomorphic_embeds(&t, &s), "larger term must not embed into strict subterm");

    // 2. Coupling on decreasing positive countdown constants (`5` -> `4`) must NOT whistle,
    //    whereas growing magnitude (`4` -> `5`) DOES whistle (ensuring static countdowns unfold
    //    while diverging counters `0 -> 1 -> 2` terminate!):
    assert!(!homeomorphic_embeds(&SymTerm::Const(5), &SymTerm::Const(4)));
    assert!(homeomorphic_embeds(&SymTerm::Const(4), &SymTerm::Const(5)));

    // 3. Plotkin MSG (`msg_terms`) preserves common outer structure and extracts exact substitutions:
    let t1 = SymTerm::Call(
        "vm".to_string(),
        vec![
            SymTerm::Const(10),
            SymTerm::Binary(BinOp::Mul, Box::new(SymTerm::Var(1)), Box::new(SymTerm::Const(3))),
        ],
    );
    let t2 = SymTerm::Call(
        "vm".to_string(),
        vec![
            SymTerm::Const(20),
            SymTerm::Binary(BinOp::Mul, Box::new(SymTerm::Var(1)), Box::new(SymTerm::Const(7))),
        ],
    );
    let g = msg_terms(&t1, &t2);
    assert_eq!(subst_sym_term(&g.pattern, &g.subst_left), t1);
    assert_eq!(subst_sym_term(&g.pattern, &g.subst_right), t2);
    assert_eq!(g.subst_left.len(), 2);

    // 4. KMP prefix table verification on overlapping patterns
    assert_eq!(compute_kmp_prefix_table(b"ABACAB"), vec![0, 0, 1, 0, 1, 2]);
    assert_eq!(compute_kmp_prefix_table(b"AABAAAB"), vec![0, 1, 0, 1, 2, 2, 3]);
}

#[test]
fn test_turchin_supercompiler_futamura_deforestation_and_kmp() {
    let src = r#"
        // 1. First Futamura Projection: bytecode interpreter specialized on static program
        pure fn run_bytecode(x: int) -> int {
            let code = [2, 5, 1, 4, 3, 7]
            let mut reg = x
            for pc in 0..3 {
                let op = code[pc * 2]
                let imm = code[pc * 2 + 1]
                if op == 1 {
                    reg = reg + imm
                } else if op == 2 {
                    reg = reg * imm
                } else if op == 3 {
                    reg = reg - imm
                }
            }
            return reg
        }

        // 2. Wadler–Turchin Deforestation: 3-pass array pipeline -> 0 intermediate arrays
        pure fn three_pass_pipeline(offset: int) -> int {
            let mut a = [0; 16]
            for i in 0..16 {
                a[i] = i + offset
            }
            let mut b = [0; 16]
            for i in 0..16 {
                b[i] = a[i] * 4
            }
            let mut c = [0; 16]
            for i in 0..16 {
                c[i] = b[i] + 2
            }
            return sum(c)
        }

        // 3. Turchin KMP-Test: naive O(N*M) nested loop specialized to O(N) KMP DFA
        pure fn naive_find_aabaaab(hay: str) -> int {
            let lim = str_len(hay) - 6
            for i in 0..lim {
                let mut ok = true
                for j in 0..7 {
                    if str_byte_at(hay, i + j) != str_byte_at("AABAAAB", j) {
                        ok = false
                        break
                    }
                }
                if ok {
                    return i
                }
            }
            return -1
        }

        // 4. Recursive pure specialization + Homeomorphic Whistle + Positive/Negative pruning
        pure fn rec_poly(x: int, deg: int) -> int {
            if deg <= 0 {
                return 1
            }
            return x * rec_poly(x, deg - 1) + 1
        }

        pure fn prune_contradictions(v: int) -> int {
            if v == 42 {
                if v != 42 {
                    return 999999
                }
                return 100
            } else {
                if v == 42 {
                    return 888888
                }
                return 200
            }
        }

        fn main() -> int {
            let x = black_box(6)
            // (6 * 5 + 4) - 7 = 27
            println(run_bytecode(x))
            // sum_{i=0..15} (4*(i + 3) + 2) = 16*14 + 4*120 = 224 + 480 = 704
            println(three_pass_pipeline(black_box(3)))
            // Tricky overlapping prefix `"AAABAAAB"` -> match at index 1!
            let mut s1 = ""
            let mut s2 = ""
            let mut s3 = ""
            if x > 0 {
                s1 = "AAABAAAB"
                s2 = "AABAAAX"
                s3 = "SHORT"
            }
            println(naive_find_aabaaab(s1))
            println(naive_find_aabaaab(s2))
            println(naive_find_aabaaab(s3))
            // Static deg=3 unfolded: 2*(2*(2*1 + 1) + 1) + 1 = 15; dynamic deg whistle-stopped!
            println(rec_poly(2, 3))
            println(rec_poly(2, black_box(4)))
            println(prune_contradictions(black_box(42)) + prune_contradictions(black_box(7)))
            return 0
        }
    "#;

    let art = compile_source_with_cpu(src, TargetOs::LinuxX86_64, CpuFeatures::native())
        .expect("supercompilation test compiles");
    let r = &art.program.report;
    assert!(r.supercomp_driving_steps >= 20);
    assert!(r.supercomp_futamura_projections >= 1, "expected Futamura 1st projection");
    assert!(r.supercomp_deforestations >= 3, "expected all 3 intermediate arrays deforested, got {}", r.supercomp_deforestations);
    assert!(r.supercomp_kmp_automata >= 1, "expected KMP automaton synthesis");
    assert!(r.supercomp_branches_pruned >= 2, "expected contradictory branches pruned");
    assert!(r.supercomp_whistle_generalizations >= 1, "expected Homeomorphic Whistle to stop dynamic recursion");

    let (code, out) = compile_and_run_linux_with_cpu(src, "supercomp_e2e", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "27\n704\n1\n-1\n-1\n15\n31\n300\n");
}

#[test]
fn test_v03_float_ieee754_fma_contraction_ulp_refinement_and_mxcsr() {
    let src = r#"
        fn horner_fma(x: float) -> float {
            let a = 1.5
            let b = 3.0
            let c = 4.0
            return @fast_math((@fast_math((c * x) + b) * x) + a)
        }

        fn main() -> int {
            let h = horner_fma(2.5)
            let ulp = @ulp_bound(@fast_math((2.5 * 4.0) + 1.5))
            let sq = fsqrt(81.0)
            let rsq = rsqrt_fast(16.0)
            let parsed = parse_float("6.25")
            let conv = int_to_float(12) + 0.5
            let back = float_to_int(conv)
            let valid = utf8_is_valid("Golda v0.3 IEEE-754")
            println(h)
            println(ulp)
            println(sq)
            println(rsq)
            println(parsed)
            println(back)
            println(valid)
            return 0
        }
    "#;

    let v3 = CpuFeatures::from_name("x86-64-v3").expect("x86-64-v3 profile");
    let art = compile_source_with_cpu(src, TargetOs::LinuxX86_64, v3)
        .expect("v0.3 float/FMA test compiles");
    assert!(
        art.program.report.fma_contractions >= 2,
        "expected `@fast_math` Horner scheme to contract >= 2 FMAs, got {}",
        art.program.report.fma_contractions
    );
    // Verify `_start` initializes MXCSR (`ldmxcsr [rsp]` = `0F AE 10`) and `horner_fma` emits VEX `vfmadd213sd` (`C4 E2 ... A9`)!
    assert!(
        art.bytes.windows(3).any(|w| w == [0x0F, 0xAE, 0x10]),
        "expected `ldmxcsr [rsp]` (`0F AE 10`) in `_start` entry preamble"
    );
    assert!(
        art.bytes
            .windows(5)
            .any(|w| w[0] == 0xC4 && w[1] == 0xE2 && w[3] == 0xA9),
        "expected VEX `vfmadd213sd` (`C4 E2 .. A9`) machine instruction on x86-64-v3"
    );

    let (code, out) =
        compile_and_run_linux_with_cpu(src, "v03_float_fma", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "34.0\n2\n9.0\n0.25\n6.25\n12\ntrue\n");
}

#[test]
fn test_v03_ssa_memssa_dse_sroa_scev_egraph_and_stoke() {
    let src = r#"
        struct Pair3 {
            x: int,
            y: int,
            z: int,
        }

        fn stoke_abs_kernel(v: int) -> int {
            return (v ^ (v >> 63)) - (v >> 63)
        }

        fn ssa_sroa_pipeline(seed: int) -> int {
            // Non-escaping struct -> SROA shatters into scalar registers!
            let p = new Pair3 { x: seed + 2, y: seed + 5, z: seed + 9 }
            // Redundant expressions -> SSA GVN + E-graph!
            let e1 = (seed + 7) * 3
            let e2 = (seed + 7) * 3
            // Dead overwrite + store-to-load forwarding -> MemorySSA + DSE!
            let mut buf = [0; 8]
            buf[2] = 999
            buf[2] = 42
            let forwarded = buf[2]
            // Loop-invariant expression inside `while` -> LICM!
            let mut acc = 0
            let mut i = 0
            let n = black_box(4)
            while i < n {
                let inv = (seed * 5) + 11
                acc = acc + inv
                i = i + 1
            }
            return p.x + p.y + p.z + e1 + e2 + forwarded + acc + stoke_abs_kernel(black_box(0 - 17))
        }

        fn main() -> int {
            let r = ssa_sroa_pipeline(black_box(3))
            println(r)
            return 0
        }
    "#;

    let art = compile_source_with_cpu(src, TargetOs::LinuxX86_64, CpuFeatures::native())
        .expect("SSA/SROA/STOKE pipeline compiles");
    let rep = &art.program.report;
    assert!(
        rep.sroa_scalarized_aggregates >= 1,
        "expected SROA to scalarize non-escaping `Pair3`"
    );
    assert!(
        rep.ssa_gvn_eliminations + rep.egraph_saturations >= 1,
        "expected SSA GVN / E-graph elimination"
    );
    assert!(
        rep.dse_eliminations >= 1 || rep.memory_ssa_forwards >= 1,
        "expected MemorySSA forwarding or DSE on overwritten `buf[2]`"
    );
    assert!(
        rep.stoke_synthesized_blocks >= 1,
        "expected STOKE superoptimizer to synthesize `(v ^ (v >> 63)) - (v >> 63)` -> `Abs(v)`"
    );

    // Verify result:
    // p: 5 + 8 + 12 = 25
    // e1 + e2: 30 + 30 = 60
    // forwarded: 42
    // acc: 4 * (15 + 11) = 104
    // stoke_abs_kernel(-17): 17
    // total = 25 + 60 + 42 + 104 + 17 = 248
    let (code, out) =
        compile_and_run_linux_with_cpu(src, "v03_ssa_sroa_stoke", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "248\n");
}

#[test]
fn test_v03_autovectorizer_simd_loop_tco_switch_and_pgo() {
    let src = r#"
        fn tail_acc(n: int, acc: int) -> int {
            if n <= 0 {
                return acc
            }
            return tail_acc(n - 1, acc + 2)
        }

        fn dense_switch(op: int, x: int) -> int {
            let mut r = 0
            match op {
                0 => { r = x + 1 }
                1 => { r = x + 2 }
                2 => { r = x + 4 }
                3 => { r = x + 8 }
                4 => { r = x + 16 }
                5 => { r = x + 32 }
                _ => { r = -1 }
            }
            return r
        }

        fn bittest_switch(ch: int) -> int {
            let mut r = 0
            match ch {
                2 => { r = 100 }
                7 => { r = 100 }
                19 => { r = 100 }
                41 => { r = 100 }
                53 => { r = 100 }
                _ => { r = 7 }
            }
            return r
        }

        fn vec_add_kernel(idx: int[0..31]) -> int {
            let mut a = [3; 32]
            let mut b = [5; 32]
            let mut dst = [0; 32]
            a[idx] = 100
            for i in 0..32 {
                dst[i] = a[i] + b[i]
            }
            return dst[idx] + dst[0]
        }

        fn main() -> int {
            println(tail_acc(black_box(300000), 0))
            println(dense_switch(black_box(4), 10) + dense_switch(black_box(99), 10))
            println(bittest_switch(black_box(41)) + bittest_switch(black_box(12)))
            println(vec_add_kernel(black_box(7) & 31))
            return 0
        }
    "#;

    let mut pgo_weights = std::collections::HashMap::new();
    pgo_weights.insert("tail_acc".to_string(), 999_999u64);
    pgo_weights.insert("vec_add_kernel".to_string(), 500_000u64);
    let v3 = CpuFeatures::from_name("x86-64-v3").expect("x86-64-v3 profile");
    let art = golda::compile_source_with_options(
        src,
        TargetOs::LinuxX86_64,
        v3,
        golda::ast::OptTier::O3,
        Some(&pgo_weights),
    )
    .expect("TCO/SIMD/Switch/PGO compiles");
    let rep = &art.program.report;
    assert!(
        rep.tail_calls_optimized >= 1,
        "expected `tail_acc` self-recursion converted to O(1)-stack `TailCallSelf`"
    );
    assert!(
        rep.loops_auto_vectorized >= 1,
        "expected `for i in 0..32 {{ dst[i] = a[i] + b[i] }}` auto-vectorized to `SimdVecLoop`"
    );
    // Check AVX2 `vpaddq ymm0, ymm0, ymm1` (`C5 FD D4 C1`), JumpTable `movsxd rax, [rcx + rax*4]` (`48 63 04 81`), and `bt rcx, rax` (`48 0F A3 C1`)!
    assert!(
        art.bytes
            .windows(4)
            .any(|w| w == [0xC5, 0xFD, 0xD4, 0xC1]),
        "expected AVX2 `vpaddq ymm0, ymm0, ymm1` (`C5 FD D4 C1`)"
    );
    assert!(
        art.bytes
            .windows(4)
            .any(|w| w == [0x48, 0x63, 0x04, 0x81]),
        "expected RIP-relative PIC jump table `movsxd rax, [rcx + rax*4]` (`48 63 04 81`)"
    );
    assert!(
        art.bytes
            .windows(4)
            .any(|w| w == [0x48, 0x0F, 0xA3, 0xC1]),
        "expected 64-bit `bt rcx, rax` (`48 0F A3 C1`) bitmask switch"
    );

    let (code, out) =
        compile_and_run_linux_with_cpu(src, "v03_vec_tco_switch", CpuFeatures::native());
    assert_eq!(code, 0);
    // tail_acc(300000, 0) = 600000
    // dense_switch(4, 10) + dense_switch(99, 10) = 26 + (-1) = 25
    // bittest_switch(41) + bittest_switch(12) = 100 + 7 = 107
    // vec_add_kernel(7) = (100 + 5) + (3 + 5) = 113
    assert_eq!(out, "600000\n25\n107\n113\n");
}

#[test]
fn test_v03_swisstable_eytzinger_and_opt_tiers_o0_to_o3_parity() {
    let src = r#"
        fn main() -> int {
            // Lanes 1, 3, 6 equal 0x4D (77) -> bitmask (1<<1) | (1<<3) | (1<<6) = 2 + 8 + 64 = 74
            let ctrl_word = 0x004D_0000_4D00_4D00
            let mask = swiss_match_mask(black_box(ctrl_word), black_box(0x4D))
            let eytz = [0, 40, 20, 60, 10, 30, 50, 70]
            let a = eytzinger_search(eytz, black_box(10))
            let b = eytzinger_search(eytz, black_box(40))
            let c = eytzinger_search(eytz, black_box(70))
            let miss = eytzinger_search(eytz, black_box(35))
            println(mask)
            println(a)
            println(b)
            println(c)
            println(miss)
            return 0
        }
    "#;

    // Verify incremental cache hit on identical second compilation AND `-O0..O3` parity!
    for (idx, level) in [
        golda::ast::OptTier::O0,
        golda::ast::OptTier::O1,
        golda::ast::OptTier::O2,
        golda::ast::OptTier::O3,
    ]
    .into_iter()
    .enumerate()
    {
        let art = golda::compile_source_with_options(
            src,
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            level,
            None,
        )
        .expect("tier compile");
        if level == golda::ast::OptTier::O3 {
            // Compile a second time with same options to verify incremental function cache hit!
            let art2 = golda::compile_source_with_options(
                src,
                TargetOs::LinuxX86_64,
                CpuFeatures::native(),
                level,
                None,
            )
            .expect("cached tier compile");
            assert!(
                art2.program.report.incremental_cache_hits >= 1,
                "expected incremental per-function FNV-1a cache hit on repeat compile"
            );
        }
        let bin_path = format!("/tmp/golda_v03_tier_{idx}_{}.bin", std::process::id());
        std::fs::write(&bin_path, &art.bytes).expect("write tier bin");
        let _ = Command::new("chmod").args(["+x", &bin_path]).status();
        let output = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(output.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&output.stdout);
        // mask = (1 << 1) | (1 << 3) | (1 << 6) = 2 + 8 + 64 = 74
        // eytz: 10 -> 4, 40 -> 1, 70 -> 7, 35 -> -1
        assert_eq!(
            stdout, "74\n4\n1\n7\n-1\n",
            "tier {level:?} diverged!"
        );
    }
}

#[test]
fn test_v03_multitarget_aarch64_and_riscv64_elf64_and_trust_suite() {
    let cross_src = r#"
        fn add_mul(a: int, b: int) -> int {
            return (a + b) * 3
        }
        fn main() -> int {
            let v = add_mul(7, 8)
            return v
        }
    "#;

    // 1. Linux AArch64 (`EM_AARCH64 = 183`)
    let arm_art = golda::compile_source_with_options(cross_src, TargetOs::LinuxAarch64,CpuFeatures::baseline(),golda::ast::OptTier::O0,None)
        .expect("Linux AArch64 cross-compilation succeeds");
    assert_eq!(&arm_art.bytes[0..4], b"\x7fELF");
    let arm_machine = u16::from_le_bytes([arm_art.bytes[18], arm_art.bytes[19]]);
    assert_eq!(arm_machine, 183, "expected ELF64 EM_AARCH64 (183)");
    assert!(
        arm_art
            .bytes
            .windows(4)
            .any(|w| w == [0x01, 0x00, 0x00, 0xD4]),
        "expected AArch64 `svc #0` (`01 00 00 D4`) Linux syscall instruction"
    );

    // 2. Linux RISC-V 64 (`EM_RISCV = 243`)
    let rv_art = golda::compile_source_with_options(cross_src, TargetOs::LinuxRiscv64,CpuFeatures::baseline(),golda::ast::OptTier::O0,None)
        .expect("Linux RISC-V64 cross-compilation succeeds");
    assert_eq!(&rv_art.bytes[0..4], b"\x7fELF");
    let rv_machine = u16::from_le_bytes([rv_art.bytes[18], rv_art.bytes[19]]);
    assert_eq!(rv_machine, 243, "expected ELF64 EM_RISCV (243)");
    assert!(
        rv_art
            .bytes
            .windows(4)
            .any(|w| w == [0x73, 0x00, 0x00, 0x00]),
        "expected RISC-V64 `ecall` (`73 00 00 00`) Linux syscall instruction"
    );

    // 3. Exhaustive Formal Bitvector Proof Engine (`prove`) + Differential Fuzzer (`fuzz`)
    let total_cases = golda::trust::prove_peephole_identities_exhaustive()
        .expect("exhaustive formal bitvector proof suite passes");
    assert!(
        total_cases >= 130_000,
        "expected >= 130,000 formal bitvector theorem cases, got {total_cases}"
    );

    let fuzzed = golda::trust::run_differential_fuzzer(25)
        .expect("differential fuzzer (-O0 vs -O3 + native ELF64) passes");
    assert_eq!(fuzzed, 25);

    // 4. End-to-end showcase `examples/09_nextgen_optimizer.gld`
    let bin_path = format!("/tmp/golda_ex09_{}.bin", std::process::id());
    compile_file_to_path_with_cpu(
        Path::new("examples/09_nextgen_optimizer.gld"),
        Path::new(&bin_path),
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
    )
    .expect("compile examples/09_nextgen_optimizer.gld");
    let out = exec_bin_retry_etxtbsy(&bin_path);
    let _ = std::fs::remove_file(&bin_path);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("31250125000"));
    assert!(text.contains("JumpTable switch = 167"));
}

#[test]
fn test_portable_sse2_static_qword_array_sum_matches_native() {
    let src = r#"
fn main() -> int {
    let mut values: [int; 64] = [0; 64]
    for i in 0..64 {
        values[i] = (i * 17) - 300
    }
    let mut odd: [int; 17] = [0; 17]
    for i in 0..17 {
        odd[i] = i + 1
    }
    let odd_total = array_sum(odd)
    assert_eq(odd_total, 153)

    let mut total = 0
    for _ in 0..1001 {
        total = total + array_sum(values)
    }
    assert_eq(total, 1001 * 15072)
    return 0
}
"#;

    let (base_code, _) = compile_and_run_linux_with_cpu(
        src,
        "portable_sse2_array_sum",
        CpuFeatures::baseline(),
    );
    let (native_code, _) = compile_and_run_linux_with_cpu(
        src,
        "native_array_sum",
        CpuFeatures::native(),
    );
    assert_eq!(base_code, 0, "portable SSE2 array reduction failed");
    assert_eq!(native_code, 0, "native array reduction failed");
}

#[test]
fn test_licm_hoists_repeated_array_reductions_without_changing_zero_trip_behavior() {
    let src = r#"
fn repeat_sum(n: int) -> int {
    let mut values: [int; 64] = [0; 64]
    for i in 0..64 {
        values[i] = i + 1
    }
    let mut total = 0
    for _ in 0..n {
        total = total + array_sum(values)
    }
    return total
}

fn repeat_indexed_sum(n: int) -> int {
    let mut values: [int; 64] = [0; 64]
    for i in 0..64 {
        values[i] = i + 1
    }
    let mut total = 0
    for _ in 0..n {
        for i in 0..64 {
            total = total + values[i]
        }
    }
    return total
}

fn main() -> int {
    assert_eq(repeat_sum(0), 0)
    assert_eq(repeat_sum(-3), 0)
    assert_eq(repeat_sum(3), 6240)
    assert_eq(repeat_indexed_sum(0), 0)
    assert_eq(repeat_indexed_sum(-3), 0)
    assert_eq(repeat_indexed_sum(3), 6240)
    return 0
}
"#;

    let (base_code, _) = compile_and_run_linux_with_cpu(
        src,
        "licm_repeated_array_sum",
        CpuFeatures::baseline(),
    );
    let (native_code, _) = compile_and_run_linux_with_cpu(
        src,
        "licm_repeated_array_sum_native",
        CpuFeatures::native(),
    );
    assert_eq!(base_code, 0, "portable repeated array sum failed");
    assert_eq!(native_code, 0, "native repeated array sum failed");
}

#[test]
fn test_v03_mod4_unroll_bmi2_mulx_and_static_avx2_arraysum() {
    let src = r#"
fn kernel_mod4(n: int) -> int {
    let mut acc: int = 0
    let mut state: int = 123456789
    for i in 0..n {
        state = (state + i) ^ (state >> 3)
        let clr = state & (state - 1)
        let q = (clr ^ (i / 10)) + popcnt(i)
        let step = if (i & 3) == 0 {
            i / 7
        } else {
            i & 255
        }
        acc = acc + q + step + (state & 65535)
    }
    return acc
}

fn sum_sizes(x: int) -> int {
    let mut a4: [int; 4] = [10, 20, 30, 40]
    let mut a7: [int; 7] = [1, 2, 3, 4, 5, 6, 7]
    let mut a100: [int; 100] = [0; 100]
    for k in 0..100 {
        a100[k] = k * 19 + 7
    }
    a4[0] = x
    a7[6] = x * 4 + 10
    a100[0] = x
    return sum(a4) + sum(a7) + sum(a100)
}

fn series_unparenthesized(n: int) -> int {
    let mut s: int = 0
    for i in 0..n {
        s = s + i * 3 + 5
    }
    return s
}

fn main() {
    let mut chk: int = 0
    for n in 0..18 {
        chk = chk + kernel_mod4(n)
    }
    println(chk)
    println(kernel_mod4(1003))
    println(sum_sizes(black_box(15)))
    println(series_unparenthesized(1000000000))
}
"#;

    let v3_art = golda::compile_source_with_options(
        src,
        TargetOs::LinuxX86_64,
        CpuFeatures::from_name("x86-64-v3").unwrap(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("O3 x86-64-v3 compile");

    // Verify BMI2 `mulx` (`C4 C2|E2 F3 F6 ...`) and AVX2 `vpaddq ymm` (`C5 FD|F5|ED|E5 D4 ...`) are emitted!
    assert!(
        v3_art
            .bytes
            .windows(4)
            .any(|w| w[0] == 0xC4 && (w[1] == 0xC2 || w[1] == 0xE2) && w[2] == 0xF3 && w[3] == 0xF6),
        "expected BMI2 MULX instruction in x86-64-v3 build"
    );
    assert!(
        v3_art
            .bytes
            .windows(3)
            .any(|w| w[0] == 0xC5 && (w[1] == 0xFD || w[1] == 0xF5 || w[1] == 0xED || w[1] == 0xE5) && w[2] == 0xD4),
        "expected unrolled 4-accumulator AVX2 VPADDQ YMM in x86-64-v3 build"
    );

    let (base_code, base_out) =
        compile_and_run_linux_with_cpu(src, "mod4_mulx_base", CpuFeatures::baseline());
    let (nat_code, nat_out) =
        compile_and_run_linux_with_cpu(src, "mod4_mulx_nat", CpuFeatures::native());

    assert_eq!(base_code, 0);
    assert_eq!(nat_code, 0);
    assert_eq!(
        base_out, nat_out,
        "portable baseline and O3 native must produce bit-identical output across n=0..17, n=1003, sum_sizes, and 1B series"
    );
    assert!(nat_out.contains("1500000003500000000"));
}

#[test]
fn test_v04_zig_bitint_i1_u8_u23_f32_compact_memory_and_avx2_sum() {
    let src = r#"
        fn test_bitwidths(x: int) -> int {
            let b0: i1 = i1(x)
            let u0: u1 = u1(x)
            let m23: u23 = u23(x + 8388607)
            let s13: i13 = i13(-17)
            return i64(b0) * 1000 + i64(u0) * 100 + i64(m23) + i64(s13)
        }

        fn packed_u8_kernel(idx: int[0..127]) -> int {
            let mut bytes: [u8; 128] = [u8(3); 128]
            bytes[idx] = u8(200)
            return array_sum(bytes)
        }

        fn packed_u23_kernel(idx: int[0..63]) -> int {
            let mut ids: [u23; 64] = [u23(1000); 64]
            ids[idx] = u23(5000000)
            return array_sum(ids)
        }

        fn packed_f32_kernel(idx: int[0..15]) -> float {
            let mut vals: [f32; 16] = [f32(1.5); 16]
            vals[idx] = f32(4.25)
            return f64(vals[idx]) + f64(vals[0])
        }

        fn main() -> int {
            println(@bit_size_of(i1))
            println(@bit_size_of(u23))
            println(@bit_size_of(f32))
            println(@size_of(u8))
            println(@size_of(u23))
            // x = 1 -> b0 = -1 (two's complement i1!), u0 = 1, m23 = 0 (wraps 2^23!), s13 = -17
            // -1000 + 100 + 0 - 17 = -917
            println(test_bitwidths(black_box(1)))
            // 127 * 3 + 200 = 581
            println(packed_u8_kernel(black_box(9) & 127))
            // 63 * 1000 + 5000000 = 5063000
            println(packed_u23_kernel(black_box(5) & 63))
            // 4.25 + 1.5 = 5.75
            println(packed_f32_kernel(black_box(3) & 15))
            return 0
        }
    "#;

    let v3 = CpuFeatures::from_name("x86-64-v3").unwrap();
    let art = golda::compile_source_with_options(
        src,
        TargetOs::LinuxX86_64,
        v3,
        golda::ast::OptTier::O3,
        None,
    )
    .expect("Zig BitInt + f32 compiles cleanly");

    // Verify compact stack memory layout:
    // - `[u8; 128]` occupies 128 bytes = 16 qwords (8x smaller than 128 qwords!)
    // - `[u23; 64]` occupies 256 bytes = 32 qwords (2x smaller than 64 qwords!)
    // - `[f32; 16]` occupies 64 bytes = 8 qwords (2x smaller than 16 qwords!)
    let u8_fn = art
        .program
        .funcs
        .iter()
        .find(|f| f.name == "packed_u8_kernel")
        .unwrap();
    let bytes_slot = u8_fn.locals.iter().find(|l| l.name == "bytes").unwrap();
    assert_eq!(bytes_slot.qword_count, 16, "[u8; 128] must pack into 128B (16 qwords)");

    let u23_fn = art
        .program
        .funcs
        .iter()
        .find(|f| f.name == "packed_u23_kernel")
        .unwrap();
    let ids_slot = u23_fn.locals.iter().find(|l| l.name == "ids").unwrap();
    assert_eq!(ids_slot.qword_count, 32, "[u23; 64] must pack into 256B (32 qwords)");

    // Verify AVX2 `vpsadbw` (`C5 F5 F6`) for `[u8; N]` and `vpmovzxdq` (`C4 E2 7D 35`) for `[u23; N]`!
    assert!(
        art.bytes.windows(3).any(|w| w == [0xC5, 0xF5, 0xF6]),
        "expected AVX2 `vpsadbw` 32-byte/iter sum on `[u8; 128]`"
    );
    assert!(
        art.bytes.windows(4).any(|w| w == [0xC4, 0xE2, 0x7D, 0x35]),
        "expected AVX2 `vpmovzxdq` widening SIMD sum on `[u23; 64]`"
    );

    let (code, out) = compile_and_run_linux_with_cpu(src, "v04_bitint_f32", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "1\n23\n32\n1\n4\n-917\n581\n5063000\n5.75\n");
}

#[test]
fn test_v04_fat_pointer_slices_array_and_ownedbuf_interop() {
    let src = r#"
        fn sum_u23_view(s: &[u23]) -> int {
            return slice_sum(s) + len(s)
        }

        fn mutate_and_sum(s: &mut [int], k: int) -> int {
            if len(s) > 2 {
                s[2] = k
            }
            return slice_sum(s) + s[0]
        }

        fn main() -> int {
            let mut arr_u23: [u23; 8] = [u23(100); 8]
            arr_u23[3] = u23(500000)
            println(sum_u23_view(&arr_u23))

            let mut arr_i64 = [10, 20, 30, 40]
            println(mutate_and_sum(&mut arr_i64, black_box(999)))

            // Zero-copy slice over linear `OwnedBuf`!
            let b = alloc_buf(4)
            buf_write(b, 0, 7)
            buf_write(b, 1, 11)
            buf_write(b, 2, 13)
            buf_write(b, 3, 17)
            let sb: &[int] = slice_from_buf(b, 4)
            let total = slice_sum(sb)
            free_buf(b)
            println(total)
            return 0
        }
    "#;

    let (code, out) = compile_and_run_linux_with_cpu(src, "v04_slices", CpuFeatures::native());
    assert_eq!(code, 0);
    // sum_u23_view: (7 * 100 + 500000) + 8 = 500708
    // mutate_and_sum: (10 + 20 + 999 + 40) + 10 = 1079
    // OwnedBuf slice: 7 + 11 + 13 + 17 = 48
    assert_eq!(out, "500708\n1079\n48\n");
}

#[test]
fn test_v04_polyvariant_first_futamura_while_vm_interpreter() {
    // A Turing-complete register-machine bytecode VM with backward conditional jumps (`OP_JNZ = 4`)!
    // Program computes `r0 + (n + (n - 1) + ... + 1)`:
    //   0: ADD_R0_R1        (op=2)  -> r0 = r0 + r1
    //   1: ADD_IMM_R1 -1    (op=1, -1) -> r1 = r1 - 1
    //   3: JNZ_R1 0         (op=4, target=0) -> if r1 != 0 { pc = 0 }
    //   5: HALT             (op=0)
    let src = r#"
        fn run_vm(seed: int, count: int) -> int {
            let prog = [2, 1, -1, 4, 0, 0, 0, 0]
            let mut pc = 0
            let mut r0 = seed
            let mut r1 = count
            while pc >= 0 and pc < 6 {
                let op = prog[pc & 7]
                if op == 0 {
                    return r0
                } else {
                    if op == 1 {
                        r1 = r1 + prog[(pc + 1) & 7]
                        pc = pc + 2
                    } else {
                        if op == 2 {
                            r0 = r0 + r1
                            pc = pc + 1
                        } else {
                            if op == 4 {
                                if r1 != 0 {
                                    pc = prog[(pc + 1) & 7]
                                } else {
                                    pc = pc + 2
                                }
                            } else {
                                return -1
                            }
                        }
                    }
                }
            }
            return r0
        }

        fn main() -> int {
            // 100 + (10 + 9 + ... + 1) = 155
            println(run_vm(black_box(100), black_box(10)))
            return 0
        }
    "#;

    let art = golda::compile_source_with_options(
        src,
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("Futamura while-VM compiles");

    assert!(
        art.program.report.supercomp_futamura_projections >= 1,
        "expected polyvariant 1st Futamura Projection to specialize the `while` bytecode VM"
    );
    let vm_fn = art
        .program
        .funcs
        .iter()
        .find(|f| f.name == "run_vm")
        .unwrap();
    // Verify `prog[pc]` dispatch array indexing inside `run_vm` is 100% eliminated!
    let has_prog_index = vm_fn
        .body
        .iter()
        .any(|st| format!("{st:?}").contains("Index {"));
    assert!(
        !has_prog_index,
        "expected 1st Futamura Projection to eliminate all `prog[pc]` bytecode fetches from `run_vm`"
    );

    let (code, out) = compile_and_run_linux_with_cpu(src, "v04_futamura_vm", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "155\n");
}

#[test]
fn test_v04_dedicated_xmm_regalloc_7gpr_leaf_and_1insn_sib() {
    let src = r#"
        fn fpu_integrator(steps: int, dt: float) -> float {
            let mut x = 1.0
            let mut y = 0.0
            let mut vx = 0.0
            let mut vy = 1.0
            let mut e = 0.0
            for i in 0..steps {
                vx = vx - x * dt
                vy = vy - y * dt
                x = x + vx * dt
                y = y + vy * dt
                e = e + (x * x + y * y) * 0.001
            }
            return x + y + e
        }

        fn leaf_7gpr(n: int) -> int {
            let mut a = 1
            let mut b = 2
            let mut c = 3
            let mut d = 4
            let mut e = 5
            let mut f = 6
            let mut g = 7
            for i in 0..n {
                a = a + b
                b = b ^ c
                c = c + d
                d = d ^ e
                e = e + f
                f = f ^ g
                g = g + i
            }
            return a + b + c + d + e + f + g
        }

        fn main() -> int {
            // cos(1) + sin(1) + 1.0 = 0.540302 + 0.841471 + 1.0 = 2.381773
            let res = fpu_integrator(black_box(1000), black_box(0.001))
            if res > 2.35 and res < 2.41 {
                println(1)
            } else {
                println(0)
            }
            println(leaf_7gpr(black_box(20)))
            return 0
        }
    "#;

    let art = golda::compile_source_with_options(
        src,
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("XMM + 7-GPR leaf compiles");

    // Verify `leaf_7gpr` allocates > 5 callee-saved/leaf GPRs (using `rsi`/`rdi` alongside `r12..r15, rbx`)!
    let leaf_fn = art
        .program
        .funcs
        .iter()
        .find(|f| f.name == "leaf_7gpr")
        .unwrap();
    let leaf_plan =
        golda::regalloc::allocate_registers_and_frame(leaf_fn, TargetOs::LinuxX86_64);
    assert!(
        leaf_plan.reg_of_slot.len() >= 7,
        "expected pure leaf `leaf_7gpr` to allocate >= 7 scalar locals in hardware GPRs, got {}",
        leaf_plan.reg_of_slot.len()
    );

    // Verify `fpu_integrator` allocates all 6 `float` variables (`dt, x, y, vx, vy, e`) into `xmm6..xmm13`!
    let fpu_fn = art
        .program
        .funcs
        .iter()
        .find(|f| f.name == "fpu_integrator")
        .unwrap();
    let fpu_plan =
        golda::regalloc::allocate_registers_and_frame(fpu_fn, TargetOs::LinuxX86_64);
    assert!(
        fpu_plan.xmm_of_slot.len() >= 5,
        "expected `fpu_integrator` float locals allocated in dedicated `xmm6..xmm13`, got {}",
        fpu_plan.xmm_of_slot.len()
    );

    let (code, out) = compile_and_run_linux_with_cpu(src, "v04_xmm_7gpr", CpuFeatures::native());
    assert_eq!(code, 0);
    assert!(out.starts_with("1\n"));
}

#[test]
fn test_v04_dynamic_autovectorizer_scale_bias_and_multifile_import() {
    let dir = std::env::temp_dir().join(format!("golda_v04_mod_test_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let helper_path = dir.join("vec_kernels.gld");
    let main_path = dir.join("main.gld");

    std::fs::write(
        &helper_path,
        r#"
        fn dyn_vec_add(n: int[0..64], probe: int[0..15]) -> int {
            let mut a = [10; 64]
            let mut b = [25; 64]
            let mut dst = [0; 64]
            a[probe] = 100
            for i in 0..n {
                dst[i] = a[i] + b[i]
            }
            return array_sum(dst) + dst[probe]
        }

        fn scale_bias_vec(idx: int[0..31]) -> int {
            let mut a = [3; 32]
            let mut dst = [0; 32]
            a[idx] = 10
            for i in 0..32 {
                dst[i] = a[i] * 4 + 7
            }
            return dst[idx] + dst[0]
        }
        "#,
    )
    .unwrap();

    std::fs::write(
        &main_path,
        r#"
        import "vec_kernels.gld"

        fn main() -> int {
            // 18 * 35 + (100 + 25) + 125 = 630 + 125 + 125 = 880
            println(dyn_vec_add(black_box(19) & 63, black_box(4) & 15))
            // (10 * 4 + 7) + (3 * 4 + 7) = 47 + 19 = 66
            println(scale_bias_vec(black_box(5) & 31))
            return 0
        }
        "#,
    )
    .unwrap();

    let bin_path = dir.join("main_bin");
    let art = golda::compile_file_to_path_with_options(
        &main_path,
        &bin_path,
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("multi-file import + dynamic/scale-bias vectorizer builds");

    assert!(
        art.program.report.loops_auto_vectorized >= 2,
        "expected both `dyn_vec_add` (0..n) and `scale_bias_vec` (*4 + 7) to auto-vectorize, got {}",
        art.program.report.loops_auto_vectorized
    );

    let output = exec_bin_retry_etxtbsy(bin_path.to_str().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "880\n66\n");
}

#[test]
fn test_v05_zero_bloat_lazy_std_and_all_63_types() {
    // 1. Minimal `main` has ZERO std_catalog bloat (sub-1KB standalone ELF64)!
    let minimal = compile_source("fn main() -> int { return 0 }", TargetOs::LinuxX86_64)
        .expect("minimal program compiles");
    assert!(
        minimal.bytes.len() <= 1024,
        "expected zero stdlib bloat (`<= 1024 B`), got {} B",
        minimal.bytes.len()
    );

    // 2. Verify the catalog has at least the historical 59 modules, then
    // exercise every currently registered module/type (the catalog can grow).
    assert!(golda::std_catalog::STD_MODULES.len() >= 59);
    assert!(golda::std_catalog::total_exported_types() >= 63);
    assert!(golda::std_catalog::ALL_COMPTIME_INTRINSICS.len() >= 90);

    let mut all_types_src = String::from("import std.*\nfn main() -> int {\n");
    for m in golda::std_catalog::STD_MODULES {
        for &ty_name in m.exported_types {
            let minimum_size = if ty_name == "Ipv4Endpoint" { 6 } else { 8 };
            all_types_src.push_str(&format!(
                "    @comptime_assert(@has_type(\"{ty_name}\"))\n    assert(@size_of(std.{ty_name}) >= {minimum_size})\n    assert(@size_of({ty_name}) == @size_of(std.{ty_name}))\n"
            ));
        }
    }
    all_types_src.push_str("    println(@size_of(std.SemanticVersion))\n    return 0\n}\n");

    let (code, out) =
        compile_and_run_linux_with_cpu(&all_types_src, "v05_all_63_types", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "24\n");
}

#[test]
fn test_v05_comptime_eval_and_intrinsics() {
    let src = r#"
        const OPT_log_level: int = 4

        enum Mode { Fast = 1, Safe = 2 }
        struct Pair { a: int, b: int }

        pure fn cube(x: int) -> int { return x * x * x }

        fn main() -> int {
            let inline_ct = @comptime_eval(cube(6) + std.hash.wyhash64(42, 7) - std.hash.wyhash64(42, 7))
            assert_eq(inline_ct, 216)

            @comptime_assert(@comptime_sha256_u64("abc") == 0xba7816bf_8f01cfea)
            @comptime_assert(@comptime_hex("0xDEAD_BEEF") == 3735928559)
            @comptime_assert(@semver_pack(0, 5, 0) > @semver_pack(0, 4, 9))
            @comptime_assert(@has_fn("cube") and @has_const("OPT_log_level") and @has_type("Pair"))
            @comptime_assert(@field_count(Pair) == 2 and @field_offset(Pair, "b") == 8)
            @comptime_assert(@enum_count(Mode) == 2 and @has_variant(Mode, "Safe"))

            assert_eq(std.options.log_level, 4)
            assert_eq(@option_or("log_level", 1), 4)
            assert_eq(@option_or("unset_opt", 99), 99)
            assert_eq(@static_str_map("zig", "rust", 1, "zig", 2, "golda", 3, -1), 2)
            assert_eq(@div_floor(-7, 3), -3)
            assert_eq(@mod_floor(-7, 3), 2)
            assert_eq(@overflow_mul(4000000000, 4000000000), true)
            assert_eq(@comptime_upper(@comptime_trim("  golda  ")), "GOLDA")
            println(@comptime_concat("v", @version_major(), ".", @version_minor(), ".", @version_patch()))
            return 0
        }
    "#;
    let (code, out) =
        compile_and_run_linux_with_cpu(src, "v05_comptime_intrinsics", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "v1.0.0\n");
}

#[test]
fn test_v05_native_atomics_erms_mem_and_cross_targets() {
    let src = r#"
        fn main() -> int {
            let b1 = std.mem.alloc(8)
            let b2 = std.mem.alloc(8)
            std.mem.fill(b1, 0, 8, 11)
            std.mem.copy(b2, 0, b1, 0, 8)
            assert_eq(std.mem.buf_read(b2, 5, -1), 11)

            std.atomic.store(b2, 3, 100)
            let prev = std.atomic.fetch_add(b2, 3, 25)
            assert_eq(prev, 100)
            let old = std.atomic.cas(b2, 3, 125, 500)
            assert_eq(old, 125)
            std.atomic.spin_loop_hint()
            println(std.atomic.load(b2, 3))

            std.mem.free(b1)
            std.mem.free(b2)
            return 0
        }
    "#;
    let (code, out) =
        compile_and_run_linux_with_cpu(src, "v05_atomics_erms", CpuFeatures::native());
    assert_eq!(code, 0);
    assert_eq!(out, "500\n");

    // Cross-target portability check for pure `std` + `@comptime` across Win64, AArch64, and RISC-V64!
    let cross_src = r#"
        fn main() -> int {
            let ip = std.net.ipv4_pack(10, 0, 0, 1)
            if std.net.ipv4_in_subnet(ip, std.net.ipv4_pack(10, 0, 0, 0), 8) {
                return @comptime_eval(std.math.gcd(48, 18) - 6)
            }
            return 1
        }
    "#;
    for target in [
        TargetOs::WindowsX86_64,
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
    ] {
        let art = compile_source(cross_src, target)
            .unwrap_or_else(|e| panic!("cross-compile to {target:?} failed: {}", e.title));
        assert!(art.bytes.len() > 128);
    }
}

#[test]
fn test_v05_showcase_lazy_helpers_and_checks_native_parity() {
    let showcase_path = Path::new("examples/11_v05_mega_std_and_comptime.gld");
    let mut baseline_stdout: Option<String> = None;

    for (idx, (tier, cpu)) in [
        (golda::ast::OptTier::O0, CpuFeatures::baseline()),
        (golda::ast::OptTier::O1, CpuFeatures::baseline()),
        (golda::ast::OptTier::O2, CpuFeatures::baseline()),
        (golda::ast::OptTier::O3, CpuFeatures::baseline()),
        (golda::ast::OptTier::O3, CpuFeatures::native()),
    ]
    .into_iter()
    .enumerate()
    {
        let bin_path = format!(
            "/tmp/golda_v05_showcase_{}_{idx}",
            std::process::id()
        );
        let result = golda::compile_file_to_path_with_options(
            showcase_path,
            Path::new(&bin_path),
            TargetOs::LinuxX86_64,
            cpu,
            tier,
            None,
        );
        // Lazy analysis no longer retains the unused Binom helper at low
        // tiers. Direct runtime Binom remains rejected in safety_tests.rs.
        let _art=result.unwrap_or_else(|e|panic!("v0.5 showcase failed at {tier:?}: {e}"));
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(
            out.status.code(),
            Some(0),
            "v0.5 showcase exited non-zero at {tier:?}"
        );
        let stdout_s = String::from_utf8_lossy(&out.stdout).to_string();
        assert!(stdout_s.contains("ALL v0.5.0 std namespaces"));
        if idx < 4 {
            if let Some(ref base) = baseline_stdout {
                assert_eq!(&stdout_s, base, "showcase stdout mismatch at {tier:?}");
            } else {
                baseline_stdout = Some(stdout_s);
            }
        }
    }
}

#[test]
fn test_v05_disassembly_audit_all_four_benchmarks_zero_hang_and_inlined_kernel() {
    for (idx, bench_file) in [
        "benchmarks/golda_01_series.gld",
        "benchmarks/golda_02_popcnt.gld",
        "benchmarks/golda_03_div_branch.gld",
        "benchmarks/golda_04_array_sum.gld",
    ]
    .into_iter()
    .enumerate()
    {
        let bin_path = format!(
            "/tmp/golda_bench_audit_{}_{idx}",
            std::process::id()
        );
        let art = golda::compile_file_to_path_with_options(
            Path::new(bench_file),
            Path::new(&bin_path),
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            golda::ast::OptTier::O3,
            None,
        )
        .unwrap_or_else(|e| panic!("failed to build `{bench_file}`: {e}"));

        if bench_file.ends_with("golda_03_div_branch.gld") {
            assert!(
                art.program.report.whole_prog_inlined >= 1,
                "expected `step_kernel` to be inlined into `main` in `03_div_branch`"
            );
            assert!(
                art.program.report.branchless_selects >= 1,
                "expected branchless `cmovg` synthesis in `03_div_branch`"
            );
        }

        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(
            out.status.code(),
            Some(0),
            "`{bench_file}` failed or did not exit 0"
        );
    }
}

#[test]
fn test_v06_variant_a_true_register_lir_machine_licm_symtab_and_disasm() {
    // 1. Verify Machine LICM + direct GPR `popcnt` in `golda_02_popcnt.gld`
    let dis_pop = golda::disassemble_file(
        Path::new("benchmarks/golda_02_popcnt.gld"),
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        Some("main"),
    )
    .expect("disassemble golda_02_popcnt");
    assert!(
        !dis_pop.contains(".byte"),
        "expected zero `.byte` fallbacks in popcnt disassembly:\n{dis_pop}"
    );
    let movabs_cnt_pop = dis_pop.matches("movabs").count();
    assert_eq!(
        movabs_cnt_pop, 1,
        "expected 64-bit golden-ratio constant hoisted to a single `movabs` outside the loop:\n{dis_pop}"
    );
    assert!(dis_pop.contains("popcnt rax,"));

    // 2. Verify Machine LICM + 1-insn SIB `lea` + `mulx` + `cmovg` in `golda_03_div_branch.gld`
    let dis_div = golda::disassemble_file(
        Path::new("benchmarks/golda_03_div_branch.gld"),
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        Some("main"),
    )
    .expect("disassemble golda_03_div_branch");
    assert!(
        !dis_div.contains(".byte"),
        "expected zero `.byte` fallbacks in div_branch disassembly:\n{dis_div}"
    );
    let movabs_cnt_div = dis_div.matches("movabs").count();
    assert_eq!(
        movabs_cnt_div, 1,
        "expected magic multiplier `0x6666666666666667` hoisted once outside loop:\n{dis_div}"
    );
    assert!(
        dis_div.contains("*8+7]") && dis_div.contains("*4+3]"),
        "expected 1-instruction SIB `lea [r+r*8+7]` and `lea [r+r*4+3]`:\n{dis_div}"
    );
    assert!(dis_div.contains("cmovg"));

    // 3. Verify `-g` ELF64 `.symtab` / `.strtab` emission & execution
    let sym_bin = format!("/tmp/golda_v06_symtab_{}", std::process::id());
    golda::compile_file_to_path_with_symbols(
        Path::new("benchmarks/golda_02_popcnt.gld"),
        Path::new(&sym_bin),
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        None,
        true,
    )
    .expect("build ELF64 with -g .symtab");
    let elf_bytes = std::fs::read(&sym_bin).expect("read ELF64");
    // ELF64 header: e_shnum at offset 60 (u16)
    let e_shnum = u16::from_le_bytes([elf_bytes[60], elf_bytes[61]]);
    assert!(
        e_shnum >= 6,
        "expected ELF64 with `-g` to emit section headers including `.symtab`/`.strtab`, got e_shnum={e_shnum}"
    );
    assert!(
        elf_bytes.windows(7).any(|w| w == b".symtab")
            && elf_bytes.windows(6).any(|w| w == b"_start")
            && elf_bytes.windows(4).any(|w| w == b"main"),
        "expected `.symtab`, `_start`, and `main` in symbol-annotated ELF64"
    );
    let out = exec_bin_retry_etxtbsy(&sym_bin);
    let _ = std::fs::remove_file(&sym_bin);
    assert_eq!(out.status.code(), Some(0));
}

#[test]
fn test_v06_mmio_device_capabilities_and_static_hardware_proofs_e0501_to_e0505() {
    // E0501: Overlapping physical MMIO device apertures
    expect_compile_err(
        r#"
        device DevA @ 0x4000_0000..0x4000_0100 { reg R0 @ 0x00: rw u32 }
        device DevB @ 0x4000_0080..0x4000_0180 { reg R1 @ 0x00: rw u32 }
        fn main() {}
        "#,
        "E0501",
    );

    // E0502: Unaligned `u32` register (`0x02` is not 4-byte aligned)
    expect_compile_err(
        r#"
        device BadAlign @ 0x4000_0000..0x4000_0100 { reg CTRL @ 0x02: rw u32 }
        fn main() {}
        "#,
        "E0502",
    );

    // E0502: Register exceeds device MMIO aperture
    expect_compile_err(
        r#"
        device TinyDev @ 0x4000_0000..0x4000_0008 { reg OUT_OF_RANGE @ 0x08: rw u32 }
        fn main() {}
        "#,
        "E0502",
    );

    // E0503: Duplicate `claim_device` while capability is still active
    expect_compile_err(
        r#"
        device Uart0 @ 0x4000_0000..0x4000_0100 { reg THR @ 0x00: wo u8 }
        fn main() {
            let u1 = claim_device(Uart0)
            let u2 = claim_device(Uart0)
            release_device(u1)
            release_device(u2)
        }
        "#,
        "E0503",
    );

    // E0504: Reading a `wo` register & writing a `ro` register
    expect_compile_err(
        r#"
        device Uart0 @ 0x4000_0000..0x4000_0100 {
            reg THR @ 0x00: wo u8,
            reg LSR @ 0x04: ro u8,
        }
        fn main() {
            let u = claim_device(Uart0)
            let bad = mmio_read(u, THR)
            release_device(u)
        }
        "#,
        "E0504",
    );
    expect_compile_err(
        r#"
        device Uart0 @ 0x4000_0000..0x4000_0100 {
            reg THR @ 0x00: wo u8,
            reg LSR @ 0x04: ro u8,
        }
        fn main() {
            let u = claim_device(Uart0)
            mmio_write(u, LSR, 1)
            release_device(u)
        }
        "#,
        "E0504",
    );

    // E0505: Reserved hardware bits not proven zero
    expect_compile_err(
        r#"
        device CtrlDev @ 0x4000_0000..0x4000_0100 {
            reg CR @ 0x00: rw u32 & 0x0000_00FF,
        }
        fn main() {
            let d = claim_device(CtrlDev)
            mmio_write(d, CR, 0x1FF)
            release_device(d)
        }
        "#,
        "E0505",
    );

    // Positive: 16550 UART `(ro, wo)` shadow register pair at `0x00` + re-claim after `release_device`
    let ok_src = r#"
        device Uart16550 @ 0x4000_2000..0x4000_2100 {
            reg RBR @ 0x00: ro u8,
            reg THR @ 0x00: wo u8,
            reg LCR @ 0x04: rw u32 & 0x0000_00FF,
        }
        fn main() {
            let u = claim_device(Uart16550)
            mmio_write(u, THR, 0x41)
            mmio_write(u, LCR, 0x03)
            let v = mmio_read(u, RBR)
            assert(v == 0x41)
            release_device(u)

            let u_again = claim_device(Uart16550)
            assert(mmio_read(u_again, LCR) == 0x03)
            release_device(u_again)
        }
    "#;
    compile_source(ok_src, TargetOs::LinuxX86_64).expect("valid shadow MMIO + re-claim");
}

#[test]
fn test_v06_phase_typed_linear_dma_and_hardware_fences_e0506() {
    // E0506: CPU `dma_read` while `DmaInFlight` (CPU/DMA race!)
    expect_compile_err(
        r#"
        fn main() {
            let b = dma_alloc(4)
            let xfer = dma_submit(b)
            let race = dma_read(xfer, 0, 0)
            let b2 = dma_complete(xfer)
            dma_free(b2)
        }
        "#,
        "E0506",
    );

    // E0506: CPU `dma_write` while `DmaInFlight`
    expect_compile_err(
        r#"
        fn main() {
            let b = dma_alloc(4)
            let xfer = dma_submit(b)
            dma_write(xfer, 0, 99)
            let b2 = dma_complete(xfer)
            dma_free(b2)
        }
        "#,
        "E0506",
    );

    // E0506: `dma_free` while `DmaInFlight` (IOMMU / physical page use-after-free!)
    expect_compile_err(
        r#"
        fn main() {
            let b = dma_alloc(4)
            let xfer = dma_submit(b)
            dma_free(xfer)
        }
        "#,
        "E0506",
    );

    // E0201: Using old `DmaBuf` variable after `dma_submit` consumed it
    expect_compile_err(
        r#"
        fn main() {
            let b = dma_alloc(4)
            let xfer = dma_submit(b)
            let stale = dma_read(b, 0, 0)
            let b2 = dma_complete(xfer)
            dma_free(b2)
        }
        "#,
        "E0201",
    );

    // Verify `sfence` and `lfence` are emitted in valid `examples/12_v06_zero_unsafe_driver_and_lir.gld`
    let dis = golda::disassemble_file(
        Path::new("examples/12_v06_zero_unsafe_driver_and_lir.gld"),
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        Some("main"),
    )
    .expect("disassemble v0.6 driver showcase");
    assert!(
        dis.contains("sfence") && dis.contains("lfence") && !dis.contains(".byte"),
        "expected hardware `sfence`, `lfence`, and zero `.byte` fallbacks in driver disassembly:\n{dis}"
    );
}

#[test]
fn test_v06_verified_contracts_irq_safe_and_max_stack_bytes_e0507_to_e0510() {
    // E0507: Call site violates `requires` precondition
    expect_compile_err(
        r#"
        pure fn safe_div_pct(x: int, den: int) -> int
            requires den >= 1 and den <= 100
        {
            return x / den
        }
        fn main() {
            let bad = safe_div_pct(500, 0)
        }
        "#,
        "E0507",
    );

    // E0508: Function body fails to prove `ensures` postcondition
    expect_compile_err(
        r#"
        pure fn broken_inc(x: int) -> int
            requires x >= 0 and x <= 100
            ensures result > x
        {
            return x
        }
        fn main() {}
        "#,
        "E0508",
    );

    // E0509: `irq_safe fn` attempting heap allocation
    expect_compile_err(
        r#"
        irq_safe fn bad_isr() {
            let b = alloc_buf(8)
            free_buf(b)
        }
        fn main() {}
        "#,
        "E0509",
    );

    // E0509: `irq_safe fn` calling a non-`irq_safe` helper
    expect_compile_err(
        r#"
        fn normal_helper(x: int) -> int { return x + 1 }
        irq_safe fn bad_isr(x: int) -> int { return normal_helper(x) }
        fn main() {}
        "#,
        "E0509",
    );

    // E0509: Recursive `irq_safe fn` (unbounded interrupt stack!)
    expect_compile_err(
        r#"
        irq_safe fn rec_isr(n: int) -> int {
            if n <= 0 { return 0 }
            return rec_isr(n - 1)
        }
        fn main() {}
        "#,
        "E0509",
    );

    // E0510: `@max_stack_bytes` rejects recursive call cycles
    expect_compile_err(
        r#"
        fn rec_fn(n: int) -> int {
            if n <= 0 { return 0 }
            return rec_fn(n - 1) + 1
        }
        fn main() {
            let s = @max_stack_bytes(rec_fn)
        }
        "#,
        "E0510",
    );
}

#[test]
fn test_v06_zero_unsafe_driver_showcase_o0_to_o3_native_parity() {
    let rep = verify_ll1_grammar();
    assert_eq!(rep.conflicts.len(), 0);

    let expected_out = "v0.6 zero-unsafe driver + LIR verified: 26 2 4 415975366\n";
    for (idx, (tier, cpu, with_syms)) in [
        (golda::ast::OptTier::O0, CpuFeatures::baseline(), false),
        (golda::ast::OptTier::O1, CpuFeatures::baseline(), false),
        (golda::ast::OptTier::O2, CpuFeatures::baseline(), false),
        (golda::ast::OptTier::O3, CpuFeatures::baseline(), false),
        (golda::ast::OptTier::O3, CpuFeatures::native(), true),
    ]
    .into_iter()
    .enumerate()
    {
        let bin_path = format!("/tmp/golda_v06_showcase_{}_{idx}", std::process::id());
        golda::compile_file_to_path_with_symbols(
            Path::new("examples/12_v06_zero_unsafe_driver_and_lir.gld"),
            Path::new(&bin_path),
            TargetOs::LinuxX86_64,
            cpu,
            tier,
            None,
            with_syms,
        )
        .unwrap_or_else(|e| panic!("v0.6 showcase failed at {tier:?}: {e}"));
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected_out);
    }
}

#[test]
fn test_v11_irq_controller_safety_model_e0511_e0512_and_baremetal_target() {
    // Happy path: linear IRQ capability + vector mask/ack/pending compiles & runs on Linux.
    let (code, _) = compile_and_run_linux(
        r#"
        irq_controller Gic @ 0x4000_2000..0x4000_2100 { vectors 16 }
        fn main() -> int {
            let gic = irq_claim(Gic)
            irq_enable(gic, 3)
            irq_disable(gic, 5)
            let pend = irq_pending(gic)
            irq_ack(gic)
            irq_release(gic)
            return pend + 1
        }
        "#,
        "irq_happy",
    );
    // `irq_pending` reads the (zeroed) BSS shadow, so `pend + 1` returns 1.
    assert_eq!(code, 1, "IRQ controller happy path should exit with `pend + 1` = 1");

    // E0511: overlapping IRQ controller apertures
    expect_compile_err(
        r#"
        irq_controller A @ 0x4000_2000..0x4000_2100 { vectors 4 }
        irq_controller B @ 0x4000_2080..0x4000_2200 { vectors 4 }
        fn main() -> int { return 0 }
        "#,
        "E0511",
    );

    // E0511: zero vectors
    expect_compile_err(
        r#"
        irq_controller Bad @ 0x4000_2000..0x4000_2100 { vectors 0 }
        fn main() -> int { return 0 }
        "#,
        "E0511",
    );

    // E0512: duplicate `irq_claim` while capability is still active
    expect_compile_err(
        r#"
        irq_controller Gic @ 0x4000_2000..0x4000_2100 { vectors 16 }
        fn main() -> int {
            let g1 = irq_claim(Gic)
            let g2 = irq_claim(Gic)
            irq_release(g1)
            irq_release(g2)
            return 0
        }
        "#,
        "E0512",
    );

    // E0512: out-of-range IRQ vector
    expect_compile_err(
        r#"
        irq_controller Gic @ 0x4000_2000..0x4000_2100 { vectors 4 }
        fn main() -> int {
            let g = irq_claim(Gic)
            irq_enable(g, 9)
            irq_release(g)
            return 0
        }
        "#,
        "E0512",
    );

    // E0512: unknown interrupt controller
    expect_compile_err(
        r#"
        fn main() -> int {
            let g = irq_claim(Nope)
            irq_release(g)
            return 0
        }
        "#,
        "E0512",
    );

    // E0512: `irq_release` on a non-capability value
    expect_compile_err(
        r#"
        irq_controller Gic @ 0x4000_2000..0x4000_2100 { vectors 16 }
        fn main() -> int {
            let g = irq_claim(Gic)
            irq_release(3)
            return 0
        }
        "#,
        "E0512",
    );

    // E0201: use-after-release (linear capability consumed)
    expect_compile_err(
        r#"
        irq_controller Gic @ 0x4000_2000..0x4000_2100 { vectors 16 }
        fn main() -> int {
            let g = irq_claim(Gic)
            irq_release(g)
            irq_enable(g, 3)
            return 0
        }
        "#,
        "E0201",
    );

    // Freestanding bare-metal target: builds a valid ELF64 with a `hlt` exit stub and NO
    // dynamic interpreter (PT_INTERP), proving it is libc-free.
    let bm_src = r#"
        irq_controller Gic @ 0x4000_2000..0x4000_2100 { vectors 16 }
        fn main() -> int {
            let gic = irq_claim(Gic)
            irq_enable(gic, 2)
            irq_ack(gic)
            irq_release(gic)
            return 42
        }
        "#;
    let art = golda::compile_source_with_options(
        bm_src,
        TargetOs::BareMetalX86_64,
        CpuFeatures::baseline(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("bare-metal IRQ program should compile");
    let bytes = &art.bytes;
    assert_eq!(&bytes[0..4], b"\x7fELF", "bare-metal output must be an ELF64");
    // `sti; hlt; jmp -2` freestanding exit stub is present.
    assert!(
        bytes.windows(4).any(|w| w == &[0xFB, 0xF4, 0xEB, 0xFE]),
        "bare-metal binary must contain the `sti; hlt; jmp` exit stub"
    );
    // No PT_INTERP program header (freestanding: no libc/dynamic loader).
    let phoff = u64::from_le_bytes(bytes[0x20..0x28].try_into().unwrap()) as usize;
    let phentsize = u16::from_le_bytes(bytes[0x36..0x38].try_into().unwrap()) as usize;
    let phnum = u16::from_le_bytes(bytes[0x44..0x46].try_into().unwrap()) as usize;
    let mut has_interp = false;
    for i in 0..phnum {
        let off = phoff + i * phentsize;
        let p_type = u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        if p_type == 3 { // PT_INTERP
            has_interp = true;
        }
    }
    assert!(!has_interp, "bare-metal ELF must not have a PT_INTERP (libc) segment");
}

#[test]
fn test_v07_futamura_1st_2nd_3rd_projections_and_comptime_params_o0_to_o3_parity() {
    let src = r#"
        fn interp_vm(code: &[int], x: int, y: int) -> int {
            let mut regs = [x, y, 0, 0]
            let mut pc = 0
            while pc >= 0 and pc < len(code) {
                let op = code[pc]
                match op {
                    0 => { return regs[code[pc + 1] & 3] }
                    1 => {
                        regs[code[pc + 1] & 3] = regs[code[pc + 2] & 3] + regs[code[pc + 3] & 3]
                        pc = pc + 4
                    }
                    2 => {
                        regs[code[pc + 1] & 3] = regs[code[pc + 2] & 3] * code[pc + 3]
                        pc = pc + 4
                    }
                    3 => {
                        regs[code[pc + 1] & 3] = regs[code[pc + 2] & 3] - regs[code[pc + 3] & 3]
                        pc = pc + 4
                    }
                    4 => {
                        if regs[code[pc + 1] & 3] == 0 {
                            pc = code[pc + 2]
                        } else {
                            pc = pc + 3
                        }
                    }
                    5 => {
                        if regs[code[pc + 1] & 3] > regs[code[pc + 2] & 3] {
                            pc = code[pc + 3]
                        } else {
                            pc = pc + 4
                        }
                    }
                    6 => {
                        pc = code[pc + 1]
                    }
                    _ => { return -1 }
                }
            }
            return regs[0]
        }

        fn scale_bias_dsl(comptime k: int, comptime b: int, v: int) -> int {
            return v * k + b
        }

        const LINEAR_PROG: [int; 10] = [2, 2, 0, 5, 1, 3, 2, 1, 0, 3]
        const GCD_PROG: [int; 26] = [
            4, 1, 22,
            4, 0, 24,
            5, 0, 1, 16,
            3, 1, 1, 0,
            6, 0,
            3, 0, 0, 1,
            6, 0,
            0, 0,
            0, 1
        ]

        // 1st Futamura Projection (`target = mix(interp, prog)`)
        comptime fn f1_linear = @futamura_1(interp_vm, &LINEAR_PROG)
        comptime fn f1_spec = @specialize(interp_vm, &LINEAR_PROG)

        // 2nd Futamura Projection (`compiler = mix(mix, interp)`)
        comptime vm_compiler = @futamura_2(interp_vm)
        comptime fn f2_gcd = @futamura_compile(vm_compiler, &GCD_PROG)

        // 3rd Futamura Projection (`cogen = mix(mix, mix)`)
        comptime cogen = @futamura_3()
        comptime cogen_vm_comp = @cogen_compiler(cogen, interp_vm)
        comptime fn f3_gcd = @cogen_compile(cogen, interp_vm, &GCD_PROG)
        comptime fn f3_via_comp = @futamura_compile(cogen_vm_comp, &LINEAR_PROG)

        @comptime_assert(@is_futamura_specialized(f1_linear), "f1 specialized")
        @comptime_assert(@is_futamura_specialized(f1_spec), "specialize alias")
        @comptime_assert(@is_futamura_specialized(f2_gcd), "f2 specialized")
        @comptime_assert(@is_futamura_specialized(f3_gcd), "f3 specialized")
        @comptime_assert(!@is_futamura_specialized(interp_vm), "interp itself not specialized")
        @comptime_assert(@bta_state_vars(interp_vm) >= 1, "pc state var")
        @comptime_assert(@futamura_opcodes(vm_compiler) >= 7, "7 opcodes")

        fn main() -> int {
            let a = f1_linear(black_box(9), black_box(4))
            let b = f1_spec(black_box(9), black_box(4))
            let c = f3_via_comp(black_box(9), black_box(4))
            let g2 = f2_gcd(black_box(252), black_box(105))
            let g3 = f3_gcd(black_box(252), black_box(105))
            let sb = scale_bias_dsl(7, 13, black_box(6))
            println(a + b + c)
            println(g2 * 100 + g3)
            println(sb)
            return 0
        }
    "#;

    // Cross-target emission check across all 4 supported architectures/OSes!
    for target in [
        TargetOs::LinuxX86_64,
        TargetOs::WindowsX86_64,
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
    ] {
        if matches!(target, TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64) {
            // These programs previously only checked ELF headers; partial backends
            // silently substituted zero for unsupported operations. Require rejection.
            let d = golda::compile_source_with_options(src,target,CpuFeatures::baseline(),golda::ast::OptTier::O3,None).err().expect("partial backend must reject unsupported program");
            assert_eq!(d.code,"E0902");
            continue;
        }
        let art = golda::compile_source_with_options(
            src,
            target,
            CpuFeatures::baseline(),
            golda::ast::OptTier::O3,
            None,
        )
        .unwrap_or_else(|e| panic!("cross-target {target:?} failed: {}", e.title));
        assert!(!art.bytes.is_empty());
        assert!(art.program.report.futamura_1st_specializations >= 2);
        assert!(art.program.report.futamura_2nd_compilers >= 1);
        assert!(art.program.report.futamura_3rd_cogens >= 1);
        assert!(art.program.report.futamura_direct_cfg_states >= 10);
    }

    // Native execution parity across `-O0`, `-O1`, `-O2`, `-O3` baseline, and `-O3` native!
    // `9*5 + 4 = 49` -> `a + b + c = 147`; `gcd(252, 105) = 21` -> `2121`; `6*7 + 13 = 55`
    let expected = "147\n2121\n55\n";
    for (idx, (tier, cpu)) in [
        (golda::ast::OptTier::O0, CpuFeatures::baseline()),
        (golda::ast::OptTier::O1, CpuFeatures::baseline()),
        (golda::ast::OptTier::O2, CpuFeatures::baseline()),
        (golda::ast::OptTier::O3, CpuFeatures::baseline()),
        (golda::ast::OptTier::O3, CpuFeatures::native()),
    ]
    .into_iter()
    .enumerate()
    {
        let art = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, cpu, tier, None)
            .expect("Futamura tier compile");
        let bin_path = format!("/tmp/golda_v07_futa_tier_{}_{idx}", std::process::id());
        std::fs::write(&bin_path, &art.bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin_path).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin_path, p).unwrap();
        }
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected);
    }
}

#[test]
fn test_v07_futamura_direct_lir_cfg_sroa_and_avx2_simd_disasm_audit() {
    let asm_gcd = golda::disassemble_file(
        Path::new("examples/13_v07_complete_futamura_projections.gld"),
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        Some("fast_gcd"),
    )
    .expect("disassemble fast_gcd");
    assert!(
        asm_gcd.contains("; === fast_gcd @"),
        "expected fast_gcd symbol in disassembly"
    );
    assert!(
        !asm_gcd.contains("sub rsp"),
        "expected zero stack frame (`0` spills, pure leaf GPRs after Array SROA) in `fast_gcd`:\n{asm_gcd}"
    );
    assert!(
        asm_gcd.contains("jg ") && asm_gcd.contains("sub "),
        "expected direct conditional branch & register subtraction in `fast_gcd`:\n{asm_gcd}"
    );

    let asm_collatz = golda::disassemble_file(
        Path::new("examples/13_v07_complete_futamura_projections.gld"),
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        Some("fast_collatz"),
    )
    .expect("disassemble fast_collatz");
    assert!(
        !asm_collatz.contains("sub rsp"),
        "expected zero stack frame (`0` spills, pure leaf GPRs) in `fast_collatz`:\n{asm_collatz}"
    );

    if CpuFeatures::native().avx2 {
        let asm_simd = golda::disassemble_file(
            Path::new("examples/13_v07_complete_futamura_projections.gld"),
            CpuFeatures::native(),
            golda::ast::OptTier::O3,
            Some("run_avx2_shader_pipeline"),
        )
        .expect("disassemble run_avx2_shader_pipeline");
        assert!(
            asm_simd.contains("vpaddq ymm0")
                && asm_simd.contains("vpaddq ymm1")
                && asm_simd.contains("vpaddq ymm2")
                && asm_simd.contains("vpaddq ymm3"),
            "expected 4-accumulator 128B/iter AVX2 `vpaddq ymm0..ymm3` cascade from Futamura-specialized VM:\n{asm_simd}"
        );
    }
}

#[test]
fn test_v07_futamura_diagnostics_e0403_to_e0406() {
    // 1. E0403: Passing a runtime value to a `comptime` parameter
    expect_compile_err(
        r#"
        fn spec_mul(comptime k: int, x: int) -> int {
            return x * k
        }
        fn main() -> int {
            let rt = black_box(5)
            return spec_mul(rt, 10)
        }
        "#,
        "E0403",
    );

    // 2. E0403: Linear `OwnedBuf` forbidden as a `comptime` parameter
    expect_compile_err(
        r#"
        fn bad_ct_buf(comptime b: OwnedBuf) -> int {
            free_buf(b)
            return 0
        }
        fn main() -> int {
            return 0
        }
        "#,
        "E0403",
    );

    // 3. E0404: `@futamura_1` missing static argument
    expect_compile_err(
        r#"
        fn interp(p: &[int], x: int) -> int {
            return p[0] + x
        }
        comptime fn bad_f1 = @futamura_1(interp)
        fn main() -> int {
            return 0
        }
        "#,
        "E0404",
    );

    // 4. E0405: `@futamura_compile` given a non-compiler handle
    expect_compile_err(
        r#"
        const PROG: [int; 2] = [1, 2]
        comptime not_a_compiler = 42
        comptime fn bad_f2 = @futamura_compile(not_a_compiler, &PROG)
        fn main() -> int {
            return 0
        }
        "#,
        "E0405",
    );

    // 5. E0406: `@cogen_compile` given an invalid cogen handle
    expect_compile_err(
        r#"
        fn interp(p: &[int], x: int) -> int {
            return p[0] + x
        }
        const PROG: [int; 2] = [1, 2]
        comptime bad_cogen = "invalid_handle"
        comptime fn bad_f3 = @cogen_compile(bad_cogen, interp, &PROG)
        fn main() -> int {
            return 0
        }
        "#,
        "E0406",
    );
}

#[test]
fn test_v07_complete_futamura_showcase_example_13_parity_and_alive2() {
    let ll1 = verify_ll1_grammar();
    assert_eq!(ll1.conflicts.len(), 0);

    let expected_out = "155\n21\n111\n1100\n83776\n";
    for (idx, (tier, cpu, with_syms)) in [
        (golda::ast::OptTier::O0, CpuFeatures::baseline(), false),
        (golda::ast::OptTier::O1, CpuFeatures::baseline(), false),
        (golda::ast::OptTier::O2, CpuFeatures::baseline(), false),
        (golda::ast::OptTier::O3, CpuFeatures::baseline(), false),
        (golda::ast::OptTier::O3, CpuFeatures::native(), true),
    ]
    .into_iter()
    .enumerate()
    {
        let bin_path = format!("/tmp/golda_v07_showcase_{}_{idx}", std::process::id());
        let art = golda::compile_file_to_path_with_symbols(
            Path::new("examples/13_v07_complete_futamura_projections.gld"),
            Path::new(&bin_path),
            TargetOs::LinuxX86_64,
            cpu,
            tier,
            None,
            with_syms,
        )
        .unwrap_or_else(|e| panic!("v0.7 showcase failed at {tier:?}: {e}"));
        if matches!(tier, golda::ast::OptTier::O3) {
            assert!(art.program.report.loops_auto_vectorized >= 1);
            assert!(art.program.report.futamura_direct_cfg_states >= 40);
        }
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected_out);
    }
}

#[test]
fn test_v08_zero_annotation_automatic_futamura_and_79b_leaf_parity() {
    // 1. Verify `fast_collatz` in `benchmarks/golda_06_futamura_cyclic_vm.gld` shrinks to <= 85 bytes
    //    using zero `push`, zero `pop`, and zero `rbp` stack frame!
    let asm_fc = golda::disassemble_file(
        Path::new("benchmarks/golda_06_futamura_cyclic_vm.gld"),
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        Some("fast_collatz"),
    )
    .expect("disassemble fast_collatz");
    assert!(
        asm_fc.contains("; === fast_collatz @") && asm_fc.contains("(79 bytes)"),
        "expected 79-byte zero-frame leaf `fast_collatz`, got:\n{asm_fc}"
    );
    assert!(
        !asm_fc.contains("push ") && !asm_fc.contains("pop ") && !asm_fc.contains("rbp"),
        "expected zero callee-saves and zero stack frame in `fast_collatz`:\n{asm_fc}"
    );

    // 2. Verify 100% Zero-Annotation Automatic Futamura specialization on BOTH:
    //    (a) call-site `&PROG` passed to an ordinary `fn run_vm(prog: &[int], x: int) -> int`
    //    (b) internal-const `fn run_internal_vm(x: int) -> int` referencing `CONST_PROG` directly!
    let src = r#"
        const PROG_A: [int; 29] = [
            1, 1, 1,
            13, 0, 2, 27,
            11, 0, 1, 19,
            4, 0, 1,
            5, 3, 1,
            12, 3,
            8, 0, 1,
            5, 3, 1,
            12, 3,
            99, 3
        ]

        fn run_vm_plain(prog: &[int], seed: int) -> int {
            let mut r0 = seed
            let mut r3 = 0
            let mut pc = 0
            while pc >= 0 and pc < len(prog) {
                let op = prog[pc]
                match op {
                    1 => { pc = pc + 3 }
                    4 => { r0 = r0 * 3 + prog[pc + 2]; pc = pc + 3 }
                    5 => { r3 = r3 + prog[pc + 2]; pc = pc + 3 }
                    8 => { r0 = r0 >> prog[pc + 2]; pc = pc + 3 }
                    11 => {
                        if (r0 & prog[pc + 2]) == 0 { pc = prog[pc + 3] } else { pc = pc + 4 }
                    }
                    12 => { pc = prog[pc + 1] }
                    13 => {
                        if r0 < prog[pc + 2] { pc = prog[pc + 3] } else { pc = pc + 4 }
                    }
                    _ => { return r3 }
                }
            }
            return r3
        }

        fn run_internal_const_vm(seed: int) -> int {
            let prog = [
                1, 1, 1,
                13, 0, 2, 27,
                11, 0, 1, 19,
                4, 0, 1,
                5, 3, 1,
                12, 3,
                8, 0, 1,
                5, 3, 1,
                12, 3,
                99, 3,
                0, 0, 0
            ]
            let mut r0 = seed
            let mut r3 = 0
            let mut pc = 0
            while pc >= 0 and pc < 29 {
                let op = prog[pc & 31]
                match op {
                    1 => { pc = pc + 3 }
                    4 => { r0 = r0 * 3 + prog[(pc + 2) & 31]; pc = pc + 3 }
                    5 => { r3 = r3 + prog[(pc + 2) & 31]; pc = pc + 3 }
                    8 => { r0 = r0 >> prog[(pc + 2) & 31]; pc = pc + 3 }
                    11 => {
                        if (r0 & prog[(pc + 2) & 31]) == 0 { pc = prog[(pc + 3) & 31] } else { pc = pc + 4 }
                    }
                    12 => { pc = prog[(pc + 1) & 31] }
                    13 => {
                        if r0 < prog[(pc + 2) & 31] { pc = prog[(pc + 3) & 31] } else { pc = pc + 4 }
                    }
                    _ => { return r3 }
                }
            }
            return r3
        }

        fn main() -> int {
            let a = run_vm_plain(&PROG_A, black_box(27))
            let b = run_internal_const_vm(black_box(27))
            println(a * 1000 + b)
            return 0
        }
    "#;

    let full_asm = golda::disassemble_source(src, CpuFeatures::native(), golda::ast::OptTier::O3, None)
        .expect("disassemble zero-annotation futamura");
    assert!(
        full_asm.contains("__autofut_run_vm_plain_"),
        "expected automatic call-site Futamura specialization symbol `__autofut_run_vm_plain_*`:\n{full_asm}"
    );

    for (idx, tier) in [
        golda::ast::OptTier::O0,
        golda::ast::OptTier::O1,
        golda::ast::OptTier::O2,
        golda::ast::OptTier::O3,
    ]
    .into_iter()
    .enumerate()
    {
        let art = golda::compile_source_with_options(
            src,
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            tier,
            None,
        )
        .expect("compile zero-annotation futamura");
        if matches!(tier, golda::ast::OptTier::O2 | golda::ast::OptTier::O3) {
            assert!(art.program.report.futamura_1st_specializations >= 2);
            assert!(art.program.report.futamura_direct_cfg_states >= 12);
        }
        let bin_path = format!("/tmp/golda_v08_autofut_{}_{idx}", std::process::id());
        std::fs::write(&bin_path, &art.bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin_path).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin_path, p).unwrap();
        }
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "111111\n");
    }
}

#[test]
fn test_v08_monomorphized_generics_const_generics_and_hm_inference() {
    let src = r#"
        struct Pair[A, B] {
            first: A,
            second: B,
        }

        struct Envelope[T] {
            tag_id: int,
            payload: Pair[T, bool],
        }

        enum ExprNode[T] {
            Zero,
            Val(T),
            Add(T, T),
        }

        fn pack_pair[A, B](a: A, b: B) -> Pair[A, B] {
            return new Pair[A, B] { first: a, second: b }
        }

        fn flip_pair[A, B](p: Pair[A, B]) -> Pair[B, A] {
            return Pair::[B, A]::{ first: p.second, second: p.first }
        }

        fn sum_fixed[const N: int](arr: [int; N]) -> int {
            let mut s = 0
            for i in 0..N {
                s = s + arr[i]
            }
            return s + N
        }

        fn eval_node(n: ExprNode[int]) -> int {
            return match n {
                ExprNode::Zero => 0,
                ExprNode::Val(v) => v,
                ExprNode::Add(a, b) => a + b,
            }
        }

        fn main() -> int {
            // HM-lite inferred generic calls + explicit turbofish calls!
            let p1 = pack_pair(30, true)
            let p2 = flip_pair(p1)
            let p3 = pack_pair::[int, int](12, 34)
            let env = new Envelope[int] {
                tag_id: 7,
                payload: new Pair[int, bool] { first: 50, second: p2.first },
            }
            let e_sum = eval_node(ExprNode::[int]::Zero)
                + eval_node(ExprNode::[int]::Val(9))
                + eval_node(ExprNode::[int]::Add(20, 22))
            let c3 = sum_fixed([10, 20, 30])
            let c5 = sum_fixed([1, 2, 3, 4, 5])
            let flag_bonus = if env.payload.second { 100 } else { 0 }
            println(p2.second + p3.first + p3.second + env.tag_id + env.payload.first + e_sum + c3 + c5 + flag_bonus)
            return 0
        }
    "#;

    // Cross-target check across all 4 targets!
    for target in [
        TargetOs::LinuxX86_64,
        TargetOs::WindowsX86_64,
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
    ] {
        if matches!(target, TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64) {
            // These programs previously only checked ELF headers; partial backends
            // silently substituted zero for unsupported operations. Require rejection.
            let d = golda::compile_source_with_options(src,target,CpuFeatures::baseline(),golda::ast::OptTier::O3,None).err().expect("partial backend must reject unsupported program");
            assert_eq!(d.code,"E0902");
            continue;
        }
        let art = golda::compile_source_with_options(
            src,
            target,
            CpuFeatures::baseline(),
            golda::ast::OptTier::O3,
            None,
        )
        .unwrap_or_else(|e| panic!("generics cross-target {target:?} failed: {}", e.title));
        assert!(!art.bytes.is_empty());
    }

    // Execution parity across `-O0`..`-O3` (`30 + 12 + 34 + 7 + 50 + 51 + 63 + 20 + 100 = 367`)
    for (idx, tier) in [
        golda::ast::OptTier::O0,
        golda::ast::OptTier::O1,
        golda::ast::OptTier::O2,
        golda::ast::OptTier::O3,
    ]
    .into_iter()
    .enumerate()
    {
        let art = golda::compile_source_with_options(
            src,
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            tier,
            None,
        )
        .expect("generics tier compile");
        let bin_path = format!("/tmp/golda_v08_gen_{}_{idx}", std::process::id());
        std::fs::write(&bin_path, &art.bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin_path).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin_path, p).unwrap();
        }
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "367\n");
    }

    // Negative E0604: bare `None` without type context
    expect_compile_err(
        r#"
        fn main() -> int {
            let x = None
            return 0
        }
        "#,
        "E0604",
    );

    // Negative E0604: unconstrained generic parameter
    expect_compile_err(
        r#"
        fn ghost[T](x: int) -> int {
            return x
        }
        fn main() -> int {
            return ghost(5)
        }
        "#,
        "E0604",
    );
}

#[test]
fn test_polymorphic_comptime_functions() {
    let src = r#"
        comptime fn id[T](x: T) -> T {
            return x
        }

        comptime fn comptime_max[T](a: T, b: T) -> T {
            if a > b { return a }
            return b
        }

        comptime fn pick_first[T](a: T, b: T) -> T {
            return id(a)
        }

        // Polymorphic comptime function with a trait bound.
        comptime fn cmax[T: Ord](a: T, b: T) -> T {
            if a > b { return a }
            return b
        }

        comptime fn repeat_const[const N: int](v: int) -> int {
            let mut acc = 0
            let mut i = 0
            while i < N {
                acc = acc + v
                i = i + 1
            }
            return acc
        }

        fn main() -> int {
            // Type-inferred comptime calls: each type instantiation is a
            // separate monomorphization, folded to a constant at compile time.
            let a = id(42)
            let b = id("hello")
            let c = comptime_max(10, 30)
            let d = comptime_max(7.5, 2.5)
            let e = pick_first(100, 200)
            let e2 = cmax(3, 8)
            let e3 = cmax(2.5, 1.5)

            // Explicit turbofish instantiation.
            let f = id::[bool](true)
            let g = comptime_max::[int](9, 4)

            // Const-generic comptime call.
            let h = repeat_const::[7](3)

            assert_eq(a, 42)
            assert_eq(b, "hello")
            assert_eq(c, 30)
            assert_eq(d, 7.5)
            assert_eq(e, 100)
            assert_eq(e2, 8)
            assert_eq(e3, 2.5)
            assert_eq(f, true)
            assert_eq(g, 9)
            assert_eq(h, 21)
            return 0
        }
    "#;

    // Compile + execute at every optimization tier.
    for tier in [
        golda::ast::OptTier::O0,
        golda::ast::OptTier::O1,
        golda::ast::OptTier::O2,
        golda::ast::OptTier::O3,
    ] {
        let art = golda::compile_source_with_options(
            src,
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            tier,
            None,
        )
        .unwrap_or_else(|e| panic!("poly comptime tier {tier:?} failed: {}", e.title));
        assert!(!art.bytes.is_empty());
        let bin_path = format!("/tmp/golda_polyct_{}_{}", std::process::id(), tier_rank(tier));
        std::fs::write(&bin_path, &art.bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin_path).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin_path, p).unwrap();
        }
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0), "poly comptime tier {tier:?} must exit 0");
    }

    // A polymorphic comptime fn used in a runtime context still monomorphizes
    // and evaluates correctly (pure functions are not restricted to comptime).
    let src2 = r#"
        comptime fn double[T](x: T) -> T {
            return x + x - x + x
        }
        fn main() -> int {
            let mut acc = 0
            let mut i = 0
            while i < 4 {
                acc = acc + double(i)
                i = i + 1
            }
            // double(i) = i + i - i + i = 2*i, so acc = 0 + 2 + 4 + 6 = 12.
            assert_eq(acc, 12)
            return 0
        }
    "#;
    let art = golda::compile_source_with_options(
        src2,
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("poly comptime runtime compile");
    let bin_path = format!("/tmp/golda_polyct_rt_{}", std::process::id());
    std::fs::write(&bin_path, &art.bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&bin_path).unwrap().permissions();
        p.set_mode(0o755);
        std::fs::set_permissions(&bin_path, p).unwrap();
    }
    let out = exec_bin_retry_etxtbsy(&bin_path);
    let _ = std::fs::remove_file(&bin_path);
    assert_eq!(out.status.code(), Some(0));
}

fn tier_rank(tier: golda::ast::OptTier) -> u8 {
    match tier {
        golda::ast::OptTier::O0 => 0,
        golda::ast::OptTier::O1 => 1,
        golda::ast::OptTier::O2 => 2,
        golda::ast::OptTier::O3 => 3,
    }
}

#[test]
fn test_v08_zero_stack_result_option_question_mark_and_exhaustiveness() {
    // 1. Disassembly proof: `Pair[A, B]` + `Option[int]` + destructuring `match` compiles to
    //    100% pure registers with ZERO `push`, ZERO `pop`, ZERO `rbp`, and ZERO `[rbp-` memory ops!
    let zero_stack_src = r#"
        struct Pair[A, B] { first: A, second: B }
        fn make_pair[A, B](a: A, b: B) -> Pair[A, B] {
            return new Pair[A, B] { first: a, second: b }
        }
        fn swap_pair[A, B](p: Pair[A, B]) -> Pair[B, A] {
            return new Pair[B, A] { first: p.second, second: p.first }
        }
        fn pos_double(x: int) -> Option[int] {
            if x <= 0 { return None }
            return Some(x * 2)
        }
        fn combine_pair_and_opt(a: int, b: int) -> int {
            let p = swap_pair(make_pair(a, b))
            return match pos_double(p.first + p.second) {
                Some(v) => v + 7,
                None => 0,
            }
        }
        fn main() -> int {
            return combine_pair_and_opt(black_box(10), black_box(15)) - 57
        }
    "#;
    let asm = golda::disassemble_source(
        zero_stack_src,
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        Some("combine_pair_and_opt"),
    )
    .expect("disassemble combine_pair_and_opt");
    assert!(
        !asm.contains("push ") && !asm.contains("pop ") && !asm.contains("[rbp"),
        "expected zero-stack pure-register scalarization of `Pair` + `Option` + `match`:\n{asm}"
    );

    // 2. Negative diagnostics:
    //    - E0108: non-exhaustive ADT `match` missing `Err`
    expect_compile_err(
        r#"
        fn bad_match(r: Result[int, int]) -> int {
            return match r {
                Ok(v) => v,
            }
        }
        fn main() -> int {
            return bad_match(Result::[int, int]::Ok(1))
        }
        "#,
        "E0108",
    );

    //    - E0602: `?` operator used on non-`Option`/`Result` integer
    expect_compile_err(
        r#"
        fn bad_q(x: int) -> Result[int, int] {
            let y = x?
            return Ok(y)
        }
        fn main() -> int {
            return 0
        }
        "#,
        "E0602",
    );

    //    - E0602: `?` propagating `Option` inside function returning `Result`
    expect_compile_err(
        r#"
        fn get_opt(x: int) -> Option[int] {
            return Some(x)
        }
        fn mismatch_q(x: int) -> Result[int, int] {
            let v = get_opt(x)?
            return Ok(v)
        }
        fn main() -> int {
            return 0
        }
        "#,
        "E0602",
    );

    //    - E0601: mutable `&mut [int]` slice inside tagged-union ADT payload (`str` and `&[T]` are allowed in v0.9!)
    expect_compile_err(
        r#"
        enum BadMsg {
            Empty,
            MutBuf(&mut [int]),
        }
        fn main() -> int {
            return 0
        }
        "#,
        "E0601",
    );
}

#[test]
fn test_v08_lifo_defer_errdefer_and_linear_owned_buf_safety() {
    let src = r#"
        fn step_div(a: int, b: int) -> Result[int, int] {
            if b <= 0 {
                return Err(55)
            }
            return Ok(a / b)
        }

        fn run_tx(a: int, b: int, passthrough_dyn: bool) -> Result[int, int] {
            let mut log = [0]
            let buf = alloc_buf(16)
            defer {
                free_buf(buf)
                log[0] = log[0] * 10 + 1
            }
            defer {
                log[0] = log[0] * 10 + 2
            }
            errdefer {
                log[0] = log[0] * 10 + 9
            }
            if passthrough_dyn {
                let dyn_r = step_div(a, b)
                return dyn_r
            }
            let q = step_div(a, b)?
            return Ok(q + log[0])
        }

        fn trace_scope_order(fail_mid: bool) -> int {
            let mut order = 0
            {
                defer { order = order * 10 + 4 }
                defer { order = order * 10 + 3 }
                order = 1
                if fail_mid {
                    order = 2
                }
            }
            return order
        }

        fn main() -> int {
            let a = trace_scope_order(false)
            let b = trace_scope_order(true)
            let ok1 = run_tx(100, 5, false).unwrap_or(-1)
            let er1 = match run_tx(100, 0, false) {
                Ok(_) => 0,
                Err(e) => e,
            }
            let ok2 = run_tx(80, 4, true).unwrap_or(-1)
            let er2 = match run_tx(80, 0, true) {
                Ok(_) => 0,
                Err(e) => e,
            }
            println(a)
            println(b)
            println(ok1 * 100 + er1)
            println(ok2 * 100 + er2)
            return 0
        }
    "#;

    for (idx, tier) in [golda::ast::OptTier::O0, golda::ast::OptTier::O3]
        .into_iter()
        .enumerate()
    {
        let art = golda::compile_source_with_options(
            src,
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            tier,
            None,
        )
        .expect("defer/errdefer compile");
        let bin_path = format!("/tmp/golda_v08_defer_{}_{idx}", std::process::id());
        std::fs::write(&bin_path, &art.bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin_path).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin_path, p).unwrap();
        }
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "134\n234\n2055\n2055\n"
        );
    }

    // Negative E0603: `return` inside `defer` is forbidden
    expect_compile_err(
        r#"
        fn main() -> int {
            defer { return 1 }
            return 0
        }
        "#,
        "E0603",
    );

    // Negative E0202: unfreed linear `OwnedBuf` on `?` early-return when NOT freed in `defer`!
    expect_compile_err(
        r#"
        fn may_fail(x: int) -> Option[int] {
            if x < 0 { return None }
            return Some(x)
        }
        fn leak_on_q(x: int) -> Option[int] {
            let b = alloc_buf(8)
            let v = may_fail(x)?
            free_buf(b)
            return Some(v)
        }
        fn main() -> int {
            let _ = leak_on_q(-1)
            return 0
        }
        "#,
        "E0202",
    );
}

#[test]
fn test_v08_builtin_golda_test_runner_filtering_and_showcase_14() {
    let showcase_path = Path::new("examples/14_v08_generics_adts_defer_tests.gld");

    // 1. Run `examples/14_v08_generics_adts_defer_tests.gld` as regular binary across `-O0`..`-O3 -native`
    for (idx, (tier, cpu)) in [
        (golda::ast::OptTier::O0, CpuFeatures::baseline()),
        (golda::ast::OptTier::O2, CpuFeatures::baseline()),
        (golda::ast::OptTier::O3, CpuFeatures::native()),
    ]
    .into_iter()
    .enumerate()
    {
        let bin_path = format!("/tmp/golda_v08_ex14_run_{}_{idx}", std::process::id());
        golda::compile_file_to_path_with_options(
            showcase_path,
            Path::new(&bin_path),
            TargetOs::LinuxX86_64,
            cpu,
            tier,
            None,
        )
        .expect("compile showcase 14");
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("ALL Golda v0.8.0 checks PASSED!"), "{stdout}");
    }

    // 2. Run `compile_tests_file_to_path` unfiltered (`4 passed; 0 failed`) & filtered (`1 passed; 0 failed`)
    let all_test_bin = format!("/tmp/golda_v08_ex14_tests_all_{}", std::process::id());
    golda::compile_tests_file_to_path(
        showcase_path,
        Path::new(&all_test_bin),
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("compile all tests in showcase 14");
    let out_all = exec_bin_retry_etxtbsy(&all_test_bin);
    let _ = std::fs::remove_file(&all_test_bin);
    assert_eq!(out_all.status.code(), Some(0));
    let stdout_all = String::from_utf8_lossy(&out_all.stdout);
    assert!(
        stdout_all.contains("running 4 tests") && stdout_all.contains("4 passed; 0 failed"),
        "{stdout_all}"
    );

    let filt_test_bin = format!("/tmp/golda_v08_ex14_tests_filt_{}", std::process::id());
    golda::compile_tests_file_to_path(
        showcase_path,
        Path::new(&filt_test_bin),
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        Some("LIFO defer"),
    )
    .expect("compile filtered tests in showcase 14");
    let out_filt = exec_bin_retry_etxtbsy(&filt_test_bin);
    let _ = std::fs::remove_file(&filt_test_bin);
    assert_eq!(out_filt.status.code(), Some(0));
    let stdout_filt = String::from_utf8_lossy(&out_filt.stdout);
    assert!(
        stdout_filt.contains("running 1 tests") && stdout_filt.contains("1 passed; 0 failed"),
        "{stdout_filt}"
    );

    // 3. Failing `test` block must exit with non-zero status!
    let fail_src = r#"
        test "deliberate failure" {
            assert_eq(2 + 2, 5)
        }
    "#;
    let fail_art = golda::compile_tests_source(
        fail_src,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        golda::ast::OptTier::O2,
        None,
    )
    .expect("compile failing test suite");
    let fail_bin = format!("/tmp/golda_v08_fail_test_{}", std::process::id());
    std::fs::write(&fail_bin, &fail_art.bytes).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(&fail_bin).unwrap().permissions();
        p.set_mode(0o755);
        std::fs::set_permissions(&fail_bin, p).unwrap();
    }
    let fail_out = exec_bin_retry_etxtbsy(&fail_bin);
    let _ = std::fs::remove_file(&fail_bin);
    assert_ne!(fail_out.status.code(), Some(0));
}

#[test]
fn test_v09_inherent_and_generic_impl_methods_assoc_fns_and_disasm_scalarization() {
    let src = r#"
        struct Vec2 {
            x: int,
            y: int,
        }

        impl Vec2 {
            fn origin() -> Self {
                return Vec2::{ x: 0, y: 0 }
            }

            fn new_xy(x: int, y: int) -> Self {
                return Vec2::{ x: x, y: y }
            }

            fn add(self, other: Self) -> Self {
                return Vec2::{ x: self.x + other.x, y: self.y + other.y }
            }

            fn dot(self, other: Self) -> int {
                return self.x * other.x + self.y * other.y
            }

            fn norm_sq(self) -> int {
                return self.dot(self)
            }
        }

        struct Pair[A, B] {
            first: A,
            second: B,
        }

        impl[A, B] Pair[A, B] {
            fn make(first: A, second: B) -> Pair[A, B] {
                return Pair::[A, B]::{ first: first, second: second }
            }

            fn swap(self) -> Pair[B, A] {
                return Pair::[B, A]::{ first: self.second, second: self.first }
            }
        }

        impl[T] Pair[T, T] {
            fn sum_if_same(self, scale: int) -> T {
                if scale > 0 {
                    return self.second
                }
                return self.first
            }
        }

        fn main() -> int {
            let o = Vec2::origin()
            let a = Vec2::new_xy(3, 4).add(o)
            let b = Vec2::new_xy(5, 12)
            let d = a.dot(b)
            let n = a.norm_sq()
            let p = Pair::[int, str]::make(11, "golda").swap()
            let same = Pair::[int, int]::make(10, 20).sum_if_same(1)
            println(d + n + p.second + p.first.len() + same)
            return 0
        }
    "#;

    // Cross-target verification across all 4 targets
    for target in [
        TargetOs::LinuxX86_64,
        TargetOs::WindowsX86_64,
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
    ] {
        if matches!(target, TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64) {
            // These programs previously only checked ELF headers; partial backends
            // silently substituted zero for unsupported operations. Require rejection.
            let d = golda::compile_source_with_options(src,target,CpuFeatures::baseline(),golda::ast::OptTier::O3,None).err().expect("partial backend must reject unsupported program");
            assert_eq!(d.code,"E0902");
            continue;
        }
        let art = golda::compile_source_with_options(
            src,
            target,
            CpuFeatures::baseline(),
            golda::ast::OptTier::O3,
            None,
        )
        .unwrap_or_else(|e| panic!("v0.9 impl cross-target {target:?} failed: {}", e.title));
        assert!(!art.bytes.is_empty());
    }

    // `-O0`..`-O3` native execution parity (`63 + 25 + 11 + 5 + 20 = 124`)
    for (idx, tier) in [
        golda::ast::OptTier::O0,
        golda::ast::OptTier::O1,
        golda::ast::OptTier::O2,
        golda::ast::OptTier::O3,
    ]
    .into_iter()
    .enumerate()
    {
        let art = golda::compile_source_with_options(
            src,
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            tier,
            None,
        )
        .expect("v0.9 impl tier compile");
        let bin_path = format!("/tmp/golda_v09_impl_{}_{idx}", std::process::id());
        std::fs::write(&bin_path, &art.bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin_path).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin_path, p).unwrap();
        }
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "124\n");
    }

    // Repeated-parameter specialization check: `Pair[int, str]` must NOT match `impl[T] Pair[T, T]`!
    expect_compile_err(
        r#"
        struct Pair[A, B] { first: A, second: B }
        impl[T] Pair[T, T] {
            fn pick(self) -> T { return self.first }
        }
        fn main() -> int {
            let p = Pair::[int, str]::{ first: 1, second: "no" }
            let _ = p.pick()
            return 0
        }
        "#,
        "E0012",
    );

    // Zero-overhead inlining + SROA scalarization audit on `SpanView`:
    // Both `SpanView::make` (`Option[SpanView]`) and `SpanView::weighted` must inline completely
    // into `compute_view` at `-O3`, leaving zero `__impl__` helper symbols in `.text`!
    let disasm_src = r#"
        struct SpanView { label: str, nums: &[int] }
        impl SpanView {
            fn make(label: str, nums: &[int]) -> Option[SpanView] {
                if nums.is_empty() { return None }
                return Some(SpanView::{ label: label.trim(), nums: nums.slice(1, nums.len()) })
            }
            fn weighted(self) -> int {
                return self.label.len() * 100 + self.nums.len()
            }
        }
        fn compute_view(s: str, data: &[int]) -> int {
            let opt = SpanView::make(s, data)
            return match opt {
                Some(v) => v.weighted(),
                None => -1,
            }
        }
        fn main() -> int {
            let arr = [10, 20, 30, 40]
            return compute_view("  ok  ", &arr)
        }
    "#;
    let tmp_gld = format!("/tmp/golda_v09_disasm_{}.gld", std::process::id());
    std::fs::write(&tmp_gld, disasm_src).unwrap();
    let disasm = golda::disassemble_file(
        Path::new(&tmp_gld),
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("disassemble SpanView");
    let _ = std::fs::remove_file(&tmp_gld);
    assert!(
        disasm.contains("compute_view") && !disasm.contains("__impl__"),
        "expected `SpanView::make` and `SpanView::weighted` to inline and prune completely:\n{disasm}"
    );
}

#[test]
fn test_v09_zero_vtable_traits_default_methods_prelude_eq_ord_hash_default_and_bounds() {
    let src = r#"
        trait Score {
            fn base_score(self) -> int

            fn bonus_score(self) -> int {
                return self.base_score() * 3 + 1
            }
        }

        struct Item {
            weight: int,
            priority: int,
        }

        impl Default for Item {
            fn default() -> Self {
                return Item::{ weight: 1, priority: 2 }
            }
        }

        impl Eq for Item {
            fn eq(self, other: Self) -> bool {
                return self.weight == other.weight and self.priority == other.priority
            }
        }

        impl Ord for Item {
            fn cmp(self, other: Self) -> int {
                let a = self.weight * 10 + self.priority
                let b = other.weight * 10 + other.priority
                return a.cmp(b)
            }
        }

        impl Hash for Item {
            fn hash(self) -> int {
                return self.weight.hash() ^ self.priority.hash()
            }
        }

        impl Score for Item {
            fn base_score(self) -> int {
                return self.weight + self.priority
            }
        }

        impl Score for int {
            fn base_score(self) -> int {
                return self
            }

            fn bonus_score(self) -> int {
                return self * 10
            }
        }

        fn max_or_default[T: Ord + Default](opt: Option[T], floor: T) -> T {
            let v = match opt {
                Some(x) => x,
                None => T::default(),
            }
            if v.lt(floor) {
                return floor
            }
            return v
        }

        fn sum_bonuses[A: Score, B: Score](a: A, b: B) -> int {
            return a.bonus_score() + b.bonus_score()
        }

        fn main() -> int {
            let it_def = max_or_default(Option::[Item]::None, Item::{ weight: 2, priority: 5 })
            let it_some = max_or_default(Some(Item::{ weight: 4, priority: 1 }), Item::default())
            let sb = sum_bonuses(it_def, 6)
            let prim_checks = if int::default() == 0
                and str::default().is_empty()
                and not bool::default()
                and "alpha".lt("beta")
                and (10).ne(20)
                and it_some.gt(it_def)
                and it_def.hash() != 0
            {
                1000
            } else {
                0
            }
            println(sb + prim_checks)
            return 0
        }
    "#;

    // `it_def` = (2, 5) -> base=7 -> bonus = 22; `6.bonus_score()` = 60 -> `sb = 82` + `1000` = `1082`
    for (idx, tier) in [
        golda::ast::OptTier::O0,
        golda::ast::OptTier::O1,
        golda::ast::OptTier::O2,
        golda::ast::OptTier::O3,
    ]
    .into_iter()
    .enumerate()
    {
        let art = golda::compile_source_with_options(
            src,
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            tier,
            None,
        )
        .expect("v0.9 traits tier compile");
        let bin_path = format!("/tmp/golda_v09_traits_{}_{idx}", std::process::id());
        std::fs::write(&bin_path, &art.bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin_path).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin_path, p).unwrap();
        }
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "1082\n");
    }

    // Negative E0701: implementing an unknown trait
    expect_compile_err(
        r#"
        struct Boxed { v: int }
        impl NonExistentTrait for Boxed {
        }
        fn main() -> int { return 0 }
        "#,
        "E0701",
    );

    // Negative E0702: missing required method in `impl Trait for Type`
    expect_compile_err(
        r#"
        trait Renderable {
            fn render_code(self) -> int
        }
        struct Boxed { v: int }
        impl Renderable for Boxed {
        }
        fn main() -> int { return 0 }
        "#,
        "E0702",
    );

    // Negative E0702: wrong method return type in `impl Trait for Type`
    expect_compile_err(
        r#"
        trait Renderable {
            fn render_code(self) -> int
        }
        struct Boxed { v: int }
        impl Renderable for Boxed {
            fn render_code(self) -> bool {
                return true
            }
        }
        fn main() -> int { return 0 }
        "#,
        "E0702",
    );

    // Negative E0703: calling `[T: Ord]` generic function with a struct that does NOT implement `Ord`
    expect_compile_err(
        r#"
        struct Unordered { x: int }
        fn pick_min[T: Ord](a: T, b: T) -> T {
            if a.lt(b) { return a }
            return b
        }
        fn main() -> int {
            let u1 = Unordered::{ x: 1 }
            let u2 = Unordered::{ x: 2 }
            let _ = pick_min(u1, u2)
            return 0
        }
        "#,
        "E0703",
    );
}

#[test]
fn test_v09_zero_copy_str_and_slice_in_structs_option_result_and_adts() {
    let src = r#"
        struct KvPair {
            k: str,
            v: str,
        }

        enum FrameView {
            Ping,
            Header(KvPair),
            Samples(&[int]),
        }

        fn parse_kv(raw: str) -> Result[KvPair, str] {
            let s = raw.trim()
            let eq = s.find("=")
            if eq <= 0 {
                return Err("bad_kv")
            }
            let k = s.slice(0, eq).trim()
            let v = s.slice(eq + 1, s.len()).trim()
            if not k.starts_with("cfg_") or not v.ends_with("ms") {
                return Err("bad_affix")
            }
            return Ok(KvPair::{ k: k, v: v })
        }

        fn extract_timeout_ms(raw: str) -> Result[int, str] {
            let kv = parse_kv(raw)?
            let digits = kv.v.slice(0, kv.v.len() - 2)
            return Ok(digits.parse_int())
        }

        fn eval_frame(f: FrameView) -> int {
            return match f {
                Ping => 7,
                Header(kv) => kv.k.len() * 10 + kv.v.len(),
                Samples(xs) => xs.slice(1, xs.len() - 1).sum(),
            }
        }

        fn middle_window(xs: &[int]) -> Option[&[int]] {
            if xs.len() < 3 {
                return None
            }
            return Some(xs.slice(1, xs.len() - 1))
        }

        fn main() -> int {
            let ok_ms = extract_timeout_ms("  cfg_timeout = 250ms  ").unwrap_or(-1)
            let err_tag = match extract_timeout_ms("invalid_line") {
                Ok(_) => "none",
                Err(e) => e,
            }
            let opt_s1: Option[str] = Some("alpha_beta")
            let opt_s2: Option[str] = None
            let s_score = opt_s1.unwrap_or("x").len() + opt_s2.unwrap_or("fallback").len()

            let nums = [100, 15, 25, 35, 200]
            let empty_fb = [9, 9]
            let win = middle_window(&nums).unwrap_or(&empty_fb)
            let win_none = middle_window(&empty_fb).unwrap_or(&empty_fb)

            let kv_ok = parse_kv("cfg_mode = 40ms").unwrap_or(KvPair::{ k: "", v: "" })
            let f_sum = eval_frame(FrameView::Ping)
                + eval_frame(FrameView::Header(kv_ok))
                + eval_frame(FrameView::Samples(&nums))

            println(ok_ms + err_tag.len() + s_score + win.sum() + win_none.sum() + f_sum)
            return 0
        }
    "#;

    // `ok_ms` = 250, `err_tag.len()` = 6, `s_score` = 10 + 8 = 18, `win.sum()` = 75,
    // `win_none.sum()` = 18, `f_sum` = 7 + (8*10 + 4) + 75 = 166 -> total = `533`!
    for (idx, tier) in [
        golda::ast::OptTier::O0,
        golda::ast::OptTier::O1,
        golda::ast::OptTier::O2,
        golda::ast::OptTier::O3,
    ]
    .into_iter()
    .enumerate()
    {
        let art = golda::compile_source_with_options(
            src,
            TargetOs::LinuxX86_64,
            CpuFeatures::native(),
            tier,
            None,
        )
        .expect("v0.9 zero-copy ADTs tier compile");
        let bin_path = format!("/tmp/golda_v09_zc_{}_{idx}", std::process::id());
        std::fs::write(&bin_path, &art.bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&bin_path).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&bin_path, p).unwrap();
        }
        let out = exec_bin_retry_etxtbsy(&bin_path);
        let _ = std::fs::remove_file(&bin_path);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "533\n");
    }
}

#[test]
fn test_v09_escape_safety_e0704_and_showcase_15_test_runner() {
    // 1. Direct return of stack-local array slice (`&local`) -> E0704
    expect_compile_err(
        r#"
        fn bad_direct() -> &[int] {
            let local = [1, 2, 3, 4]
            return &local
        }
        fn main() -> int { return 0 }
        "#,
        "E0704",
    );

    // 2. Returning stack-local slice wrapped inside `Option[&[int]]` (`Some(s.slice(...))`) -> E0704
    expect_compile_err(
        r#"
        fn bad_opt() -> Option[&[int]] {
            let local = [10, 20, 30]
            let sub = (&local).slice(0, 2)
            return Some(sub)
        }
        fn main() -> int { return 0 }
        "#,
        "E0704",
    );

    // 3. Transitive escape via helper function returning a struct containing `&[int]` -> E0704
    expect_compile_err(
        r#"
        struct SliceBox { data: &[int] }
        fn wrap_box(s: &[int]) -> SliceBox {
            return SliceBox::{ data: s }
        }
        fn bad_transitive() -> SliceBox {
            let local = [7, 8, 9]
            let boxed = wrap_box(&local)
            return boxed
        }
        fn main() -> int { return 0 }
        "#,
        "E0704",
    );

    // 4. Early-return `?` propagation of `Err(&local)` -> E0704
    expect_compile_err(
        r#"
        fn make_err(s: &[int]) -> Result[int, &[int]] {
            return Err(s)
        }
        fn bad_question() -> Result[int, &[int]] {
            let local = [4, 5, 6]
            let v = make_err(&local)?
            return Ok(v)
        }
        fn main() -> int { return 0 }
        "#,
        "E0704",
    );

    // 5. Mutable slice `&mut [int]` inside a `struct` remains forbidden (`E0601`)
    expect_compile_err(
        r#"
        struct BadMutHolder {
            buf: &mut [int],
        }
        fn main() -> int { return 0 }
        "#,
        "E0601",
    );

    // 6. Flagship `examples/15_v09_traits_impls_and_zerocopy_adts.gld` across `-O0`..`-O3` + `golda test`!
    let showcase_path = Path::new("examples/15_v09_traits_impls_and_zerocopy_adts.gld");
    for (idx, (tier, cpu)) in [
        (golda::ast::OptTier::O0, CpuFeatures::baseline()),
        (golda::ast::OptTier::O1, CpuFeatures::baseline()),
        (golda::ast::OptTier::O2, CpuFeatures::baseline()),
        (golda::ast::OptTier::O3, CpuFeatures::native()),
    ]
    .into_iter()
    .enumerate()
    {
        let bin = format!("/tmp/golda_v09_ex15_{}_{idx}", std::process::id());
        golda::compile_file_to_path_with_options(
            showcase_path,
            Path::new(&bin),
            TargetOs::LinuxX86_64,
            cpu,
            tier,
            None,
        )
        .expect("compile showcase 15");
        let out = exec_bin_retry_etxtbsy(&bin);
        let _ = std::fs::remove_file(&bin);
        assert_eq!(out.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("ALL Golda v0.9.0 checks PASSED!"), "{stdout}");
    }

    let test_bin = format!("/tmp/golda_v09_ex15_tests_{}", std::process::id());
    golda::compile_tests_file_to_path(
        showcase_path,
        Path::new(&test_bin),
        TargetOs::LinuxX86_64,
        CpuFeatures::native(),
        golda::ast::OptTier::O3,
        None,
    )
    .expect("compile showcase 15 test suite");
    let out_tests = exec_bin_retry_etxtbsy(&test_bin);
    let _ = std::fs::remove_file(&test_bin);
    assert_eq!(out_tests.status.code(), Some(0));
    let stdout_tests = String::from_utf8_lossy(&out_tests.stdout);
    assert!(
        stdout_tests.contains("running 4 tests") && stdout_tests.contains("4 passed; 0 failed"),
        "{stdout_tests}"
    );
}





#[test]
fn test_v10_all_five_pillars() {
    let src = include_str!("../examples/16_v10_super_comptime_and_selfhost_kit.gld");
    let (code, out) = compile_and_run_linux(src, "v10_pillars");
    assert_eq!(code, 0, "{out}");
    assert_eq!(out, "Golda v1.0.0: kind=42, small=-7, capacity=128\ndouble=42, token bytes=16\n");
}

#[test]
fn test_v10_diagnostics() {
    for src in [
        "@fn align_up(x) => x\nfn main() -> int { return 0 }",
        "@fn UnsignedInt(x) => x\nfn main() -> int { return 0 }",
    ] { expect_compile_err(src, "E0801"); }
    for src in [
        "@derive(NoSuchTrait)\nstruct S { x: int }\nfn main() -> int { return 0 }",
        "@derive(Eq)\nfn main() -> int { return 0 }",
        "@derive(Eq)",
    ] { expect_compile_err(src, "E0802"); }
    expect_compile_err("fn main() -> int { @println_fmt(\"bad {\")\nreturn 0 }", "E0803");
    expect_compile_err("fn main() -> int { let x = @regex_match(\"[bad\", \"x\")\nreturn 0 }", "E0804");
    for ty in ["@UnsignedInt(0)", "@SignedInt(65)", "@ElemType(int)", "@IntFitting(9, 2)", "@FieldType(int, \"x\")"] {
        expect_compile_err(&format!("fn main() -> int {{ let x: {ty} = 0\n return 0 }}"), "E0805");
    }
    let src = "@fn checked(n: int) -> int { @comptime_assert(n > 0)\nreturn n }\nfn main() -> int { return @checked(-1) }";
    let d = compile_source(src, TargetOs::LinuxX86_64).err().expect("must fail");
    assert_eq!(d.span.start as usize, src.rfind("@checked").unwrap());
    assert!(d.title.contains("assert"));
}

#[test]
fn test_v10_types_templates_and_runtime() {
    let src = r#"
@fn Width(n) => @UnsignedInt(n)
@fn twice(x: int) -> int { return @wrap_mul(x, 2) }
@fn add_to(x, n) { x = @wrap_add(x, n) }
struct S { x: u16, data: str }
pure fn answer() -> int { return 42 }
fn main() -> int {
    let x: @Width(8) = 255
    let a: @SelectType(true, u8, i64) = 7
    let b: @ElemType([u16; 4]) = 1234
    let c: @FieldType(S, "x") = 65535
    let d: @TypeOf(x) = 1
    let e: @SignedInt(7) = -64
    let arr = [1, 2, 3]
    let n: @TypeOf(@black_box(21)) = @black_box(21)
    assert(@twice(n) == 42)
    let mut acc = 2
    @add_to(acc, 5)
    assert(acc == 7)
    let s = new S { x: c, data: "hello" }
    assert(str_eq(@field_get(s, 1), "hello"))
    assert(@field_get(s, 0) == 65535)
    assert(x == 255 and a == 7 and b == 1234 and c == 65535 and d == 1 and e == -64)
    return 0
}
"#;
    let (c,o) = compile_and_run_linux(src, "v10_types");
    assert_eq!(c,0,"{o}");
}

#[test]
fn test_v10_selfhost_intrinsic_kit() {
    let src = r#"
fn identity(x: int) -> int { return @black_box(x) }
fn main() -> int {
    assert(@ascii_class(65) == 21)
    assert(@char_code("🦀") == 129408)
    assert(@utf8_seq_len(193) == 0)
    assert(@comptime_split_count("a::b::", "::") == 3)
    assert(str_eq(@comptime_split_at("a::b::", "::", 2), ""))
    assert(@comptime_starts_with("golda", "go"))
    assert(@comptime_ends_with("golda", "da"))
    assert(@comptime_find("λgolda", "g") == 2)
    assert(@bitset_clear(@bitset_set(0, 63), 63) == 0)
    assert(@bitset_has(@bitset_set(0, -1), 63))
    assert(@bitset_next(0) == -1)
    assert(@align_down(127, 64) == 64)
    assert(@align_up(65, 64) == 128)
    assert(@is_power_of_two(64) and not @is_power_of_two(0))
    assert(@mul_hi64(0x8000000000000000, 2) == -1)
    assert(@umul_hi64(-1, -1) == -2)
    assert(@magic_div_mul(7) != 0)
    assert(@magic_div_shift(7) >= 0)
    assert(not @magic_div_add(7))
    assert(@zigzag_encode(-1) == 1)
    assert(@zigzag_decode(-1) == 0x8000000000000000)
    assert(@uleb128_len(-1) == 10 and @uleb128_len(0) == 1)
    assert(@x86_rex(1, 1, 0, 1) == 77)
    assert(@x86_modrm(3, 1, 2) == 202)
    assert(@x86_sib(2, 1, 4) == 140)
    assert(@x86_rel32(10, 20) == -10)
    assert(@arm64_add_imm(1, 0, 1, 12) == 2432708640)
    assert(@rv64_itype(5, 0, 0, 1, 19) == 5243027)
    assert(@pack_u16_le(18, 52) == 13330)
    assert(@pack_u32_le(1, 2, 3, 4) == 67305985)
    assert(@pack_u64_le(1, 2) == 8589934593)
    assert(@hash_combine(1, 2) != @hash_combine(2, 1))
    let v = identity(65)
    assert(@align_up(v, 64) == 128)
    assert(@ascii_class(identity(65)) == 21)
    assert(@mul_hi64(identity(-1), 2) == -1)
    assert(@umul_hi64(identity(-1), identity(-1)) == -2)
    assert(@uleb128_len(identity(-1)) == 10)
    assert(@zigzag_decode(@zigzag_encode(identity(-65))) == -65)
    assert(@pack_u32_le(identity(1), 2, 3, 4) == 67305985)
    return 0
}
"#;
    let (c,o) = compile_and_run_linux(src, "v10_kit");
    assert_eq!(c,0,"{o}");
}

#[test]
fn test_v10_derive_payloads_and_generics() {
    let src = r#"
@derive(Eq, Ord, Hash, Default, Debug, Binary)
struct Pair { x: int, s: str }
@derive(Eq, Hash, Default, Debug, Binary)
enum Event { Empty, Number(int), Text(str) }
@derive(Eq, Hash)
struct Boxed[T] { value: T }
fn main() -> int {
    let a = new Pair { x: 1, s: "hi" }
    let b = new Pair { x: 1, s: "hi" }
    assert(a.eq(b))
    assert(a.cmp(b) == 0)
    assert(a.hash() == b.hash())
    let n = Event::Number(7)
    assert(n.eq(Event::Number(7)))
    assert(not n.eq(Event::Number(8)))
    assert(Event::Text("hi").eq(Event::Text("hi")))
    assert(@variant_tag(n) == 1)
    assert(@variant_arity(Event, "Text") == 1)
    let bx = new Boxed[int] { value: 42 }
    assert(bx.eq(bx))
    return 0
}
"#;
    let (c,o) = compile_and_run_linux(src, "v10_derives");
    assert_eq!(c,0,"{o}");
}

#[test]
fn test_v10_regex_and_perfect_hash_runtime() {
    let src = r#"
fn scan(p: str) -> int { return @perfect_hash(p, "a", "b", "fn", "return", "while") }
fn rx(p: str) -> bool { return @regex_match("^(ab|a)+b$", p) }
fn find(p: str) -> int { return @regex_find("[0-9]+", p) }
fn main() -> int {
    assert(scan("a") == 0 and scan("b") == 1 and scan("fn") == 2 and scan("return") == 3 and scan("while") == 4)
    assert(scan("zzz") == -1)
    assert(rx("aab"))
    assert(rx("abab"))
    assert(not rx("abac"))
    assert(find("abc123z") == 3)
    assert(@regex_match("^(ab|a)+b$", "abab"))
    assert(@regex_find("[0-9]+", "abc123z") == 3)
    return 0
}
"#;
    let (c,o) = compile_and_run_linux(src, "v10_dsl");
    assert_eq!(c,0,"{o}");
}

#[test]
fn test_v10_targets_and_optimization_tiers() {
    use golda::ast::OptTier;
    let src = include_str!("../examples/16_v10_super_comptime_and_selfhost_kit.gld");
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            if matches!(target, TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64) {
                let d = golda::compile_source_with_options(src,target,CpuFeatures::baseline(),tier,None).err().expect("unsupported advanced program");
                assert_eq!(d.code,"E0902");
                continue;
            }
            let art = golda::compile_source_with_options(src, target, CpuFeatures::baseline(), tier, None)
                .unwrap_or_else(|d| panic!("{target:?}/{tier:?}: {} {}", d.code, d.title));
            assert!(!art.bytes.is_empty());
            #[cfg(unix)]
            if target == TargetOs::LinuxX86_64 {
                #[cfg(unix)]
                use std::os::unix::fs::PermissionsExt;
                let path = format!("/tmp/golda_v10_matrix_{}_{tier:?}", std::process::id());
                std::fs::write(&path, &art.bytes).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
                let out = exec_bin_retry_etxtbsy(&path);
                std::fs::remove_file(&path).unwrap();
                assert_eq!(out.status.code(), Some(0), "{tier:?}: {}", String::from_utf8_lossy(&out.stdout));
            }
        }
    }
}

#[test]
fn test_v10_binary_encoder_and_embedding() {
    let src = r#"
@derive(Binary)
struct Record { flag: bool, code: u16, text: str }
@derive(Binary)
enum E { Empty, Number(int), Text(str) }
fn main() -> int {
    let r = new Record { flag: true, code: 0x1234, text: "hi" }
    assert(@implements(Record, Binary))
    assert(r.binary_len() == 13)
    let mut buf: [u8; 32] = [0; 32]
    assert(r.write_binary(&mut buf) == 13)
    assert(buf[0] == 1 and buf[1] == 52 and buf[2] == 18)
    assert(buf[3] == 2 and buf[11] == 104 and buf[12] == 105)
    let mut small: [u8; 1] = [99]
    assert(r.write_binary(&mut small) == -1)
    assert(small[0] == 99)
    let e = E::Number(0x1234)
    assert(e.binary_len() == 16)
    assert(e.write_binary(&mut buf) == 16)
    assert(buf[0] == 1 and buf[8] == 52 and buf[9] == 18)
    return 0
}
"#;
    let (c,o) = compile_and_run_linux(src,"v10_binary");
    assert_eq!(c,0,"{o}");
    let p = format!("/tmp/golda_embed_{}.dat", std::process::id());
    std::fs::write(&p,[0u8, 255, 65, 128]).unwrap();
    let src = format!("fn main() -> int {{ let data = @embed_bytes(\"{p}\")\n assert(@array_len(data) == 4)\n assert(data[0] == 0 and data[1] == 255 and data[3] == 128)\n return 0 }}");
    let (c,o) = compile_and_run_linux(&src,"v10_embed");
    std::fs::remove_file(&p).unwrap();
    assert_eq!(c,0,"{o}");
}

#[test]
fn test_v10_lazy_diagnostics_computed_generic_types_and_recursion_guard() {
    let src = r#"
@fn checked(n: int) -> int {
    if n < 0 { @compile_error("negative size") }
    return n
}
fn width[const N: int](x: @UnsignedInt(N)) -> @UnsignedInt(N) { return x }
fn main() -> int {
    let v: u8 = 12
    assert(width::[8](v) == 12)
    assert(@checked(3) == 3)
    return 0
}
"#;
    let (c,o) = compile_and_run_linux(src,"v10_lazy");
    assert_eq!(c,0,"{o}");
    expect_compile_err("@fn recurse(x) => @recurse(x)\nfn main() -> int { return @recurse(1) }", "E0801");
    let src = "@fn checked(n: int) -> int { if n < 0 { @compile_error(\"negative\") }\nreturn n }\nfn main() -> int { return @checked(-1) }";
    let d = compile_source(src, TargetOs::LinuxX86_64).err().expect("must fail");
    assert_eq!(d.span.start as usize, src.rfind("@checked").unwrap());
    assert!(d.title.contains("negative"));
}

#[test]
fn test_v10_ordered_payloads_and_nullable_regex() {
    let src = r#"
@derive(Eq, Ord, Default)
enum Packet { Data(int, str), Empty }
fn nullable(s: str) -> bool { return @regex_match("^(a?)+$", s) }
fn ambiguous(s: str) -> bool { return @regex_match("^(a|aa)*b$", s) }
fn main() -> int {
    assert(Packet::Data(1, "z").cmp(Packet::Data(2, "a")) < 0)
    assert(Packet::Data(1, "a").cmp(Packet::Data(1, "z")) < 0)
    assert(Packet::default().eq(Packet::Data(0, "")))
    assert(@regex_match("^(a?)+$", ""))
    assert(nullable(""))
    assert(nullable("aaaa"))
    assert(not nullable("aaab"))
    assert(ambiguous("aaaaaaaaaaaaaaaaaaaaab"))
    assert(not ambiguous("aaaaaaaaaaaaaaaaaaaaac"))
    return 0
}
"#;
    let (c,o) = compile_and_run_linux(src, "v10_nullable");
    assert_eq!(c,0,"{o}");
}

#[test]
fn test_v10_generic_enum_derives() {
    let src = r#"
@derive(Eq, Ord, Hash, Default, Debug, Binary)
enum Message[T] { Value(T), Empty }
@derive(Binary)
struct Wrapper[T] { data: T }
fn main() -> int {
    let a = Message::[int]::Value(1)
    let b = Message::[int]::Value(2)
    assert(not a.eq(b))
    assert(a.cmp(b) < 0)
    assert(a.hash() != b.hash())
    assert(a.binary_len() == 16)
    let w = new Wrapper[u16] { data: 42 }
    assert(w.binary_len() == 2)
    let mut buf: [u8; 16] = [0; 16]
    assert(w.write_binary(&mut buf) == 2)
    assert(buf[0] == 42)
    return 0
}
"#;
    let (c,o) = compile_and_run_linux(src,"v10_generic_enum");
    assert_eq!(c,0,"{o}");
}

#[test]
fn test_v10_mulhi_codegen_and_introspection() {
    use golda::ast::OptTier;
    let src = r#"
struct S { x: int, y: int }
pure fn signed_hi(a: int, b: int) -> int { return @mul_hi64(a, b) }
pure fn unsigned_hi(a: int, b: int) -> int { return @umul_hi64(a, b) }
fn allocates() -> int { let b = alloc_buf(8)
free_buf(b)
return 1 }
fn transitively_allocates() -> int { return allocates() }
fn branch(x: int) -> int { if x > 0 { return 1 }
return 0 }
fn aggregate(s: S) -> int { return s.x }
fn main() -> int {
    assert(@fn_arity(aggregate) == 1)
    assert(not @is_zero_alloc(allocates))
    assert(not @is_zero_alloc(transitively_allocates))
    assert(not @is_leaf_fn(transitively_allocates))
    assert(not @is_branchless(branch))
    assert(@call_depth(transitively_allocates) >= 1)
    assert(signed_hi(@black_box(-1), @black_box(2)) == -1)
    assert(unsigned_hi(@black_box(-1), @black_box(-1)) == -2)
    return 0
}
"#;
    let (c,o) = compile_and_run_linux(src,"v10_mulhi");
    assert_eq!(c,0,"{o}");
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        // Both helpers must be reachable: ordinary unused functions are lazy.
        let scalar_src = "pure fn signed_hi(a: int, b: int) -> int { return @mul_hi64(a,b) }\npure fn unsigned_hi(a: int,b: int) -> int { return @umul_hi64(a,b) }\nfn main() -> int { return signed_hi(-1,2) + unsigned_hi(-1,-1) }";
        let art = golda::compile_source_with_options(scalar_src,target,CpuFeatures::baseline(),OptTier::O0,None).unwrap();
        let (signed,unsigned) = match target {
            TargetOs::LinuxX86_64 | TargetOs::WindowsX86_64 | TargetOs::BareMetalX86_64 => (vec![0x49,0xf7,0xea],vec![0x49,0xf7,0xe2]),
            TargetOs::LinuxAarch64 => (0x9b407c20u32.to_le_bytes().to_vec(),0x9bc07c20u32.to_le_bytes().to_vec()),
            TargetOs::LinuxRiscv64 => (0x02b51533u32.to_le_bytes().to_vec(),0x02b53533u32.to_le_bytes().to_vec()),
        };
        assert!(art.bytes.windows(signed.len()).any(|w| w == signed),"signed high multiply: {target:?}");
        assert!(art.bytes.windows(unsigned.len()).any(|w| w == unsigned),"unsigned high multiply: {target:?}");
    }
}

#[test]
fn test_v10_reflection_preserves_slice_escape_safety() {
    expect_compile_err(r#"
struct View { data: &[int] }
fn escapes() -> &[int] {
    let data = [1, 2, 3]
    let v = new View { data: &data }
    return @field_get(v, "data")
}
fn main() -> int { return 0 }
"#, "E0704");
    expect_compile_err("fn main() -> int { let s = @fmt(\"{1 2}\")\nreturn 0 }", "E0803");
    let mut names = std::collections::HashSet::new();
    for (n,_) in golda::std_catalog::ALL_COMPTIME_INTRINSICS { assert!(names.insert(n)); }
    assert_eq!(names.len(),180);
}

#[test]
fn test_density_superoptimizer_canonical_forms_and_sharing() {
    // Density superoptimization: exhaustive canonical-form search over
    // loop-free straight-line pure-integer-arithmetic blocks. It must
    // rewrite `x*2` to the cheaper canonical form `x<<1`.
    let src = r#"
        fn main() -> int {
            let x = black_box(7)
            let a = x * 2
            let b = x * 2
            let c = x * 2
            println(a + b + c)
            return 0
        }
    "#;
    let artifact = compile_source(src, TargetOs::LinuxX86_64).expect("density source compiles");
    // The density pass should fire on the straight-line arithmetic block.
    assert!(
        artifact.program.report.density_superoptimized_blocks >= 1,
        "expected at least one density-superoptimized block, report: {:?}",
        artifact.program.report
    );
    assert!(artifact.program.report.density_instructions_saved >= 1);

    let (code, out) = compile_and_run_linux(src, "density_exec");
    assert_eq!(code, 0);
    // x=7: a=b=c=14 -> 14+14+14 = 42
    assert_eq!(out, "42\n");
}

#[test]
fn test_density_superoptimizer_sharing_equivalent_forms() {
    // `(x+y)` and `(y+x)` are structurally different but equivalent;
    // syntactic CSE misses them, the density canonicalizer shares the
    // computation across both outputs.
    let src = r#"
        fn main() -> int {
            let x = black_box(7)
            let y = black_box(3)
            let a = (x + y) * (x - y)
            let b = (y + x) * (x - y)
            let c = (x + y) * (y - x)
            let d = (y + x) * (y - x)
            if a > 0 {
                println(b)
            } else {
                println(c + d)
            }
            return 0
        }
    "#;
    let artifact = compile_source(src, TargetOs::LinuxX86_64).expect("density sharing source compiles");
    assert!(
        artifact.program.report.density_superoptimized_blocks >= 1,
        "expected density sharing to fire, report: {:?}",
        artifact.program.report
    );

    let (code, out) = compile_and_run_linux(src, "density_share_exec");
    assert_eq!(code, 0);
    // x=7, y=3: a=40>0 -> print b=40
    assert_eq!(out, "40\n");
}

// ── Phase-1 async/await regression tests ────────────────────────────────────

#[test]
fn test_async_await_basic_e2e() {
    // A minimal async pipeline: `compute` awaits an inner future and sums the
    // result; `main` awaits the outer future. Phase-1 futures resolve eagerly,
    // so `.await` is a plain load of the resolved value.
    let src = r#"
        async fn inner() -> int {
            return 41
        }
        async fn compute(n: int) -> int {
            let x = n * 2
            let y = inner().await
            return x + y
        }
        fn main() -> int {
            let f = compute(10)
            let r = f.await
            println(r)
            return 0
        }
    "#;
    let (code, out) = compile_and_run_linux(src, "async_basic");
    assert_eq!(code, 0);
    // 10*2 + 41 = 61
    assert_eq!(out, "61\n");
}

#[test]
fn test_async_await_arguments_and_multiple_awaits() {
    // Multiple awaits in one function and arguments threaded through async calls.
    let src = r#"
        async fn add(a: int, b: int) -> int {
            return a + b
        }
        async fn pipeline(n: int) -> int {
            let a = add(n, 1).await
            let b = add(a, 2).await
            let c = add(b, 3).await
            return c
        }
        fn main() -> int {
            let r = pipeline(10).await
            println(r)
            return 0
        }
    "#;
    let (code, out) = compile_and_run_linux(src, "async_multi");
    assert_eq!(code, 0);
    // 10+1=11, 11+2=13, 13+3=16
    assert_eq!(out, "16\n");
}

#[test]
fn test_async_comptime_fold_eliminates_future() {
    // `inner(20).await` with a constant argument is folded entirely at compile
    // time: no runtime future slot, no allocation. The resolved value is `41`.
    let src = r#"
        async fn inner(x: int) -> int {
            return x * 2 + 1
        }
        fn main() -> int {
            let r = inner(20).await
            println(r)
            return 0
        }
    "#;
    let artifact = compile_source(src, TargetOs::LinuxX86_64).expect("comptime-async source compiles");
    assert!(
        artifact.program.report.comptime_folds >= 1,
        "expected the async call to fold at compile time, report: {:?}",
        artifact.program.report
    );
    let (code, out) = compile_and_run_linux(src, "async_fold");
    assert_eq!(code, 0);
    assert_eq!(out, "41\n");
}

#[test]
fn test_await_forbidden_in_irq_safe_fn() {
    // E0517: `.await` may suspend and is forbidden in interrupt context.
    let rendered = expect_compile_err(
        r#"
        async fn f() -> int { return 1 }
        irq_safe fn bad() -> int {
            let x = f().await
            return x
        }
        fn main() -> int { return 0 }
        "#,
        "E0517",
    );
    assert!(rendered.contains("`.await` is forbidden in `irq_safe fn`"));
}

#[test]
fn test_await_non_future_operand_rejected() {
    // E0515: `.await` requires a linear `Future[T]` value.
    expect_compile_err(
        r#"
        fn main() -> int {
            let x = 5
            let y = x.await
            return y
        }
        "#,
        "E0515",
    );
}

#[test]
fn test_await_reuses_moved_future_rejected() {
    // E0201: `.await` consumes the linear future; awaiting the same slot twice
    // is a use-after-move.
    expect_compile_err(
        r#"
        async fn f() -> int { return 7 }
        fn main() -> int {
            let fu = f()
            let a = fu.await
            let b = fu.await
            return a + b
        }
        "#,
        "E0201",
    );
}

// ============================================================================
// Phase-2 deterministic cooperative scheduler (`std.sched`) regression tests
// ============================================================================

#[test]
fn test_sched_spawn_poll_value_roundtrip() {
    // spawn(1, 42) -> poll makes the task ready (state 2) and returns 1;
    // value then returns the stored value 42.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            let r = std.sched.poll(&f)
            let v = std.sched.value(&f)
            std.sched.free(f)
            if r != 1 { return 1 }
            if v != 42 { return 2 }
            return 0
        }
        "#,
        "sched_roundtrip",
    );
    assert_eq!(code, 0, "spawn/poll/value roundtrip must succeed");
}

#[test]
fn test_sched_poll_returns_poll_result() {
    // Returning the raw poll result exercises the poll -> int lowering path.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 99)
            let r = std.sched.poll(&f)
            std.sched.free(f)
            return r
        }
        "#,
        "sched_poll_ret",
    );
    assert_eq!(code, 1, "poll of a ready-after-1 task must return 1");
}

#[test]
fn test_sched_value_returns_stored_value() {
    // Returning the raw value result exercises the value -> int lowering path.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            let r = std.sched.poll(&f)
            let v = std.sched.value(&f)
            std.sched.free(f)
            return v
        }
        "#,
        "sched_value_ret",
    );
    assert_eq!(code, 42, "value of a ready task must return the stored value");
}

#[test]
fn test_sched_value_before_ready_is_zero() {
    // A freshly spawned task is pending (state 1); value before any poll must
    // return 0 because the value is not yet resolved.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            let v = std.sched.value(&f)
            std.sched.free(f)
            return v
        }
        "#,
        "sched_value_pending",
    );
    assert_eq!(code, 0, "value of a pending task must be 0");
}

#[test]
fn test_sched_two_tasks_independent() {
    // Two spawned tasks keep independent state; polling one does not resolve
    // the other until it is polled enough times.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 11)
            let g = std.sched.spawn(2, 22)
            let r1 = std.sched.poll(&f)
            let v1 = std.sched.value(&f)
            let r2 = std.sched.poll(&g)
            let v2 = std.sched.value(&g)
            std.sched.free(f)
            std.sched.free(g)
            if r1 != 1 { return 1 }
            if v1 != 11 { return 2 }
            if r2 != 0 { return 3 }
            if v2 != 0 { return 4 }
            return 0
        }
        "#,
        "sched_two_tasks",
    );
    assert_eq!(code, 0, "two independent tasks must keep separate state");
}

#[test]
fn test_sched_yield_and_run() {
    // yield() returns 0 outside run(); run() drives all pending tasks to
    // completion and returns the task count.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 5)
            let y = std.sched.yield()
            let n = std.sched.run()
            let v = std.sched.value(&f)
            std.sched.free(f)
            if y != 0 { return 1 }
            if n != 1 { return 2 }
            if v != 5 { return 3 }
            return 0
        }
        "#,
        "sched_yield_run",
    );
    assert_eq!(code, 0, "yield/run/value must behave deterministically");
}

#[test]
fn test_sched_select2_picks_ready_branch() {
    // select2 polls a first: when a is ready it returns 0; otherwise it polls
    // b and returns 1 if b is ready, else -1.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let a = std.sched.spawn(1, 1)
            let b = std.sched.spawn(1, 2)
            let s = std.sched.select2(&a, &b)
            let v = std.sched.value(&a)
            std.sched.free(a)
            std.sched.free(b)
            if s != 0 { return 1 }
            if v != 1 { return 2 }
            return 0
        }
        "#,
        "sched_select2",
    );
    assert_eq!(code, 0, "select2 must report the first ready branch (0)");
}

#[test]
fn test_sched_select3_picks_first_ready() {
    // select3 polls a, b, c in order and returns 0/1/2 for the first ready,
    // else -1. Here a is ready immediately so it must return 0.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let a = std.sched.spawn(1, 1)
            let b = std.sched.spawn(1, 2)
            let c = std.sched.spawn(1, 3)
            let s = std.sched.select3(&a, &b, &c)
            std.sched.free(a)
            std.sched.free(b)
            std.sched.free(c)
            if s != 0 { return 1 }
            return 0
        }
        "#,
        "sched_select3",
    );
    assert_eq!(code, 0, "select3 must report the first ready branch (0)");
}

#[test]
fn test_sched_free_is_ownership_noop() {
    // free(f) consumes the linear handle without affecting the task table;
    // the program must compile and run cleanly.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            std.sched.free(f)
            return 0
        }
        "#,
        "sched_free",
    );
    assert_eq!(code, 0, "free must compile and run cleanly");
}

#[test]
fn test_sched_leak_rejected() {
    // E0202: a spawned future that is never freed is a linear-resource leak.
    expect_compile_err(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            return 0
        }
        "#,
        "E0202",
    );
}

#[test]
fn test_sched_double_free_rejected() {
    // E0201: freeing the same linear handle twice is a use-after-move.
    expect_compile_err(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            std.sched.free(f)
            std.sched.free(f)
            return 0
        }
        "#,
        "E0201",
    );
}

#[test]
fn test_sched_cancel_then_free() {
    // Phase-3 cancellation: cancel consumes a live future and yields a
    // cancelled terminal token that can only be freed. The program compiles,
    // runs cleanly, and the cancelled handle is reclaimed.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            let g = std.sched.cancel(f)
            std.sched.free(g)
            return 0
        }
        "#,
        "sched_cancel_free",
    );
    assert_eq!(code, 0, "cancel+free must compile and run cleanly");
}

#[test]
fn test_sched_cancel_prevents_run_completion() {
    // A cancelled future is marked state=4 in the BSS task table, so `run()`
    // never drives it to completion. The cancelled task is skipped and the
    // program still terminates cleanly.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 7)
            let g = std.sched.cancel(f)
            let _ = std.sched.run()
            std.sched.free(g)
            return 0
        }
        "#,
        "sched_cancel_run",
    );
    assert_eq!(code, 0, "cancelled task must be skipped by run()");
}

#[test]
fn test_sched_cancel_rejects_eager_async_future() {
    // Eager async futures hold their resolved value, not a scheduler task index.
    expect_compile_err(
        r#"
        async fn ready() -> int { return 7 }
        fn main() -> int {
            let f = ready()
            let g = std.sched.cancel(f)
            std.sched.free(g)
            return 0
        }
        "#,
        "E0521",
    );
}

#[test]
fn test_sched_poll_rejects_eager_async_future() {
    // An async Future[int]/pending stores a value, not a scheduler-table index.
    expect_compile_err(
        r#"
        async fn ready() -> int { return 7 }
        fn main() -> int {
            let f = ready()
            let _ = std.sched.poll(&f)
            std.sched.free(f)
            return 0
        }
        "#,
        "E0113",
    );
}

#[test]
fn test_sched_double_cancel_rejected() {
    // E0521: cancelling an already-cancelled future is a phase error.
    expect_compile_err(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            let g = std.sched.cancel(f)
            let _ = std.sched.cancel(g)
            return 0
        }
        "#,
        "E0521",
    );
}

#[test]
fn test_sched_cancel_then_await_rejected() {
    // E0522: a cancelled future is a terminal token and cannot be awaited.
    expect_compile_err(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            let g = std.sched.cancel(f)
            let _ = g.await
            return 0
        }
        "#,
        "E0522",
    );
}

#[test]
fn test_sched_cancel_then_poll_rejected() {
    // A cancelled future cannot be polled: poll requires a live scheduler-backed `&Future[int]/scheduled`.
    expect_compile_err(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            let g = std.sched.cancel(f)
            let _ = std.sched.poll(&g)
            return 0
        }
        "#,
        "E0113",
    );
}

#[test]
fn test_chan_send_receive_roundtrip() {
    // Phase-3 channels: create an open channel, send a value, receive it back.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let c = std.chan.create()
            let sent = std.chan.send(&c, 99)
            let got = std.chan.receive(&c)
            std.chan.free(c)
            return sent + got
        }
        "#,
        "chan_roundtrip",
    );
    // sent == 1 (buffered), got == 99 -> 100
    assert_eq!(code, 100, "send must buffer (1) and receive must return the value (99)");
}

#[test]
fn test_chan_send_full_returns_zero() {
    // A single-slot channel: the second send finds it full and returns 0.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let c = std.chan.create()
            let a = std.chan.send(&c, 10)
            let b = std.chan.send(&c, 20)
            std.chan.free(c)
            return a + b
        }
        "#,
        "chan_full",
    );
    // a == 1 (first buffered), b == 0 (full) -> 1
    assert_eq!(code, 1, "second send on a full channel must return 0");
}

#[test]
fn test_chan_receive_empty_returns_zero() {
    // Receiving from an empty channel returns 0.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let c = std.chan.create()
            let got = std.chan.receive(&c)
            std.chan.free(c)
            return got
        }
        "#,
        "chan_empty",
    );
    assert_eq!(code, 0, "receive on an empty channel must return 0");
}

#[test]
fn test_chan_close_then_free() {
    // close transitions Open -> Closed; the closed handle can be freed.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let c = std.chan.create()
            let d = std.chan.close(c)
            std.chan.free(d)
            return 0
        }
        "#,
        "chan_close_free",
    );
    assert_eq!(code, 0, "close+free must compile and run cleanly");
}

#[test]
fn test_chan_double_close_rejected() {
    // E0523: closing an already-closed channel is a phase error.
    expect_compile_err(
        r#"
        fn main() -> int {
            let c = std.chan.create()
            let d = std.chan.close(c)
            let _ = std.chan.close(d)
            return 0
        }
        "#,
        "E0523",
    );
}

#[test]
fn test_chan_send_closed_rejected() {
    // A closed channel cannot be sent to: send requires `&Chan[T]/open`.
    expect_compile_err(
        r#"
        fn main() -> int {
            let c = std.chan.create()
            let d = std.chan.close(c)
            let _ = std.chan.send(&d, 5)
            return 0
        }
        "#,
        "E0113",
    );
}

#[test]
fn test_chan_receive_closed_rejected() {
    // A closed channel cannot be received from: receive requires `&Chan[T]/open`.
    expect_compile_err(
        r#"
        fn main() -> int {
            let c = std.chan.create()
            let d = std.chan.close(c)
            let _ = std.chan.receive(&d)
            return 0
        }
        "#,
        "E0113",
    );
}

#[test]
fn test_chan_leak_rejected() {
    // E0202: an unfreed channel is a linear-resource leak.
    expect_compile_err(
        r#"
        fn main() -> int {
            let c = std.chan.create()
            return 0
        }
        "#,
        "E0202",
    );
}

#[test]
fn test_io_future_poll_ready() {
    // Phase-4: bind a future to a file descriptor. /dev/zero is always
    // readable, so io_poll resolves the future immediately; poll returns 1
    // and value returns 1 (ready).
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let fd = std.fs.host_open("/dev/zero", 0)
            let f = std.io.io_future(fd)
            let _n = std.sched.io_poll(100)
            let ready = std.sched.poll(&f)
            let v = std.sched.value(&f)
            std.sched.free(f)
            std.fs.host_close(fd)
            return ready + v
        }
        "#,
        "io_future_poll",
    );
    assert_eq!(code, 2, "io_future must resolve to ready (poll=1, value=1)");
}

#[test]
fn test_io_future_await() {
    // Phase-4: an I/O-bound future can be awaited. io_poll resolves it, then
    // .await yields the resolved value (1 = ready).
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let fd = std.fs.host_open("/dev/zero", 0)
            let f = std.io.io_future(fd)
            let _n = std.sched.io_poll(100)
            let v = f.await
            std.fs.host_close(fd)
            return v
        }
        "#,
        "io_future_await",
    );
    assert_eq!(code, 1, "await on a resolved io_future must yield 1");
}

#[test]
fn test_io_future_not_ready_before_poll() {
    // Before io_poll drives the OS, the I/O-bound future is not ready: poll
    // returns 0 and value returns 0.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let fd = std.fs.host_open("/dev/zero", 0)
            let f = std.io.io_future(fd)
            let ready = std.sched.poll(&f)
            let v = std.sched.value(&f)
            std.sched.free(f)
            std.fs.host_close(fd)
            return ready + v
        }
        "#,
        "io_future_not_ready",
    );
    assert_eq!(code, 0, "io_future must be pending before io_poll");
}

#[test]
fn test_irq_future_binding_lifecycle() {
    // Phase-4: bind a future to an IRQ controller. With no interrupt pending,
    // io_poll does not resolve it; the future stays pending (poll=0) and can
    // still be freed.
    let (code, _) = compile_and_run_linux(
        r#"
        irq_controller Gic @ 0x4000_2000..0x4000_2100 { vectors 16 }
        fn main() -> int {
            let cap = std.irq.irq_claim(Gic)
            let f = std.io.irq_future(cap)
            let _n = std.sched.io_poll(0)
            let ready = std.sched.poll(&f)
            std.sched.free(f)
            return ready
        }
        "#,
        "irq_future_lifecycle",
    );
    assert_eq!(code, 0, "irq_future must stay pending when no IRQ is pending");
}

#[test]
fn test_io_future_leak_rejected() {
    // E0202: an unfreed I/O-bound future is a linear-resource leak.
    expect_compile_err(
        r#"
        fn main() -> int {
            let fd = std.fs.host_open("/dev/zero", 0)
            let f = std.io.io_future(fd)
            let _n = std.sched.io_poll(100)
            return 0
        }
        "#,
        "E0202",
    );
}

#[test]
fn test_io_future_bad_operand_rejected() {
    // E0113: io_future requires an integer file descriptor.
    expect_compile_err(
        r#"
        fn main() -> int {
            let f = std.io.io_future("not an fd")
            std.sched.free(f)
            return 0
        }
        "#,
        "E0113",
    );
}

#[test]
fn test_irq_future_bad_operand_rejected() {
    // E0113: irq_future requires a linear IrqCap handle.
    expect_compile_err(
        r#"
        fn main() -> int {
            let f = std.io.irq_future(42)
            std.sched.free(f)
            return 0
        }
        "#,
        "E0113",
    );
}

// ===================== Phase-5: across-await superoptimizer =====================

#[test]
fn test_await_folds_to_constant_after_run() {
    // Phase-5: `sched_spawn(1, 42)` with constant args, then `run()` drives
    // the task to readiness, so `.await` folds to the constant 42 at compile
    // time — the `__rt_sched_value` round-trip is eliminated entirely.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            std.sched.run()
            let v = f.await
            return v
        }
        "#,
        "p5_await_fold_run",
    );
    assert_eq!(code, 42, "await must fold to the spawned constant after run()");
}

#[test]
fn test_await_folds_after_poll_ready_after_one() {
    // Phase-5: `sched_spawn(2, 7)` needs TWO polls before it is ready; after
    // `run()` drives the scheduler, the `.await` still folds to the constant 7.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(2, 7)
            std.sched.run()
            let v = f.await
            return v
        }
        "#,
        "p5_await_fold_poll",
    );
    assert_eq!(code, 7, "await must fold to the constant after run() drives a ready_after=2 task");
}

// ===================== Async on Windows (cross-compile) =====================
// The cooperative scheduler (`__rt_sched_spawn/poll/value/yield/select/run`)
// and async channels (`__rt_chan_*`) are platform-independent: pure x86-64
// memory manipulation over a BSS state block with NO syscalls. The same
// helper bytes are emitted for Windows x86-64, so `async`/`.await`/`std.sched`
// and `std.chan` cross-compile to a valid PE32+. Async I/O polling
// (`__rt_sched_io_poll`) is also ported: on Windows it drives I/O-bound tasks
// to readiness via the Win32 `WaitForMultipleObjects` API (step 2).

#[test]
fn test_async_cross_compiles_to_windows() {
    // A pipeline with multiple `.await`s exercises the cooperative scheduler
    // helpers (`__rt_sched_spawn`, `__rt_sched_value`). Cross-compiled to
    // Windows it must produce a valid PE32+ image.
    let src = r#"
        async fn add(a: int, b: int) -> int {
            return a + b
        }
        async fn pipeline(n: int) -> int {
            let x = add(n, 1).await
            let y = add(x, 2).await
            let z = add(y, 3).await
            return z
        }
        fn main() -> int {
            let r = pipeline(10).await
            return r
        }
        "#;
    let artifact = compile_source_with_cpu(src, TargetOs::WindowsX86_64, CpuFeatures::native())
        .expect("async pipeline must cross-compile to Windows");
    assert_eq!(&artifact.bytes[0..2], b"MZ", "async pipeline must produce a PE32+ image");
}

#[test]
fn test_sched_and_channels_cross_compile_to_windows() {
    // `std.sched` (spawn/poll/value/select) and `std.chan` (create/send/
    // receive/close) all route through the platform-independent cooperative
    // scheduler + channel helpers. Cross-compiled to Windows they must
    // produce a valid PE32+ image.
    let src = r#"
        fn main() -> int {
            let a = std.sched.spawn(1, 11)
            let b = std.sched.spawn(1, 22)
            let s = std.sched.select2(&a, &b)
            let v = std.sched.value(&a)
            std.sched.free(a)
            std.sched.free(b)
            let c = std.chan.create()
            std.chan.send(&c, 99)
            let got = std.chan.receive(&c)
            let closed = std.chan.close(c)
            std.chan.free(closed)
            if s != 0 { return 1 }
            if v != 11 { return 2 }
            if got != 99 { return 3 }
            return 0
        }
        "#;
    let artifact = compile_source_with_cpu(src, TargetOs::WindowsX86_64, CpuFeatures::native())
        .expect("sched+channels must cross-compile to Windows");
    assert_eq!(&artifact.bytes[0..2], b"MZ", "sched+channels must produce a PE32+ image");
}

#[test]
fn test_io_poll_cross_compiles_to_windows_with_waitformultipleobjects() {
    // Step 2: the async I/O driver (`__rt_sched_io_poll`) is ported to Windows
    // using the Win32 `WaitForMultipleObjects` API. An `io.io_future` program
    // must cross-compile to a valid PE32+ image whose import table pulls in
    // `WaitForMultipleObjects` from KERNEL32 (proving the I/O driver is wired
    // to the real Win32 API, not the deterministic "nothing ready" stub).
    let src = r#"
        fn main() -> int {
            let fd = std.fs.host_open("NUL", 0)
            let f = std.io.io_future(fd)
            let _n = std.sched.io_poll(100)
            let ready = std.sched.poll(&f)
            std.sched.free(f)
            std.fs.host_close(fd)
            return ready
        }
        "#;
    let artifact = compile_source_with_cpu(src, TargetOs::WindowsX86_64, CpuFeatures::native())
        .expect("async I/O must cross-compile to Windows");
    assert_eq!(&artifact.bytes[0..2], b"MZ", "async I/O must produce a PE32+ image");
    assert!(
        artifact.bytes.windows(22).any(|w| w == b"WaitForMultipleObjects"),
        "Windows async I/O driver must import WaitForMultipleObjects from KERNEL32"
    );
}

#[test]
fn test_async_cross_compiles_to_baremetal() {
    // Async portability step 3: a computation-only async pipeline (`async fn` /
    // `.await`) must cross-compile to a valid bare-metal x86-64 ELF64. The
    // cooperative scheduler helpers are pure memory (no syscalls), so they
    // run natively on bare metal.
    let src = r#"
        async fn add(a: int, b: int) -> int {
            return a + b
        }
        async fn pipeline(n: int) -> int {
            let x = add(n, 1).await
            let y = add(x, 2).await
            let z = add(y, 3).await
            return z
        }
        fn main() -> int {
            let r = pipeline(10).await
            return r
        }
        "#;
    let artifact = compile_source_with_cpu(src, TargetOs::BareMetalX86_64, CpuFeatures::native())
        .expect("async pipeline must cross-compile to bare metal");
    assert_eq!(&artifact.bytes[0..4], b"\x7fELF", "async pipeline must produce an ELF64 image");
    assert!(
        !artifact.bytes.windows(2).any(|w| w == b"\x0f\x05"),
        "bare-metal async pipeline must be syscall-free (pure-memory scheduler)"
    );
}

#[test]
fn test_sched_and_channels_cross_compile_to_baremetal() {
    // `std.sched` (spawn/poll/value/select) and `std.chan` are platform-
    // independent pure-memory helpers; they cross-compile to bare metal.
    let src = r#"
        fn main() -> int {
            let a = std.sched.spawn(1, 11)
            let b = std.sched.spawn(1, 22)
            let s = std.sched.select2(&a, &b)
            let v = std.sched.value(&a)
            std.sched.free(a)
            std.sched.free(b)
            let c = std.chan.create()
            std.chan.send(&c, 99)
            let got = std.chan.receive(&c)
            let closed = std.chan.close(c)
            std.chan.free(closed)
            if s != 0 { return 1 }
            if v != 11 { return 2 }
            if got != 99 { return 3 }
            return 0
        }
        "#;
    let artifact = compile_source_with_cpu(src, TargetOs::BareMetalX86_64, CpuFeatures::native())
        .expect("sched+channels must cross-compile to bare metal");
    assert_eq!(&artifact.bytes[0..4], b"\x7fELF", "sched+channels must produce an ELF64 image");
}

#[test]
fn test_io_poll_cross_compiles_to_baremetal_syscall_free() {
    // Async I/O driver on bare metal: `__rt_sched_io_poll` must NOT emit the
    // Linux `ppoll` syscall (there is no kernel). The bare-metal driver is a
    // non-blocking, syscall-free MMIO poll + IRQ scan. Verify the emitted
    // image contains the bare-metal io_poll helper signature and zero
    // `syscall` (0f 05) instructions.
    let src = r#"
        fn main() -> int {
            let fd = 0x1000_0000
            let f = std.io.io_future(fd)
            let n = std.sched.io_poll(100)
            let ready = std.sched.poll(&f)
            std.sched.free(f)
            return ready + n
        }
        "#;
    let artifact = compile_source_with_cpu(src, TargetOs::BareMetalX86_64, CpuFeatures::native())
        .expect("async I/O must cross-compile to bare metal");
    assert_eq!(&artifact.bytes[0..4], b"\x7fELF", "async I/O must produce an ELF64 image");
    // Bare-metal io_poll driver saves r12–r15, then uses `mov r12, r10` (4d 89 d4) and
    // contains no `syscall` instruction anywhere.
    assert!(
        artifact.bytes.windows(3).any(|w| w == b"\x4d\x89\xd4"),
        "bare-metal io_poll driver must be emitted"
    );
    assert!(
        !artifact.bytes.windows(2).any(|w| w == b"\x0f\x05"),
        "bare-metal io_poll must not emit a syscall (no kernel on bare metal)"
    );
}

#[test]
fn test_value_folds_to_constant_after_run() {
    // Phase-5: `sched_value(&f)` on a provably-ready task folds to the stored
    // constant instead of calling `__rt_sched_value`.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 99)
            std.sched.run()
            let v = std.sched.value(&f)
            std.sched.free(f)
            return v
        }
        "#,
        "p5_value_fold_run",
    );
    assert_eq!(code, 99, "value must fold to the stored constant after run()");
}

#[test]
fn test_poll_folds_to_one_after_run() {
    // Phase-5: `sched_poll(&f)` on an already-ready task folds to 1.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 5)
            std.sched.run()
            let r = std.sched.poll(&f)
            std.sched.free(f)
            return r
        }
        "#,
        "p5_poll_fold_run",
    );
    assert_eq!(code, 1, "poll on a ready task must fold to 1");
}

#[test]
fn test_await_not_folded_before_run_still_works() {
    // Phase-5 correctness: when the future is NOT provably ready (no run/poll
    // before the await), the await must NOT fold — it falls through to the
    // runtime `__rt_sched_value`, which returns 0 while pending. The await
    // itself consumes the linear future slot, so no separate free is allowed.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let f = std.sched.spawn(1, 42)
            let v = f.await
            return v
        }
        "#,
        "p5_await_no_fold",
    );
    assert_eq!(code, 0, "await before readiness must return 0 (pending), not fold");
}

#[test]
fn test_await_fold_two_futures_independent() {
    // Phase-5: two independent spawned futures, both driven by run(), each
    // awaits fold to its own constant.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let a = std.sched.spawn(1, 11)
            let b = std.sched.spawn(2, 22)
            std.sched.run()
            let va = a.await
            let vb = b.await
            return va + vb
        }
        "#,
        "p5_await_fold_two",
    );
    assert_eq!(code, 33, "both awaits must fold to 11 and 22");
}

#[test]
fn test_io_future_await_not_folded_runtime_resolved() {
    // Phase-5 correctness: `io_future` spawns with a non-constant sentinel
    // (ready_after=-1, value=fd), so the across-await pass must NOT fold its
    // await — it resolves at runtime via io_poll. The await must still yield
    // the resolved value (1 for a readable fd).
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let fd = std.fs.host_open("/dev/zero", 0)
            let f = std.io.io_future(fd)
            let _n = std.sched.io_poll(100)
            let v = f.await
            std.fs.host_close(fd)
            return v
        }
        "#,
        "p5_io_await_runtime",
    );
    assert_eq!(code, 1, "io_future await must resolve at runtime to 1");
}

// ===================== Phase-6: deterministic multi-core =====================

#[test]
fn test_phase6_fork_shared_mmap_roundtrip() {
    // 6a: fork a child that writes a value into a shared mmap region; the
    // parent waits and reads it back. Cross-process visibility proves the
    // MAP_SHARED mapping + wait4 join barrier work.
    let (code, _) = compile_and_run_linux(
        r#"
        fn main() -> int {
            let base = std.sched.mmap(16)
            if base < 0 {
                return -1
            }
            let pid = std.sched.fork()
            if pid == 0 {
                std.sched.store(base + 0, 42)
                exit(0)
            }
            std.sched.wait()
            let v = std.sched.load(base + 0)
            return v
        }
        "#,
        "p6_roundtrip",
    );
    assert_eq!(code, 42, "child store must be visible to parent via shared mmap");
}

#[test]
fn test_phase6_parallel_reduce_deterministic_across_workers() {
    // 6a: index-partitioned workers + fixed-order combine => the sum is
    // identical regardless of worker count (deterministic multi-core).
    let template = r#"
        fn main() -> int {
            let n = 4096
            let workers = WORKERS
            let base = std.sched.mmap(workers * 8)
            if base < 0 {
                return -1
            }
            let mut i = 0
            while i < workers {
                let pid = std.sched.fork()
                if pid == 0 {
                    let cs = i * (n / workers)
                    let ce = if i + 1 == workers { n } else { (i + 1) * (n / workers) }
                    let mut acc = 0
                    let mut k = cs
                    while k < ce {
                        acc = acc + (k * 7 + 3)
                        k = k + 1
                    }
                    std.sched.store(base + i * 8, acc)
                    exit(0)
                }
                i = i + 1
            }
            let mut w = 0
            while w < workers {
                std.sched.wait()
                w = w + 1
            }
            let mut sum = 0
            i = 0
            while i < workers {
                sum = sum + std.sched.load(base + i * 8)
                i = i + 1
            }
            println(sum)
            return 0
        }
        "#;
    let expected = "58718208";
    let mut results = Vec::new();
    for workers in [1u32, 2, 4] {
        let src = template.replace("WORKERS", &workers.to_string());
        let (_code, stdout) = compile_and_run_linux(&src, &format!("p6_par{}", workers));
        let s = stdout.trim().to_string();
        assert_eq!(s, expected, "workers={workers} must produce the deterministic sum");
        results.push(s);
    }
    assert_eq!(results[0], results[1], "1 vs 2 workers must agree");
    assert_eq!(results[1], results[2], "2 vs 4 workers must agree");
}

#[test]
fn test_phase6_parallel_reduce_stable_across_runs() {
    // 6a: the same parallel reduction must be stable across repeated runs
    // (kernel scheduling must not affect the result).
    let src = r#"
        fn main() -> int {
            let n = 4096
            let workers = 4
            let base = std.sched.mmap(workers * 8)
            if base < 0 {
                return -1
            }
            let mut i = 0
            while i < workers {
                let pid = std.sched.fork()
                if pid == 0 {
                    let cs = i * (n / workers)
                    let ce = if i + 1 == workers { n } else { (i + 1) * (n / workers) }
                    let mut acc = 0
                    let mut k = cs
                    while k < ce {
                        acc = acc + (k * 7 + 3)
                        k = k + 1
                    }
                    std.sched.store(base + i * 8, acc)
                    exit(0)
                }
                i = i + 1
            }
            let mut w = 0
            while w < workers {
                std.sched.wait()
                w = w + 1
            }
            let mut sum = 0
            i = 0
            while i < workers {
                sum = sum + std.sched.load(base + i * 8)
                i = i + 1
            }
            println(sum)
            return 0
        }
        "#;
    let expected = "58718208";
    for run in 0..3 {
        let (_code, stdout) = compile_and_run_linux(src, &format!("p6_stable{}", run));
        assert_eq!(stdout.trim(), expected, "run {run} must be deterministic");
    }
}

// ===================== Phase-6b: `par_reduce` on real cores =====================
// `par_reduce` is re-plumbed onto the Phase-6a fork + shared-mmap + wait4
// primitives. Each worker is a forked process computing a fixed index-
// partitioned chunk; the parent reaps all workers and combines the partials
// in a fixed order. The result is deterministic regardless of worker count
// or kernel scheduling.

#[test]
fn test_phase6b_par_reduce_add_deterministic() {
    // The `par_reduce` Add path must produce the correct sum and be stable
    // across repeated runs (deterministic by construction).
    let src = r#"
        fn main() -> int {
            let s = par_reduce(0..4096, 0, +, i => i * 7 + 3)
            println(s)
            return 0
        }
        "#;
    let expected = "58718208";
    for run in 0..3 {
        let (code, stdout) = compile_and_run_linux(src, &format!("p6b_add{}", run));
        assert_eq!(code, 0, "run {run} must exit cleanly");
        assert_eq!(stdout.trim(), expected, "run {run} Add must be deterministic");
    }
}

#[test]
fn test_phase6b_par_reduce_mul_fork_path() {
    // Mul is not comptime-folded for a small range, so this exercises the
    // real fork path. 1..11 = 1*1*2*...*10 = 10! = 3628800.
    let src = r#"
        fn main() -> int {
            let s = par_reduce(1..11, 1, *, i => i)
            println(s)
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "p6b_mul");
    assert_eq!(code, 0, "Mul par_reduce must exit cleanly");
    assert_eq!(stdout.trim(), "3628800", "Mul par_reduce must compute 10!");
}

#[test]
fn test_phase6b_par_reduce_nonzero_start() {
    // The fork path must honour a non-zero range start: the body sees the
    // absolute index, so 100..1100 sums to 599500 (not 0..1000).
    let src = r#"
        fn main() -> int {
            let s = par_reduce(100..1100, 0, +, i => i)
            println(s)
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "p6b_start");
    assert_eq!(code, 0);
    assert_eq!(stdout.trim(), "599500", "par_reduce must honour the start offset");
}

#[test]
fn test_phase6b_par_reduce_all_ops() {
    // Every supported ReduceOp must produce the correct fold over 0..200.
    let cases: &[(&str, &str, i64)] = &[
        ("+", "0", 19900),          // sum 0..199
        ("*", "1", 0),              // contains 0 => product 0
        ("^", "0", 0),              // xor 0..199
        ("&", "0", 0),              // and 0..199
        ("|", "0", 255),            // or 0..199
        ("min", "1000000", 0),      // min of i is 0
        ("max", "-1000000", 199),   // max of i is 199
    ];
    for (op, init, expected) in cases {
        let src = format!(
            "fn main() -> int {{\n    let s = par_reduce(0..200, {init}, {op}, i => i)\n    println(s)\n    return 0\n}}\n"
        );
        let (code, stdout) = compile_and_run_linux(&src, &format!("p6b_op_{}", op));
        assert_eq!(code, 0, "op {op} must exit cleanly");
        assert_eq!(
            stdout.trim(),
            expected.to_string(),
            "op {op} over 0..200 must fold correctly"
        );
    }
}

#[test]
fn test_phase6b_par_reduce_min_max_with_body() {
    // Min/Max with a non-trivial body and a non-zero start.
    let src = r#"
        fn main() -> int {
            let mn = par_reduce(10..1000, 1000000, min, i => i * 3)
            let mx = par_reduce(10..1000, -1000000, max, i => i * 3)
            println(mn)
            println(mx)
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "p6b_minmax");
    assert_eq!(code, 0);
    let lines: Vec<&str> = stdout.trim().lines().collect();
    assert_eq!(lines.len(), 2, "expected two lines");
    assert_eq!(lines[0], "30", "min(i*3) for i in 10..1000 is 30");
    assert_eq!(lines[1], "2997", "max(i*3) for i in 10..1000 is 2997");
}

#[test]
fn test_phase6b_par_reduce_deterministic_across_runs_mul() {
    // The fork path must be stable across runs: the same Mul reduction over
    // 1..50 (50! is huge, so use a smaller range that still forks) must agree.
    let src = r#"
        fn main() -> int {
            let s = par_reduce(1..20, 1, *, i => i)
            println(s)
            return 0
        }
        "#;
    let expected = "121645100408832000"; // 19! (1..20 => 1*2*...*19)
    let mut results = Vec::new();
    for run in 0..3 {
        let (code, stdout) = compile_and_run_linux(src, &format!("p6b_det{}", run));
        assert_eq!(code, 0, "run {run} must exit cleanly");
        assert_eq!(stdout.trim(), expected, "run {run} must be deterministic");
        results.push(stdout.trim().to_string());
    }
    assert_eq!(results[0], results[1], "runs must agree");
    assert_eq!(results[1], results[2], "runs must agree");
}

#[test]
fn test_phase6b_par_for_runs_deterministically() {
    // `par_for` is a deterministic parallel loop over an index-partitioned
    // range. The body is pure (no I/O, no outer mutation), so the loop
    // produces no observable result — the test verifies it runs cleanly and
    // is stable across repeated runs.
    let src = r#"
        fn main() -> int {
            par_for i in 0..1000 {
                let x = i * i + i
                let y = x / 3
            }
            return 0
        }
        "#;
    for run in 0..3 {
        let (code, _) = compile_and_run_linux(src, &format!("p6b_parfor{}", run));
        assert_eq!(code, 0, "run {run} par_for must exit cleanly");
    }
}

#[test]
fn test_phase6b_par_for_with_control_flow() {
    // `par_for` body may contain nested pure control flow (if/let).
    let src = r#"
        fn main() -> int {
            par_for i in 0..500 {
                let x = i * 7
                if x > 100 {
                    let y = x - 50
                    let z = y * 2
                }
            }
            return 0
        }
        "#;
    let (code, _) = compile_and_run_linux(src, "p6b_parfor_if");
    assert_eq!(code, 0, "par_for with nested if must exit cleanly");
}

#[test]
fn test_phase6b_par_for_rejects_outer_mutation() {
    // The frontend must reject shared mutable state inside `par_for`
    // (determinism guarantee).
    expect_compile_err(
        r#"
        fn main() -> int {
            let mut shared = 0
            par_for i in 0..10 {
                shared = shared + i
            }
            return shared
        }
        "#,
        "E0302",
    );
}

#[test]
fn test_phase6b_par_for_rejects_io() {
    // I/O inside `par_for` breaks determinism and must be rejected.
    expect_compile_err(
        r#"
        fn main() -> int {
            par_for i in 0..4 {
                println(i)
            }
            return 0
        }
        "#,
        "E0303",
    );
}

#[test]
fn test_std_io_expanded_module() {
    let src = r#"
        fn main() -> int {
            // ---- pure helpers ----
            println(std.io.count_digits10(12345))
            println(std.io.count_digits_hex(255))
            println(std.io.count_digits_oct(64))
            println(std.io.count_digits_bin(8))
            println(std.io.byte_swap16(0x00FF))
            println(std.io.byte_swap32(0x000000FF))
            println(std.io.hex_digit_upper(15))
            println(std.io.hex_digit_lower(15))
            println(std.io.is_hex_digit(70))
            println(std.io.float_is_finite(1.5))
            println(std.io.float_is_negative(-2.0))

            // ---- buffer transforms ----
            let arr = [72, 105, 33]
            println(std.io.checksum_sum(&arr))
            println(std.io.count_nonzero(&arr))
            println(std.io.max_of_buf(&arr))
            println(std.io.min_of_buf(&arr))
            println(std.io.find_byte(&arr, 33))
            println(std.io.is_sorted_asc(&arr))
            let sorted = [1, 2, 3]
            println(std.io.is_sorted_asc(&sorted))
            println(std.io.unique_count(&arr))

            // ---- format-to-buffer ----
            let mut buf = [0; 32]
            let n1 = std.io.format_int(&mut buf, 123)
            println(n1)
            println(buf[0])
            println(buf[1])
            println(buf[2])
            let n2 = std.io.format_hex(&mut buf, 255)
            println(n2)
            println(buf[0])
            println(buf[1])
            let n3 = std.io.format_oct(&mut buf, 64)
            println(n3)
            println(buf[0])
            println(buf[1])
            println(buf[2])
            let n4 = std.io.format_bin(&mut buf, 5)
            println(n4)
            println(buf[0])
            println(buf[1])
            println(buf[2])
            let n5 = std.io.format_bool(&mut buf, true)
            println(n5)
            println(buf[0])
            println(buf[1])
            println(buf[2])
            println(buf[3])
            let n6 = std.io.format_float_fixed(&mut buf, 3.5, 1)
            println(n6)
            println(buf[0])
            println(buf[1])
            println(buf[2])

            // ---- console wrappers ----
            std.io.println_int(42)
            std.io.println_uint(7)
            std.io.println_hex(255)
            std.io.println_bool(true)
            std.io.println_str("hi")
            std.io.print_newline()
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "std_io_expanded");
    assert_eq!(code, 0, "io module program exited non-zero");
    let expected = "5\n2\n3\n4\n65280\n4278190080\n70\n102\ntrue\ntrue\ntrue\n\
                    210\n3\n105\n33\n2\nfalse\ntrue\n3\n\
                    3\n49\n50\n51\n2\n102\n102\n3\n49\n48\n48\n3\n49\n48\n49\n\
                    4\n116\n114\n117\n101\n3\n51\n46\n53\n\
                    42\n7\n0x00000000000000FF\ntrue\nhi\n\n";
    assert_eq!(stdout, expected, "std.io expanded module output diverged");
}

#[test]
fn test_std_math_expanded_module() {
    let src = r#"
        fn main() -> int {
            // ---- integer basics ----
            println(std.math.signum(-5))
            println(std.math.signum(0))
            println(std.math.signum(9))
            println(std.math.ilog2(1))
            println(std.math.ilog2(8))
            println(std.math.ilog2(1024))
            println(std.math.ilog10(100))
            println(std.math.ilog10(9))
            println(std.math.lcm(4, 6))
            println(std.math.lcm(0, 5))
            // ---- division family ----
            println(std.math.div_ceil(7, 3))
            println(std.math.div_ceil(-7, 3))
            println(std.math.div_ceil(7, -3))
            println(std.math.div_ceil(-7, -3))
            println(std.math.div_floor(7, 3))
            println(std.math.div_floor(-7, 3))
            println(std.math.div_trunc(-7, 3))
            println(std.math.div_exact(10, 2))
            println(std.math.mod_floor(-7, 3))
            println(std.math.mod_floor(7, -3))
            println(std.math.rem_euclid(-7, 3))
            println(std.math.rem_euclid(7, -3))
            println(std.math.div_euclid(-7, 3))
            println(std.math.div_euclid(7, -3))
            // ---- alignment ----
            println(std.math.align_up(10, 8))
            println(std.math.align_down(10, 8))
            println(std.math.is_aligned(16, 8))
            println(std.math.is_aligned(10, 8))
            println(std.math.midpoint(2, 8))
            // ---- lerp ----
            println(std.math.lerp(0, 10, 500))
            println(std.math.lerp(0, 10, 1000))
            println(std.math.lerp_f64(0.0, 10.0, 0.5))
            // ---- float basics (exact) ----
            println(std.math.smoothstep(0.0, 1.0, 0.5))
            println(std.math.deg_to_rad(180.0))
            println(std.math.rad_to_deg(0.0))
            println(std.math.exp_approx(0.0))
            println(std.math.ln_approx(1.0))
            println(std.math.pow_int(2, 10))
            println(std.math.pow_int(5, 0))
            println(std.math.pow_int(3, -1))
            println(std.math.sqrt_approx(4.0))
            println(std.math.sqrt_int(17))
            println(std.math.sqrt_int(-5))
            println(std.math.sin_rad(0.0))
            println(std.math.cos_rad(0.0))
            println(std.math.sin_deg(30.0) > 0.49 and std.math.sin_deg(30.0) < 0.51)
            println(std.math.cos_deg(60.0) > 0.49 and std.math.cos_deg(60.0) < 0.51)
            println(std.math.atan2_rad(1.0, 0.0))
            println(std.math.asin_rad(0.0))
            println(std.math.acos_rad(0.0))
            println(std.math.atan_deg(1.0) > 44.0 and std.math.atan_deg(1.0) < 46.0)
            // ---- fixed-point ----
            println(std.math.sin_fixed(30))
            println(std.math.sin_fixed(90))
            println(std.math.cos_fixed(60))
            println(std.math.sigmoid(0.0))
            println(std.math.hypot(3.0, 4.0))
            println(std.math.dist(0.0, 0.0, 3.0, 4.0))
            println(std.math.frac_part(2.75))
            println(std.math.int_part(2.75))
            println(std.math.round_even(2.5))
            println(std.math.round_even(3.5))
            println(std.math.fmod(7.5, 2.0))
            println(std.math.remainder(7.5, 2.0))
            println(std.math.frexp(8.0))
            println(std.math.ldexp(0.5, 3))
            // ---- number theory ----
            println(std.math.mod_inv(3, 7))
            println(std.math.mod_inv(2, 8))
            println(std.math.totient(10))
            println(std.math.totient(1))
            println(std.math.gcd_all(4, 6, 8))
            println(std.math.is_prime(7))
            println(std.math.is_prime(9))
            println(std.math.is_square(9))
            println(std.math.is_square(8))
            println(std.math.next_pow2(5))
            println(std.math.next_pow2(0))
            println(std.math.is_power_of_two_minus1(3))
            println(std.math.is_power_of_two_minus1(5))
            // ---- bit ops ----
            println(std.math.reverse_bits(0x8000000000000000))
            println(std.math.reverse_bits(0))
            println(std.math.byte_swap(0x01020304))
            println(std.math.rotate_left(1, 4))
            println(std.math.rotate_right(16, 4))
            println(std.math.popcount(0xFF))
            println(std.math.leading_zeros(1))
            println(std.math.trailing_zeros(8))
            println(std.math.parity(7))
            println(std.math.parity(6))
            // ---- sequences ----
            println(std.math.catalan(5))
            println(std.math.fib(10))
            println(std.math.factorial(5))
            println(std.math.binom(5, 2))
            println(std.math.lucas(5))
            println(std.math.tribonacci(4))
            println(std.math.clamp_int(5, 0, 3))
            println(std.math.clamp_int(-5, 0, 3))
            // ---- float classification ----
            println(std.math.float_is_finite(1.5))
            println(std.math.float_is_nan(std.math.bits_to_float(0x7FF8000000000001)))
            println(std.math.float_is_inf(std.math.bits_to_float(0x7FF0000000000000)))
            println(std.math.float_is_inf(std.math.bits_to_float(0x0)))
            println(std.math.float_is_negative(-2.0))
            println(std.math.float_is_negative(2.0))
            println(std.math.float_class(1.5))
            println(std.math.float_class(-1.5))
            println(std.math.float_class(1.0))
            println(std.math.float_class(std.math.bits_to_float(0x7FF0000000000000)))
            println(std.math.float_class(std.math.bits_to_float(0x7FF8000000000001)))
            println(std.math.float_exponent(8.0))
            println(std.math.float_exponent(0.5))
            println(std.math.float_mantissa_bits(1.0))
            println(std.math.float_is_power_of_two(2.0))
            println(std.math.float_is_power_of_two(3.0))
            println(std.math.float_is_power_of_two(0.0))
            println(std.math.float_min(0.0) > 0.0)
            println(std.math.float_max(0.0) > 0.0)
            println(std.math.float_epsilon(0.0) > 0.0 and std.math.float_epsilon(0.0) < 1.0)
            println(std.math.float_next(1.0, 2.0) > 1.0)
            println(std.math.float_prev(1.0, 0.0) < 1.0)
            // ---- float intrinsic wrappers ----
            println(std.math.fmin(1.5, 2.5))
            println(std.math.fmax(1.5, 2.5))
            println(std.math.fabs(-3.0))
            println(std.math.fceil(2.3))
            println(std.math.ffloor(2.7))
            println(std.math.ftrunc(-2.7))
            println(std.math.fround(2.4))
            println(std.math.fround(2.6))
            println(std.math.rsqrt_fast(4.0) > 0.49 and std.math.rsqrt_fast(4.0) < 0.51)
            println(std.math.fma_f(2.0, 3.0, 4.0))
            println(std.math.fsqrt_f(9.0))
            println(std.math.copysign_f(-2.0, 1.0))
            println(std.math.fdim(3.0, 2.0))
            println(std.math.fdim(2.0, 3.0))
            // ---- log/pow approximations (range checks) ----
            println(std.math.log2(8.0) > 2.9 and std.math.log2(8.0) < 3.1)
            println(std.math.log10(1000.0) > 2.9 and std.math.log10(1000.0) < 3.1)
            println(std.math.pow_approx(2.0, 3.0) > 7.9 and std.math.pow_approx(2.0, 3.0) < 8.1)
            println(std.math.exp2_approx(3.0) > 7.9 and std.math.exp2_approx(3.0) < 8.1)
            println(std.math.erfc_approx(0.0))
            println(std.math.erf_approx(1.0) > 0.8 and std.math.erf_approx(1.0) < 0.89)
            println(std.math.gamma_approx(1.0) > 0.9 and std.math.gamma_approx(1.0) < 1.1)
            println(std.math.lgamma_approx(2.0) > -0.1 and std.math.lgamma_approx(2.0) < 0.1)
            println(std.math.degrees(0.0))
            println(std.math.radians(0.0))
            println(std.math.log2_approx(8.0) > 2.9 and std.math.log2_approx(8.0) < 3.1)
            println(std.math.log10_approx(1000.0) > 2.9 and std.math.log10_approx(1000.0) < 3.1)
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "std_math_expanded");
    assert_eq!(code, 0, "math module program exited non-zero");
    let expected = "-1\n0\n1\n0\n3\n10\n2\n0\n12\n0\n3\n-2\n-2\n3\n2\n-3\n-2\n5\n2\n-2\n2\n1\n-3\n-2\n16\n8\ntrue\nfalse\n5\n5\n10\n5.0\n0.5\n3.141593\n0.0\n1.0\n0.0\n1024\n1\n0\n2.0\n4\n0\n0.0\n1.0\ntrue\ntrue\n1.570796\n0.0\n1.570796\ntrue\n500000\n1000000\n500000\n0.5\n5.0\n5.0\n0.75\n2.0\n2.0\n4.0\n1.5\n-0.5\n4\n4.0\n5\n0\n4\n1\n2\ntrue\nfalse\ntrue\nfalse\n8\n1\ntrue\nfalse\n1\n0\n289077004400066560\n16\n1\n8\n63\n3\n1\n0\n42\n55\n120\n10\n11\n4\n3\n0\ntrue\ntrue\ntrue\nfalse\ntrue\nfalse\n3\n4\n5\n1\n0\n3\n-1\n0\ntrue\nfalse\nfalse\ntrue\ntrue\ntrue\ntrue\ntrue\n1.5\n2.5\n3.0\n3.0\n2.0\n-2.0\n2.0\n3.0\ntrue\n10.0\n3.0\n2.0\n1.0\n0.0\ntrue\ntrue\ntrue\ntrue\n1.0\ntrue\ntrue\ntrue\n0.0\n0.0\ntrue\ntrue\n";
    assert_eq!(stdout, expected, "std.math expanded module output diverged");
}

#[test]
fn test_std_fmt_expanded_module() {
    let src = r#"
        fn main() -> int {
            // ---- digit counting ----
            println(std.fmt.count_digits10(12345))
            println(std.fmt.count_digits10(0))
            println(std.fmt.count_digits10(-12345))
            println(std.fmt.count_digits_hex(255))
            println(std.fmt.count_digits_hex(0))
            println(std.fmt.count_digits_bin(8))
            println(std.fmt.count_digits_bin(0))
            println(std.fmt.count_digits_oct(64))
            println(std.fmt.count_digits_oct(0))
            println(std.fmt.count_digits_base(1000, 16))
            println(std.fmt.count_digits_base(1, 3))
            println(std.fmt.count_digits_base(0, 7))
            // ---- digit codecs ----
            println(std.fmt.digit_to_char(9))
            println(std.fmt.digit_to_char(10))
            println(std.fmt.digit_to_char(35))
            println(std.fmt.char_to_digit(65, 16))
            println(std.fmt.char_to_digit(48, 10))
            println(std.fmt.char_to_digit(97, 16))
            println(std.fmt.char_to_digit(70, 10))
            // ---- padding / alignment ----
            println(std.fmt.pad_needed(3, 10))
            println(std.fmt.pad_needed(12, 5))
            println(std.fmt.center_left_pad(4, 10))
            println(std.fmt.center_right_pad(4, 10))
            println(std.fmt.center_left_pad(12, 4))
            println(std.fmt.align_pad(4, 10, 0))
            println(std.fmt.align_pad(4, 10, 1))
            println(std.fmt.align_pad(4, 10, 2))
            println(std.fmt.repeat_count(3, 10, 2))
            println(std.fmt.repeat_count(12, 4, 3))
            // ---- human-readable bytes ----
            println(std.fmt.bytes_to_kib_ceil(0))
            println(std.fmt.bytes_to_kib_ceil(1024))
            println(std.fmt.bytes_to_kib_ceil(1025))
            println(std.fmt.bytes_to_human_unit(1023))
            println(std.fmt.bytes_to_human_unit(1024))
            println(std.fmt.bytes_to_human_unit(1500000))
            println(std.fmt.bytes_to_human_exp(1500000))
            println(std.fmt.bytes_to_human_value(1500000))
            println(std.fmt.bytes_to_human_value(1048576))
            // ---- thousands grouping ----
            println(std.fmt.thousands_sep_count(123))
            println(std.fmt.thousands_sep_count(1234))
            println(std.fmt.thousands_sep_count(123456789))
            println(std.fmt.thousands_leading_group(123))
            println(std.fmt.thousands_leading_group(1234))
            println(std.fmt.thousands_leading_group(12345))
            println(std.fmt.thousands_leading_group(-9876543))
            // ---- float exponents ----
            println(std.fmt.float_sci_exp(150.0))
            println(std.fmt.float_sci_exp(0.005))
            println(std.fmt.float_sci_exp(1234567.0))
            println(std.fmt.float_sci_exp(0.0))
            println(std.fmt.float_eng_exp(150.0))
            println(std.fmt.float_eng_exp(0.005))
            println(std.fmt.float_eng_exp(1234567.0))
            println(std.fmt.float_eng_exp(0.0))
            // ---- radix char count / max value ----
            println(std.fmt.int_radix_char_count(-255, 16))
            println(std.fmt.int_radix_char_count(255, 16))
            println(std.fmt.int_radix_char_count(8, 2))
            println(std.fmt.int_radix_char_count(0, 10))
            println(std.fmt.max_int_digits(10, 3))
            println(std.fmt.max_int_digits(16, 2))
            println(std.fmt.max_int_digits(10, 0))
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "std_fmt_expanded");
    assert_eq!(code, 0, "fmt module program exited non-zero");
    let expected = "5\n1\n6\n2\n1\n4\n1\n3\n1\n3\n1\n1\n\
                    57\n97\n122\n10\n0\n10\n-1\n\
                    7\n0\n3\n3\n0\n0\n6\n3\n4\n0\n\
                    0\n1\n2\n0\n1\n2\n2\n1\n1\n\
                    0\n1\n2\n3\n1\n2\n1\n\
                    2\n-3\n6\n0\n0\n-3\n6\n0\n\
                    3\n2\n4\n1\n999\n255\n0\n";
    assert_eq!(stdout, expected, "std.fmt expanded module output diverged");
}

#[test]
fn test_std_stats_expanded_module() {
    let src = r#"
        fn main() -> int {
            let data = [2, 4, 4, 4, 5, 5, 7, 9]
            let a = [1, 2, 3, 4, 5]
            let b = [2, 4, 6, 8, 10]
            let h = [1, 1, 2]
            let r2 = [2, 2]
            let ss = [1, 2, 3]

            // ---- existing ----
            println(std.stats.mean_f64(&data))
            println(std.stats.variance_f64(&data))
            println(std.stats.median_sorted(&data))
            println(std.stats.range_span(&data))
            // ---- basic moments / dispersion ----
            println(std.stats.sum(&data))
            println(std.stats.min_of(&data))
            println(std.stats.max_of(&data))
            println(std.stats.stddev_f64(&data))
            println(std.stats.midrange_f64(&data))
            println(std.stats.sum_squares_f64(&ss))
            println(std.stats.rms_f64(&r2))
            println(std.stats.harmonic_mean_f64(&h))
            // ---- higher moments ----
            println(std.stats.skewness_f64(&data))
            println(std.stats.kurtosis_f64(&data))
            // ---- percentiles / quartiles ----
            println(std.stats.percentile_sorted(&data, 50))
            println(std.stats.quartile_q1_sorted(&data))
            println(std.stats.quartile_q3_sorted(&data))
            println(std.stats.iqr_sorted(&data))
            // ---- correlation ----
            println(std.stats.coefficient_of_variation(&data))
            println(std.stats.covariance_f64(&a, &b))
            println(std.stats.pearson_r(&a, &b) > 0.999 and std.stats.pearson_r(&a, &b) < 1.001)
            println(std.stats.zscore(&data, 9))
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "std_stats_expanded");
    assert_eq!(code, 0, "stats module program exited non-zero");
    let expected = "5.0\n4.0\n4.5\n7\n\
                    40\n2\n9\n2.0\n5.5\n14.0\n2.0\n1.2\n\
                    0.65625\n-0.21875\n\
                    4.5\n4.0\n5.5\n1.5\n\
                    0.4\n4.0\ntrue\n2.0\n";
    assert_eq!(stdout, expected, "std.stats expanded module output diverged");
}

#[test]
fn test_std_path_expanded_module() {
    let src = r#"
        fn main() -> int {
            // ---- existing ----
            println(std.path.is_sep(47))
            println(std.path.is_absolute("/abs"))
            println(std.path.basename("foo/bar.txt"))
            println(std.path.dirname("foo/bar.txt"))
            println(std.path.extension("foo/bar.txt"))
            // ---- filename / extension helpers ----
            println(std.path.filename("foo/bar.txt"))
            println(std.path.strip_extension("foo/bar.txt"))
            println(std.path.has_extension("foo/bar.txt"))
            println(std.path.extension_index("foo/bar.txt"))
            println(std.path.last_index_of_sep("foo/bar.txt"))
            println(std.path.has_trailing_sep("foo/bar.txt/"))
            println(std.path.is_hidden(".gitignore"))
            println(std.path.depth("a/b/c"))
            // ---- ordering / prefix ----
            println(std.path.common_prefix("/usr/bin", "/usr/lib"))
            println(std.path.compare_order("/usr/bin", "/usr/lib"))
            println(std.path.leading_sep_count("//a"))
            println(std.path.is_root("/"))
            // ---- extra cases ----
            println(std.path.is_absolute("C:/x"))
            println(std.path.is_root("C:/"))
            println(std.path.filename(".gitignore"))
            println(std.path.strip_extension("archive.tar.gz"))
            println(std.path.has_extension(".gitignore"))
            println(std.path.is_hidden("foo/bar"))
            println(std.path.compare_order("a", "a"))
            println(std.path.common_prefix("abc", "abc"))
            println(std.path.depth("/a/b"))
            println(std.path.is_root("/home"))
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "std_path_expanded");
    assert_eq!(code, 0, "path module program exited non-zero");
    let expected = "true\ntrue\nbar.txt\nfoo\ntxt\n\
                    bar\nfoo/bar\ntrue\n7\n3\n\
                    true\ntrue\n2\n\
                    /usr/\n-1\n2\ntrue\n\
                    true\ntrue\n.gitignore\narchive.tar\nfalse\nfalse\n0\nabc\n2\nfalse\n";
    assert_eq!(stdout, expected, "std.path expanded module output diverged");
}

#[test]
fn test_std_color_expanded_module() {
    let src = r#"
        fn main() -> int {
            // ---- existing ----
            println(std.color.pack_rgba(18, 52, 86, 120))
            println(std.color.r(std.color.pack_rgba(18, 52, 86, 120)))
            println(std.color.g(std.color.pack_rgba(18, 52, 86, 120)))
            println(std.color.b(std.color.pack_rgba(18, 52, 86, 120)))
            println(std.color.a(std.color.pack_rgba(18, 52, 86, 120)))
            println(std.color.luma_bt709(255, 255, 255))
            println(std.color.lerp_channel(0, 255, 128))
            // ---- construction / luminance ----
            println(std.color.from_rgb(10, 20, 30))
            println(std.color.luminance(std.color.from_rgb(255, 255, 255)))
            // ---- blending / interpolation ----
            println(std.color.lerp(std.color.from_rgb(255, 0, 0), std.color.from_rgb(0, 0, 255), 128))
            println(std.color.blend_over(std.color.pack_rgba(255, 0, 0, 128), std.color.from_rgb(0, 0, 255)))
            // ---- alpha helpers ----
            println(std.color.with_alpha(std.color.pack_rgba(1, 2, 3, 4), 200))
            println(std.color.without_alpha(std.color.pack_rgba(1, 2, 3, 4)))
            println(std.color.is_opaque(std.color.pack_rgba(1, 2, 3, 255)))
            println(std.color.is_transparent(std.color.pack_rgba(1, 2, 3, 0)))
            println(std.color.is_opaque(std.color.pack_rgba(1, 2, 3, 128)))
            println(std.color.is_transparent(std.color.pack_rgba(1, 2, 3, 255)))
            // ---- transforms ----
            println(std.color.invert(std.color.pack_rgba(10, 20, 30, 40)))
            println(std.color.grayscale(std.color.from_rgb(255, 0, 0)))
            println(std.color.adjust_brightness(std.color.pack_rgba(100, 150, 200, 255), 30))
            println(std.color.adjust_brightness(std.color.pack_rgba(250, 10, 10, 255), 20))
            println(std.color.premultiply(std.color.pack_rgba(255, 255, 255, 128)))
            // ---- HSL conversion ----
            println(std.color.hsl_to_rgb(0, 1.0, 0.5))
            println(std.color.hsl_to_rgb(120, 1.0, 0.5))
            println(std.color.hsl_to_rgb(240, 1.0, 0.5))
            println(std.color.hsl_to_rgb(0, 0.0, 0.5))
            println(std.color.hsl_to_rgb(0, 1.0, 0.25))
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "std_color_expanded");
    assert_eq!(code, 0, "color module program exited non-zero");
    let expected = "305419896\n18\n52\n86\n120\n255\n128\n\
                    169090815\n255\n\
                    2130739455\n2147516415\n\
                    16909256\n16909311\ntrue\ntrue\nfalse\nfalse\n\
                    4125876520\n909522687\n2192893695\n4280164095\n2155905152\n\
                    4278190335\n16711935\n65535\n2139062271\n2130706687\n";
    assert_eq!(stdout, expected, "std.color expanded module output diverged");
}

#[test]
fn test_std_hash_expanded_module() {
    let src = r#"
        fn main() -> int {
            // ---- CRC-32 (IEEE 802.3) ----
            println(std.hash.crc32_str("123456789"))
            println(std.hash.crc32_str("hello"))
            // ---- CRC-32C (Castagnoli) ----
            println(std.hash.crc32c_str("123456789"))
            println(std.hash.crc32c_str("hello"))
            // ---- FNV-1a ----
            println(std.hash.fnv1a64_str("hello"))
            println(std.hash.fnv1a64_str(""))
            println(std.hash.fnv1a32_str("hello"))
            println(std.hash.fnv1a32_str(""))
            // ---- maphash64 (accumulate + murmur3 finalizer) ----
            println(std.hash.maphash64_str("hello"))
            println(std.hash.maphash64_str(""))
            // ---- xor_fold64 (64 -> 32 bit fold) ----
            println(std.hash.xor_fold64(0x123456789ABCDEF0))
            println(std.hash.xor_fold64(-1))
            println(std.hash.xor_fold64(0))
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "std_hash_expanded");
    assert_eq!(code, 0, "hash module program exited non-zero");
    let expected = "3421780262\n907060870\n\
                    3808858755\n2591144780\n\
                    -6615550055289275125\n-3750763034362895579\n\
                    1335831723\n2166136261\n\
                    8955554101386185020\n0\n\
                    2290649224\n0\n0\n";
    assert_eq!(stdout, expected, "std.hash expanded module output diverged");
}

#[test]
fn test_std_dsp_expanded_module() {
    let src = r#"
        fn main() -> int {
            // ---- Filters ----
            println(std.dsp.ema_step(0.0, 1.0, 0.5))
            println(std.dsp.ema_step(1.0, 0.0, 0.25))
            println(std.dsp.biquad_step(1.0, 1.0, 2.0, 1.0, -1.5, 0.5, 0.0, 0.0, 0.0, 0.0))
            println(std.dsp.dc_block_step(0.5, 0.2, 0.8, 0.9))
            // ---- Window functions ----
            println(std.dsp.hann_window(0, 8))
            println(std.dsp.hann_window(4, 8))
            println(std.dsp.hamming_window(0, 8))
            println(std.dsp.hamming_window(7, 8))
            println(std.dsp.blackman_window(0, 8))
            println(std.dsp.blackman_window(4, 8))
            println(std.dsp.rect_window(3, 8))
            println(std.dsp.triangular_window(0, 8))
            println(std.dsp.triangular_window(4, 8))
            // ---- Goertzel resonator ----
            println(std.dsp.goertzel_step(1.0, 1.5, 0.5, 0.25))
            println(std.dsp.goertzel_coeff(1, 8))
            println(std.dsp.goertzel_coeff(3, 8))
            println(std.dsp.goertzel_coeff(4, 8))
            // ---- Distortion / nonlinear ----
            println(std.dsp.soft_clip(0.5))
            println(std.dsp.soft_clip(2.0))
            println(std.dsp.soft_clip(-2.0))
            println(std.dsp.tanh_approx(0.0))
            println(std.dsp.tanh_approx(1.0))
            println(std.dsp.tanh_approx(-1.0))
            println(std.dsp.tanh_approx(5.0))
            println(std.dsp.hard_clip(2.0, 1.0))
            println(std.dsp.hard_clip(-2.0, 1.0))
            println(std.dsp.hard_clip(0.5, 1.0))
            // ---- Conversion ----
            println(std.dsp.db_to_linear(0.0))
            println(std.dsp.db_to_linear(6.0))
            println(std.dsp.db_to_linear(-6.0))
            println(std.dsp.linear_to_db(1.0))
            println(std.dsp.linear_to_db(2.0))
            println(std.dsp.linear_to_db(0.5))
            println(std.dsp.midi_to_freq(69))
            println(std.dsp.midi_to_freq(60))
            println(std.dsp.midi_to_freq(81))
            // ---- Metering ----
            println(std.dsp.rms_step(0.0, 1.0, 1))
            println(std.dsp.rms_step(0.0, 1.0, 4))
            println(std.dsp.rms_step(3.0, 4.0, 2))
            println(std.dsp.peak_hold(0.0, 0.5))
            println(std.dsp.peak_hold(0.5, 0.3))
            println(std.dsp.peak_hold(0.5, -0.7))
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "std_dsp_expanded");
    assert_eq!(code, 0, "dsp module program exited non-zero");
    let expected = "0.5\n0.75\n1.0\n1.07\n\
                    0.000078\n0.950481\n0.080072\n0.080072\n0.000066\n0.92036\n1.0\n0.0\n0.857143\n\
                    1.5\n1.414213\n-1.414213\n-1.999686\n\
                    0.481481\n1.0\n-1.0\n0.0\n0.761583\n-0.761577\n0.999902\n\
                    1.0\n-1.0\n0.5\n\
                    1.0\n1.995262\n0.501187\n0.0\n6.0206\n-6.0206\n\
                    440.0\n261.625587\n879.999733\n\
                    1.0\n0.5\n3.082207\n0.5\n0.5\n0.7\n";
    assert_eq!(stdout, expected, "std.dsp expanded module output diverged");
}

fn test_std_rand_expanded_module() {
    let src = r#"
        fn main() -> int {
            // ---- Existing primitives ----
            println(std.rand.xorshift64star(88172645463325252))
            println(std.rand.xorshift64star(42))
            println(std.rand.pcg32_step(42, 540611))
            println(std.rand.pcg32_output(1))
            println(std.rand.wang_hash64(0))
            println(std.rand.wang_hash64(123))
            // ---- 32-bit primitives ----
            println(std.rand.mulberry32(0))
            println(std.rand.mulberry32(1))
            println(std.rand.mulberry32(12345))
            println(std.rand.wang_hash32(0))
            println(std.rand.wang_hash32(123))
            // ---- Draw helpers ----
            println(std.rand.next_bool(0))
            println(std.rand.next_bool(1))
            println(std.rand.next_bool(2))
            println(std.rand.next_u32(0))
            println(std.rand.next_u32(1))
            println(std.rand.next_float01(0))
            println(std.rand.next_float01(1))
            println(std.rand.reseed(42))
            println(std.rand.next_int_range(0, 10, 20))
            println(std.rand.next_int_range(5, 0, 1))
            println(std.rand.next_int_range(7, 0, 0))
            println(std.rand.pick_index(0, 7))
            println(std.rand.pick_index(3, 5))
            println(std.rand.chance(0, 0.5))
            println(std.rand.chance(1, 0.5))
            println(std.rand.sample_two(0, 10, 20))
            println(std.rand.sample_two(2, 10, 20))
            // ---- Mutating slice helpers ----
            let mut arr = [0, 0, 0, 0]
            std.rand.fill_slice(&mut arr, 0)
            println(arr[0])
            println(arr[1])
            println(arr[2])
            println(arr[3])
            let mut sh = [10, 20, 30, 40, 50]
            std.rand.shuffle_slice(&mut sh, 42)
            println(sh[0])
            println(sh[1])
            println(sh[2])
            println(sh[3])
            println(sh[4])
            return 0
        }
        "#;
    let (code, stdout) = compile_and_run_linux(src, "std_rand_expanded");
    assert_eq!(code, 0, "rand module program exited non-zero");
    let expected = "-1826313096650830037\n6255019084209693600\n9039304369632124197\n0\n8633297058295171728\n2085723870385664770\n3150886013\n1682680148\n101505506\n3604841764\n3346369443\n1\n1\n0\n2065550767\n359774081\n0.979465\n0.379846\n5581399165500443861\n13\n0\n0\n0\n3\n0\n1\n10\n20\n2152535661182045615\n2363307550280103809\n5337932413640079118\n2092789425003139053\n10\n40\n30\n50\n20\n";
    assert_eq!(stdout, expected, "std.rand expanded module output diverged");
}

#[path = "support/windows_pe.rs"]
mod windows_pe;
// Test-only reference, independent of the emitter's chosen runtime offsets.
#[path = "../src/windows_directory_x86.rs"]
mod windows_directory_x86;

fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}

fn check_windows_read_dir(pe: &[u8]) {
    let (text_rva, file, size) = windows_pe::section(pe, b".text");
    let text = &pe[file..file + size];
    let iat = windows_pe::imports(pe);
    let data = windows_pe::section(pe, b".data").0;
    let (expected, imports, bss) = windows_directory_x86::helper("__rt_host_read_dir");
    let relocs: Vec<_> = imports.into_iter().map(|(p, imp)| {
        let (name, rva) = &iat[imp as usize];
        assert_eq!(name, &format!("{imp:?}"), "wrong import at helper+{p:#x}");
        (p, *rva)
    }).chain(bss.into_iter().map(|(p, off)| (p, data + off))).collect();

    // Locate the unique unrelocated prefix, then validate every RIP-relative
    // operand before normalizing it to the zero placeholder in the template.
    let prefix = relocs.iter().map(|&(p, _)| p).min().unwrap();
    let mut matches = text.windows(prefix).enumerate()
        .filter(|(_, w)| *w == &expected[..prefix]);
    let (start, _) = matches.next().expect("missing __rt_host_read_dir in PE .text");
    assert!(matches.next().is_none(), "ambiguous __rt_host_read_dir");
    let raw = &text[start..start + expected.len()];
    let mut actual = raw.to_vec();
    for (p, target) in relocs {
        let disp = windows_pe::u32_at(raw, p) as i32;
        assert_eq!((text_rva + start + p + 4) as i64 + i64::from(disp), target as i64);
        actual[p..p + 4].fill(0);
    }
    eprintln!("__rt_host_read_dir .text+{start:#x} size={} fnv1a64={:016x} normalized={:016x} expected={:016x}",
        raw.len(), fnv1a64(raw), fnv1a64(&actual), fnv1a64(&expected));
    assert!(actual == expected, "PE __rt_host_read_dir differs from the generated helper");
}

#[test]
fn test_std_fs_dir_dot_chunks_and_conversion_errors() {
    let src = r#"
        fn main() -> int {
            let mut buf: [u8; 32] = [u8(90); 32]
            comptime if @target_os() == "windows" {
                let fd = host_open_dir(".")
                assert(fd >= 0)
                let n = host_read_dir(fd, &mut buf)
                if n < 0 {
                    assert(host_read_dir(fd, &mut buf) == n)
                    for i in 0..32 { assert(buf[i] == 90) }
                    println("latched")
                    return host_close(fd)
                }
                assert(n == 28 and buf[4] == 28 and buf[12] == 4)
                assert(bytes_as_str((&buf).slice(0, 4)) == "GWD1")
                assert(bytes_as_str((&buf).slice(24, n)) == "..я")
                assert(host_read_dir(fd, &mut buf) == 0)
                assert(host_close(fd) == 0)
            }
            // On Linux each dot entry can fill a separate getdents64 chunk.
            println(std.fs.dir_count(".", &mut buf))
            return 0
        }
    "#;
    let (code, stdout) = compile_and_run_host(src, "std_fs_dir", |path, artifact| {
        let dir = path.with_extension("dir");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("..я"), []).unwrap();
        let run = |exe: &Path| Command::new(exe).current_dir(&dir).output().unwrap();
        let output = run(path);
        if cfg!(windows) {
            // Fail the length query and the conversion separately, only in copies.
            for site in 0..2 {
                let mut bytes = artifact.bytes.clone();
                windows_pe::refuse_calls(&mut bytes, "WideCharToMultiByte", &[site]);
                let copy = path.with_extension(format!("fail{site}.exe"));
                std::fs::write(&copy, bytes).unwrap();
                let failed = run(&copy);
                let _ = std::fs::remove_file(copy);
                assert!(failed.status.success(), "conversion site {site}: {failed:?}");
                assert_eq!(failed.stdout, b"latched\n");
            }
        } else {
            check_windows_read_dir(&compile_source(src, TargetOs::WindowsX86_64).unwrap().bytes);
        }
        std::fs::remove_file(dir.join("..я")).unwrap();
        std::fs::remove_dir(dir).unwrap();
        output
    });
    assert_eq!(code, 0);
    assert_eq!(stdout, "1\n");
}

#[test]
fn test_std_fs_expanded_module() {
    let src = r#"
        fn main() -> int {
            // ---- constants (comptime) ----
            println(std.fs.O_RDONLY)
            println(std.fs.O_WRONLY)
            println(std.fs.SEEK_SET)
            println(std.fs.SEEK_CUR)
            println(std.fs.SEEK_END)
            println(std.fs.REMOVE_FILE)
            println(std.fs.REMOVE_DIR)
            println(std.fs.FT_UNKNOWN)
            println(std.fs.FT_FIFO)
            println(std.fs.FT_CHAR_DEV)
            println(std.fs.FT_DIR)
            println(std.fs.FT_BLOCK_DEV)
            println(std.fs.FT_REG_FILE)
            println(std.fs.FT_SYMLINK)
            println(std.fs.FT_SOCKET)
            println(std.fs.S_IFMT)
            println(std.fs.S_IFREG)
            println(std.fs.S_IFDIR)
            println(std.fs.S_IFLNK)
            println(std.fs.S_IFIFO)
            println(std.fs.S_IFCHR)
            println(std.fs.S_IFBLK)
            println(std.fs.S_IFSOCK)
            // ---- mode helpers (pure, fixed values) ----
            println(std.fs.mode_has_bits(448, 448))
            println(std.fs.mode_has_bits(448, 292))
            println(std.fs.mode_is_readable(448))
            println(std.fs.mode_is_writable(448))
            println(std.fs.mode_is_executable(448))
            println(std.fs.mode_is_readable(0))
            println(std.fs.mode_is_writable(0))
            println(std.fs.mode_is_executable(0))
            // ---- setup: clean + create dir/files ----
            let dir = "/tmp/golda_fs_it_test"
            std.fs.remove("/tmp/golda_fs_it_test/a.txt", std.fs.REMOVE_FILE)
            std.fs.remove("/tmp/golda_fs_it_test/b.txt", std.fs.REMOVE_FILE)
            std.fs.remove("/tmp/golda_fs_it_test/c.txt", std.fs.REMOVE_FILE)
            std.fs.remove("/tmp/golda_fs_it_test/d.txt", std.fs.REMOVE_FILE)
            std.fs.remove("/tmp/golda_fs_it_test/e.txt", std.fs.REMOVE_FILE)
            std.fs.remove("/tmp/golda_fs_it_test/nope.txt", std.fs.REMOVE_FILE)
            std.fs.remove(dir, std.fs.REMOVE_DIR)
            std.fs.mkdir(dir, 448)
            std.fs.write_text("/tmp/golda_fs_it_test/a.txt", "hello\nworld\n")
            std.fs.write_text("/tmp/golda_fs_it_test/b.txt", "alpha\nbeta\n")
            std.fs.write_text("/tmp/golda_fs_it_test/c.txt", "x")
            // ---- path info ----
            println(std.fs.exists("/tmp/golda_fs_it_test/a.txt"))
            println(std.fs.exists("/tmp/golda_fs_it_test/nope.txt"))
            println(std.fs.size("/tmp/golda_fs_it_test/a.txt"))
            println(std.fs.size("/tmp/golda_fs_it_test/c.txt"))
            // ---- read_text ----
            let mut rbuf: [u8; 64] = [u8(0); 64]
            let txt = std.fs.read_text("/tmp/golda_fs_it_test/a.txt", &mut rbuf)
            println(txt)
            // ---- stat decoders (cross-platform; platform-varying fields via >= 0) ----
            let mut sbuf: [u8; 144] = [u8(0); 144]
            std.fs.lstat("/tmp/golda_fs_it_test/a.txt", &mut sbuf)
            println(std.fs.stat_size(&sbuf))
            println(std.fs.stat_is_file(&sbuf))
            println(std.fs.stat_is_dir(&sbuf))
            println(std.fs.stat_type(&sbuf))
            println(std.fs.stat_is_fifo(&sbuf))
            println(std.fs.stat_is_char_dev(&sbuf))
            println(std.fs.stat_is_block_dev(&sbuf))
            println(std.fs.stat_is_socket(&sbuf))
            println(std.fs.stat_is_unknown(&sbuf))
            println(std.fs.stat_dev(&sbuf) >= 0)
            println(std.fs.stat_rdev(&sbuf) >= 0)
            println(std.fs.stat_blksize(&sbuf) >= 0)
            println(std.fs.stat_blocks(&sbuf) >= 0)
            println(std.fs.stat_atime(&sbuf) >= 0)
            println(std.fs.stat_mtime(&sbuf) >= 0)
            println(std.fs.stat_ctime(&sbuf) >= 0)
            println(std.fs.stat_permissions(&sbuf) >= 0)
            println(std.fs.stat_inode(&sbuf) >= 0)
            println(std.fs.stat_links(&sbuf) >= 0)
            println(std.fs.stat_uid(&sbuf) >= 0)
            println(std.fs.stat_gid(&sbuf) >= 0)
            std.fs.lstat(dir, &mut sbuf)
            println(std.fs.stat_is_dir(&sbuf))
            println(std.fs.stat_is_file(&sbuf))
            println(std.fs.stat_type(&sbuf))
            // ---- file-type convenience ----
            println(std.fs.is_file("/tmp/golda_fs_it_test/a.txt", &mut sbuf))
            println(std.fs.is_dir("/tmp/golda_fs_it_test/a.txt", &mut sbuf))
            println(std.fs.is_symlink("/tmp/golda_fs_it_test/a.txt", &mut sbuf))
            println(std.fs.file_type("/tmp/golda_fs_it_test/a.txt", &mut sbuf))
            println(std.fs.is_file(dir, &mut sbuf))
            println(std.fs.is_dir(dir, &mut sbuf))
            println(std.fs.is_symlink(dir, &mut sbuf))
            println(std.fs.file_type(dir, &mut sbuf))
            // ---- combined lstat wrappers ----
            println(std.fs.lstat_size("/tmp/golda_fs_it_test/a.txt", &mut sbuf))
            println(std.fs.lstat_type("/tmp/golda_fs_it_test/a.txt", &mut sbuf))
            println(std.fs.lstat_is_file("/tmp/golda_fs_it_test/a.txt", &mut sbuf))
            println(std.fs.lstat_is_dir("/tmp/golda_fs_it_test/a.txt", &mut sbuf))
            println(std.fs.lstat_is_symlink("/tmp/golda_fs_it_test/a.txt", &mut sbuf))
            println(std.fs.lstat_is_dir(dir, &mut sbuf))
            // ---- combined fstat wrappers ----
            let fd_a = std.fs.open("/tmp/golda_fs_it_test/a.txt", std.fs.O_RDONLY)
            println(std.fs.fstat_size(fd_a, &mut sbuf))
            println(std.fs.fstat_type(fd_a, &mut sbuf))
            println(std.fs.fstat_is_file(fd_a, &mut sbuf))
            println(std.fs.fstat_is_dir(fd_a, &mut sbuf))
            println(std.fs.fstat_is_symlink(fd_a, &mut sbuf))
            std.fs.close(fd_a)
            // ---- seek helpers ----
            let fd_s = std.fs.open("/tmp/golda_fs_it_test/a.txt", std.fs.O_RDONLY)
            let mut sbuf2: [u8; 32] = [u8(0); 32]
            println(std.fs.tell(fd_s))
            println(std.fs.seek_end(fd_s, 0))
            println(std.fs.tell(fd_s))
            println(std.fs.seek_start(fd_s, 6))
            println(std.fs.tell(fd_s))
            println(std.fs.read_n(fd_s, &mut sbuf2, 5))
            println(std.fs.tell(fd_s))
            println(std.fs.seek_cur(fd_s, 1))
            println(std.fs.seek_start(fd_s, 0))
            println(std.fs.read_all(fd_s, &mut sbuf2))
            std.fs.close(fd_s)
            // ---- text helpers ----
            println(std.fs.read_line("/tmp/golda_fs_it_test/a.txt", &mut rbuf))
            println(std.fs.count_lines("/tmp/golda_fs_it_test/a.txt", &mut rbuf))
            println(std.fs.read_line("/tmp/golda_fs_it_test/b.txt", &mut rbuf))
            println(std.fs.count_lines("/tmp/golda_fs_it_test/b.txt", &mut rbuf))
            // ---- copy_file ----
            println(std.fs.copy_file("/tmp/golda_fs_it_test/a.txt", "/tmp/golda_fs_it_test/d.txt", &mut rbuf))
            println(std.fs.exists("/tmp/golda_fs_it_test/d.txt"))
            println(std.fs.size("/tmp/golda_fs_it_test/d.txt"))
            let txt_d = std.fs.read_text("/tmp/golda_fs_it_test/d.txt", &mut rbuf)
            println(txt_d)
            // ---- append_bytes ----
            let mut abuf: [u8; 4] = [u8(33); 4]
            println(std.fs.append_bytes("/tmp/golda_fs_it_test/c.txt", &abuf))
            println(std.fs.size("/tmp/golda_fs_it_test/c.txt"))
            let txt_c = std.fs.read_text("/tmp/golda_fs_it_test/c.txt", &mut rbuf)
            println(txt_c)
            // ---- binary little-endian roundtrip ----
            let fd_e = std.fs.create("/tmp/golda_fs_it_test/e.txt")
            let mut bbuf: [u8; 16] = [u8(0); 16]
            println(std.fs.write_u16(fd_e, 48879, &mut bbuf))
            println(std.fs.write_u32(fd_e, 3735928559, &mut bbuf))
            println(std.fs.write_u64(fd_e, 81985529216486895, &mut bbuf))
            std.fs.close(fd_e)
            let fd_r = std.fs.open("/tmp/golda_fs_it_test/e.txt", std.fs.O_RDONLY)
            println(std.fs.read_u16(fd_r, &mut bbuf))
            println(std.fs.read_u32(fd_r, &mut bbuf))
            println(std.fs.read_u64(fd_r, &mut bbuf))
            std.fs.close(fd_r)
            // ---- truncate_file ----
            println(std.fs.truncate_file("/tmp/golda_fs_it_test/d.txt", 5))
            println(std.fs.size("/tmp/golda_fs_it_test/d.txt"))
            let txt_t = std.fs.read_text("/tmp/golda_fs_it_test/d.txt", &mut rbuf)
            println(txt_t)
            // ---- directory helpers ----
            let mut dbuf0: [u8; 256] = [u8(0); 256]
            println(std.fs.dir_count(dir, &mut dbuf0))
            // ---- DirIter cursor (count of non-dot entries) ----
            let dfd = std.fs.open_dir(dir)
            let mut dbuf: [u8; 256] = [u8(0); 256]
            let mut dcount = 0
            let mut dmore = 1
            while dmore == 1 {
                let n = std.fs.dir_next(dfd, &mut dbuf)
                if n <= 0 { dmore = 0 } else { dcount = dcount + n }
            }
            println(dcount)
            std.fs.close(dfd)
            // ---- FileIter cursor: byte ----
            let fd_c = std.fs.open("/tmp/golda_fs_it_test/c.txt", std.fs.O_RDONLY)
            let mut bb2: [u8; 8] = [u8(0); 8]
            println(std.fs.file_next_byte(fd_c, &mut bb2))
            println(std.fs.file_next_byte(fd_c, &mut bb2))
            println(std.fs.file_next_byte(fd_c, &mut bb2))
            std.fs.close(fd_c)
            // ---- FileIter cursor: chunk ----
            let fd_a2 = std.fs.open("/tmp/golda_fs_it_test/a.txt", std.fs.O_RDONLY)
            let mut cbuf: [u8; 8] = [u8(0); 8]
            println(std.fs.file_next_chunk(fd_a2, &mut cbuf))
            println(std.fs.file_next_chunk(fd_a2, &mut cbuf))
            println(std.fs.file_next_chunk(fd_a2, &mut cbuf))
            std.fs.close(fd_a2)
            // ---- LineIter cursor ----
            let fd_l = std.fs.open("/tmp/golda_fs_it_test/a.txt", std.fs.O_RDONLY)
            let mut lbuf: [u8; 32] = [u8(0); 32]
            println(std.fs.line_next(fd_l, &mut lbuf))
            println(std.fs.line_next(fd_l, &mut lbuf))
            println(std.fs.line_next(fd_l, &mut lbuf))
            std.fs.close(fd_l)
            // ---- cleanup ----
            std.fs.remove("/tmp/golda_fs_it_test/a.txt", std.fs.REMOVE_FILE)
            std.fs.remove("/tmp/golda_fs_it_test/b.txt", std.fs.REMOVE_FILE)
            std.fs.remove("/tmp/golda_fs_it_test/c.txt", std.fs.REMOVE_FILE)
            std.fs.remove("/tmp/golda_fs_it_test/d.txt", std.fs.REMOVE_FILE)
            std.fs.remove("/tmp/golda_fs_it_test/e.txt", std.fs.REMOVE_FILE)
            std.fs.remove(dir, std.fs.REMOVE_DIR)
            return 0
        }
        "#;
    // Cross-platform temp dir: the program uses `/tmp/golda_fs_it_test` as a
    // path prefix, which only exists on Unix. Inject the host temp dir
    // (identity on Linux, real temp path on Windows) so file I/O works on
    // both platforms.
    let temp_base = std::env::temp_dir()
        .join("golda_fs_it_test")
        .to_string_lossy()
        .replace('\\', "/");
    let src = src.replace("/tmp/golda_fs_it_test", &temp_base);
    let (code, stdout) = compile_and_run_host(&src, "std_fs_expanded", |path, artifact| {
        eprintln!("target={:?} cpu={} tier={:?}", host_target(), artifact.cpu.profile_name, artifact.tier);
        assert!(path.is_absolute());
        assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
        assert_eq!(path.extension().unwrap(), host_bin_ext());
        let inspect = |stage: &str| {
            let bytes = std::fs::read(path).expect("read compiled program");
            eprintln!("{stage}: {} size={} fnv1a64={:016x}", path.display(), bytes.len(), fnv1a64(&bytes));
            assert!(bytes == artifact.bytes, "{stage}: executable differs from compiler output");
            bytes
        };
        let before = inspect("before");
        if host_target() == TargetOs::WindowsX86_64 {
            check_windows_read_dir(&before);
        }
        let output = exec_bin_retry_etxtbsy(path);
        inspect("after");
        output
    });
    if code != 0 {
        eprintln!("=== CAPTURED STDOUT (code={}) ===", code);
        eprint!("{}", stdout);
        eprintln!("=== END CAPTURED STDOUT ===");
    }
    assert_eq!(code, 0, "fs module program exited non-zero");
    let expected = "0\n1\n0\n1\n2\n0\n1\n0\n1\n2\n4\n6\n8\n10\n12\n61440\n32768\n16384\n40960\n4096\n8192\n24576\n49152\ntrue\nfalse\ntrue\ntrue\ntrue\nfalse\nfalse\nfalse\ntrue\nfalse\n12\n1\nhello\nworld\n\n12\ntrue\nfalse\n8\nfalse\nfalse\nfalse\nfalse\nfalse\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\nfalse\n4\ntrue\nfalse\nfalse\n8\nfalse\ntrue\nfalse\n4\n12\n8\ntrue\nfalse\nfalse\ntrue\n12\n8\ntrue\nfalse\nfalse\n0\n12\n12\n6\n6\n5\n11\n12\n0\n12\nhello\n2\nalpha\n2\n12\ntrue\n12\nhello\nworld\n\n4\n5\nx!!!!\n2\n4\n8\n48879\n3735928559\n81985529216486895\n0\n5\nhello\n5\n5\n120\n33\n33\n8\n4\n0\n5\n5\n-1\n";
    assert_eq!(stdout, expected, "std.fs expanded module output diverged");
}
