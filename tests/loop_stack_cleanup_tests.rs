#![cfg(all(any(target_os = "linux", target_os = "windows"), target_arch = "x86_64"))]

use golda::ast::{OptTier, TargetOs};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn native_target() -> TargetOs {
    if cfg!(windows) { TargetOs::WindowsX86_64 } else { TargetOs::LinuxX86_64 }
}

fn executable_path(label: &str) -> std::path::PathBuf {
    static NEXT_PATH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let sequence = NEXT_PATH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("golda_loop_stack_{label}_{}_{sequence}.{}", std::process::id(), if cfg!(windows) { "exe" } else { "bin" }))
}

fn make_executable(path: &std::path::Path) {
    #[cfg(unix)]
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    #[cfg(not(unix))]
    let _ = path;
}

fn run(source: &str, label: &str, expected: i32) {
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(source, native_target(), Default::default(), tier, None)
            .unwrap_or_else(|e| panic!("{label} {tier:?}: {} {}", e.code, e.title));
        let path = executable_path(label);
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(expected), "{label} {tier:?} {:?}", output.status);
    }
}

#[test]
fn return_from_nested_dynamic_ranges_cleans_all_bounds() {
    let src = "fn f(n: int) -> int { for i in 0..(n + 1) { for j in 0..(n + 2) { if j == 0 { return i + j + 7 } } } return 2 } fn main() -> int { return f(3) }";
    run(src, "nested_return", 7);
}

#[test]
fn break_continue_and_normal_exit_clean_only_their_own_bounds() {
    let src = "fn f(n: int) -> int { let mut z = 0; for i in 0..(n + 1) { for j in 0..(n + 2) { if j == 0 { continue } z += 1; break } if i == 2 { break } } return z } fn main() -> int { return f(5) }";
    run(src, "break_continue", 3);
}

#[test]
fn recursive_return_from_dynamic_range_restores_stack() {
    let src = "fn f(n: int) -> int { for i in 0..(n + 1) { if n > 0 { return f(n - 1) } return 7 } return 0 } fn main() -> int { return f(5000) }";
    run(src, "tail_return", 7);
}

#[test]
fn sir_tail_call_from_dynamic_range_unwinds_saved_bound() {
    use golda::ast::{SirExpr, SirStmt};
    let src = "fn f(n: int) -> int { for i in 0..(n + 1) { if n > 0 { return f(n - 1) } return 7 } return 0 } fn main() -> int { return f(@black_box(1000000)) }";
    let mut program = golda::frontend::SinglePassCompiler::new(src, native_target()).compile_unoptimized().unwrap();
    let function = program.funcs.iter_mut().find(|f| f.name == "f").unwrap();
    let SirStmt::ForRange { body, .. } = &mut function.body[0] else { panic!("expected range") };
    let SirStmt::If { then_body, .. } = &mut body[0] else { panic!("expected if") };
    let old = std::mem::replace(&mut then_body[0], SirStmt::Return(None));
    let SirStmt::Return(Some(SirExpr::Call { func_name, args })) = old else { panic!("expected recursive call") };
    assert_eq!(func_name, "f");
    then_body[0] = SirStmt::TailCallSelf { args };
    let bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary(&program, native_target()).unwrap();
    let path = executable_path("sir_tail");
    std::fs::write(&path, bytes).unwrap();
    make_executable(&path);
    let output = std::process::Command::new(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(output.status.code(), Some(7), "{:?}", output.status);
}

#[test]
fn cfg_return_inside_dynamic_range_unwinds_saved_bound() {
    use golda::ast::{SirCfgBlock, SirCfgTerm, SirExpr, SirStmt};
    let src = "fn f(n: int) -> int { for i in 0..(n + 1) { return i } return 0 } fn main() -> int { return f(@black_box(3)) }";
    let mut program = golda::frontend::SinglePassCompiler::new(src, native_target()).compile_unoptimized().unwrap();
    let function = program.funcs.iter_mut().find(|f| f.name == "f").unwrap();
    let SirStmt::ForRange { body, .. } = &mut function.body[0] else { panic!("expected range") };
    *body = vec![SirStmt::CfgGraph { entry: 0, blocks: vec![SirCfgBlock { id: 0, stmts: vec![], term: SirCfgTerm::Return(Some(SirExpr::Int(7))) }] }];
    let bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary(&program, native_target()).unwrap();
    let path = executable_path("cfg_return");
    std::fs::write(&path, bytes).unwrap();
    make_executable(&path);
    let output = std::process::Command::new(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(output.status.code(), Some(7), "{:?}", output.status);
}

#[test]
fn typed_range_bounds_with_effects_return_at_all_tiers() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { for i in @work(effect(x))..@work(effect(x + 2)) { return i } return 0 } fn main() -> int { return f(3) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("typed_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(4), "{tier:?} {:?}", output.status);
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n5\n", "{tier:?}");
    }
}

#[test]
fn typed_headers_after_let_execute_on_both_native_targets() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for (name, body, expected) in [
        ("typed_after_let_if", "let q = x + 2; if @work(x, q) > 10 { return 1 } return q", 5),
        ("typed_after_let_while", "let q = x + 2; while @work(x, q) > 0 { return q + 1 } return 0", 6),
        ("typed_after_let_for", "let q = x + 2; for i in @work(x, q)..@work(x, q) + 2 { return i } return 0", 8),
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(@black_box(3)) }}");
        run(&src, name, expected);
    }
}

#[test]
fn typed_statement_after_let_preserves_effect_order() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = effect(x); @work(x, effect(q + 1)); return q } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("typed_statement_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(3), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n", "{tier:?}");
    }
}

#[test]
fn typed_consecutive_statements_and_return_preserve_effect_order() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = effect(x); @work(x, effect(q + 1)); @work(x, effect(q + 2)); return @work(x, effect(q + 3)) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("typed_statements_return_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(9), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n5\n6\n", "{tier:?}");
    }
}

#[test]
fn typed_control_after_statements_preserves_effect_order() {
    let defs = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for (label, body, expected, stdout) in [
        ("typed_seq_if", "let q = effect(x); @work(x, effect(q + 1)); if @work(x, effect(q + 2)) > 0 { return q } return 0", 3, "3\n4\n5\n"),
        ("typed_seq_while", "let q = effect(x); @work(x, effect(q + 1)); while @work(x, effect(q + 2)) > 0 { return q } return 0", 3, "3\n4\n5\n"),
        ("typed_seq_newlines", "let q = effect(x); @work(x, effect(q + 1)) // first\n@work(x, effect(q + 2))\nif @work(x, effect(q + 3)) > 0 { return q } return 0", 3, "3\n4\n5\n6\n"),
        ("typed_seq_for", "let q = effect(x); @work(x, effect(q + 1)); for i in @work(x, effect(q + 2))..@work(x, effect(q + 3)) { return i } return 0", 8, "3\n4\n5\n6\n"),
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(@black_box(3)) }}");
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            let artifact = golda::compile_source_with_options(&src, native_target(), Default::default(), tier, None).unwrap();
            let path = executable_path(label);
            std::fs::write(&path, artifact.bytes).unwrap();
            make_executable(&path);
            let output = std::process::Command::new(&path).output().unwrap();
            std::fs::remove_file(path).unwrap();
            assert_eq!(output.status.code(), Some(expected), "{label} {tier:?}");
            assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), stdout, "{label} {tier:?}");
        }
    }
}

#[test]
fn typed_interleaved_lets_preserve_native_effect_order() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { @work(x, effect(x)); let q = @work(x, effect(x + 1)); @work(x, effect(q)); let z = @work(x, effect(q + 1)); if @work(x, effect(z)) > 0 { return q } return 0 } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("typed_interleaved_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(7), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n7\n8\n11\n", "{tier:?}");
    }
}

#[test]
fn statement_template_nested_blocks_and_local_const_run_at_all_tiers() {
    let src = "const K = 3; @fn add(dst, val) { { const amount = K + 1; { dst += val + amount } } }\n@fn outer(dst, val) { { @add(dst, val) } }\nfn f(x: int) -> int { let mut result = 1; @outer(result, x); return result } const K = 90; fn main() -> int { return f(@black_box(4)) }";
    run(src, "template_nested_const", 9);
}

#[test]
fn statement_template_typed_wrapper_preserves_runtime_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn wrap(v, y) { @work(v, effect(y)) }\nfn f(x: int) -> int { @wrap(x, x); let q = effect(x + 1); @wrap(x, q); return q } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("template_typed_wrapper_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(4), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n4\n", "{tier:?}");
    }
}

#[test]
fn typed_template_expression_arguments_keep_precedence_and_unused_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int, y: int) -> int { println(x); return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn wrap(v) { @work(v * 3, 2) }\n@fn discard(v, unused) { @work(v, 2) }\nfn f(x: int) -> int { @wrap(x + 1); @discard(x, effect(x)); @wrap(effect(x) + 1); return 7 } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("template_typed_expr_precedence");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(7), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "6\n3\n3\n6\n", "{tier:?}");
    }
}

#[test]
fn nested_typed_wrappers_keep_textual_precedence_and_effect_order() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int, y: int) -> int { println(x); return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn inner(v) { @work(v * 2, 1) }\n@fn outer(v, ignored) { @inner(v + 1) }\nfn f(x: int) -> int { @outer(effect(x) + 2, effect(x)); return 7 } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_wrapper_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(7), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n7\n", "{tier:?}");
    }
}

#[test]
fn statement_template_typed_sequence_executes_in_order() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn part(v, n) { @work(v, effect(n)); @work(v, effect(n + 1)) }\n@fn all(v) { @work(v, effect(v)); @part(v, v + 1); @part(v, v + 3) }\nfn f(x: int) -> int { @all(x); return x } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("template_typed_sequence_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(3), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n5\n6\n7\n", "{tier:?}");
    }
}

#[test]
fn typed_template_nested_blocks_and_direct_calls_run_in_order() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn part(v) { { effect(v); @work(v, effect(v + 1)); { effect(v + 2); @work(v, effect(v + 3)) } } }\nfn f(x: int) -> int { @part(x); return x } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("template_typed_blocks_calls");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(3), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n5\n6\n", "{tier:?}");
    }
}

#[test]
fn typed_template_builtins_see_earlier_generated_helper() {
    let src = "@fn work(x: int, b: bool) -> int { if b { println(7) } return x }\nfn first(x: int, b: bool) -> int { return @work(x, b) } @fn outer(v, s) { @perfect_hash(s, \"a\"); @work(v, @has_fn(\"__golda_mega_ph_2\")); @black_box(v) }\nfn f(x: int, s: str) -> int { @outer(x, s); return x } fn main() -> int { return f(@black_box(3), \"a\") }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("template_typed_builtin_context");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(3), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "7\n", "{tier:?}");
    }
}

#[test]
fn previously_generated_v10_helpers_execute_natively() {
    let src = "fn seed_a(x: int) -> int { return @ascii_class(x) } fn seed_b(x: int) -> int { return @bitset_set(x, 1) } fn seed_c(x: int) -> int { return @pack_u16_le(x, 2) } fn seed_d(x: int) -> int { return @zigzag_encode(x) } fn f(x: int) -> int { return @ascii_class(x) + @bitset_set(x, 1) + @pack_u16_le(x, 2) + @zigzag_encode(x) - 790 } fn main() -> int { return f(@black_box(65)) }";
    run(src, "prior_v10_helpers", 5);
}

#[test]
fn typed_calls_nested_in_v10_helpers_keep_runtime_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn seed(x: int) -> int { return @pack_u16_le(x, 2) } @fn wrap(v) { { @pack_u16_le(@work(v), effect(v + 1)) } }\nfn f(x: int) -> int { @wrap(x); return @pack_u16_le(@work(x), 0) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let cpu = golda::cpu::CpuFeatures::baseline();
        let artifact = golda::compile_source_with_options(src, native_target(), cpu.clone(), tier, None).unwrap();
        let mut eager = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier)
            .with_test_mode(None).compile_unoptimized().unwrap();
        // Test mode forces eager lowering but replaces main with a test runner.
        // Restore the ordinary main (which contains no string IDs) before optimization.
        let normal = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier).compile_unoptimized().unwrap();
        *eager.funcs.iter_mut().find(|f| f.name == "main").unwrap() = normal.funcs.into_iter().find(|f| f.name == "main").unwrap();
        golda::tiers::optimize_program_with_tier(&mut eager, tier, &cpu, None).unwrap();
        let eager_bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&eager, native_target(), &cpu, false, tier == OptTier::O0).unwrap();
        let run_binary = |bytes: &[u8], suffix: &str| {
            let path = executable_path(&format!("typed_inside_v10_{suffix}"));
            std::fs::write(&path, bytes).unwrap();
            make_executable(&path);
            let output = std::process::Command::new(&path).output().unwrap();
            std::fs::remove_file(path).unwrap();
            output
        };
        let lazy = run_binary(&artifact.bytes, "lazy");
        let eager = run_binary(&eager_bytes, "eager");
        assert_eq!(lazy.status.code(), Some(4), "{tier:?}");
        assert_eq!(lazy.status.code(), eager.status.code(), "{tier:?}");
        assert_eq!(lazy.stdout, eager.stdout, "{tier:?}");
    }
}

#[test]
fn nested_specialized_typed_calls_preserve_runtime_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x + 1 } @fn inner(a: int, b: int) -> int { println(b); return a + b }\n@fn outer(a: int, b: int) -> int { println(b); return a + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } @fn wrap(v) { @outer(v, @inner(v, effect(v))) }\nfn f(x: int) -> int { @wrap(x); return @outer(x, @inner(x, effect(x))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_specializations_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(10), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n7\n3\n4\n7\n", "{tier:?}");
    }
}

#[test]
fn composed_nested_typed_arguments_keep_effects_and_short_circuit() {
    let src = "fn effect(x: int) -> int { println(x); return x + 1 } @fn inner(a: int, b: int) -> int { println(b); return a + b }\n@fn outer(a: int, b: int) -> int { println(b); return a + b }\n@fn check(a: bool, b: bool) -> bool { println(9); return a and b }\n@fn choose(a: bool, b: bool) -> bool { return a or b }\nfn first(x: int, b: bool) -> int { @choose(b, @check(b, true)); return @outer(x, @inner(x, 1)) } @fn wrap(v) { @outer(v, (@inner(v, effect(v)) + 2) * 2) }\nfn f(x: int, b: bool) -> int { @wrap(x); if @choose(b, false and @check(b, true)) { return @outer(x, @inner(x, effect(x)) + 2) } return 0 } fn main() -> int { return f(@black_box(3), true) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("composed_nested_typed_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(12), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n18\n3\n4\n9\n", "{tier:?}");
    }
}

#[test]
fn nested_typed_arguments_inside_scalar_containers_keep_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x + 1 } @fn inner(a: int, b: int) -> int { println(b); return a + b }\n@fn outer(a: int, b: int) -> int { println(b); return a + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } @fn wrap(v) { @outer(v, effect(@inner(v, 2))) }\nfn f(x: int) -> int { @wrap(x); return @outer(x, @black_box(effect(@inner(x, 2)))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_container_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(9), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "2\n5\n6\n2\n5\n6\n", "{tier:?}");
    }
}

#[test]
fn nested_typed_runtime_proof_preserves_effects_in_wrappers() {
    let src = "fn effect(x: int) -> int { println(x); return x + 1 } @fn inner(x: int) -> int { println(x); return x + 1 }\n@fn middle(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @outer(@middle(@inner(x))) } @fn wrap(v) { @outer(@middle(@inner(effect(v)))) }\nfn f(x: int) -> int { @wrap(x); return @outer((@middle(@inner(effect(x))))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_proof_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(7), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n5\n6\n3\n4\n5\n6\n", "{tier:?}");
    }
}

#[test]
fn unary_scalar_call_propagates_nested_typed_runtime_and_effects() {
    let src = "fn id(x: int) -> int { println(x); return x + 1 } @fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } @fn wrap(v) { @outer(id(@inner(v))) }\nfn f(x: int) -> int { @wrap(x); return @outer(id(@inner(x))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_unary_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(6), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n5\n3\n4\n5\n", "{tier:?}");
    }
}

#[test]
fn nested_typed_runtime_through_unary_intrinsics_keeps_effects() {
    let src = "@fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\n@fn check(x: bool) -> bool { println(9); return x }\n@fn choice(x: bool) -> bool { return x }\nfn first(x: int, b: bool) -> int { @choice(@likely(@check(b))); return @outer(@inner(x)) } @fn wrap(v) { @outer(@abs(@black_box(@inner(v)))) }\nfn f(x: int, b: bool) -> int { @wrap(x); if @choice(@unlikely(@check(b))) { return @outer(@black_box(@inner(x))) } return 0 } fn main() -> int { return f(@black_box(3), true) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_unary_intrinsic_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(5), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n9\n3\n4\n", "{tier:?}");
    }
}

#[test]
fn multiarg_scalar_call_propagates_nested_typed_runtime_effects() {
    let src = "fn pair(a: int, b: int) -> int { println(a); println(b); return a + b } @fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } @fn wrap(v) { @outer(pair(1, @inner(v))) }\nfn f(x: int) -> int { @wrap(x); return @outer(pair(1, @inner(x))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_multiarg_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(6), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n1\n4\n5\n3\n1\n4\n5\n", "{tier:?}");
    }
}

#[test]
fn nested_typed_runtime_through_numeric_intrinsics_keeps_effects() {
    let src = "@fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\n@fn check(x: bool) -> bool { println(9); return x }\nfn first(x: int, b: bool) -> int { @check(b); return @outer(@inner(x)) } @fn wrap(v) { @outer(@clamp(@inner(v), 0, 10)) }\nfn f(x: int, b: bool) -> int { @wrap(x); @outer(@select(@check(b), 4, 7)); return @outer(@max(@inner(x), 2)) } fn main() -> int { return f(@black_box(3), true) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_numeric_intrinsic_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(5), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n9\n4\n3\n4\n", "{tier:?}");
    }
}

#[test]
fn generated_helper_propagates_nested_typed_runtime_effects() {
    let src = "@fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } fn seed(x: int) -> int { return @pack_u16_le(x, 0) } @fn wrap(v) { @outer(@pack_u16_le(@inner(v), 0)) }\nfn f(x: int) -> int { @wrap(x); return @outer(@pack_u16_le(@inner(x), 0)) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_generated_proof_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(5), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n3\n4\n", "{tier:?}");
    }
}

#[test]
fn multiple_nested_typed_results_match_eager_native_effects() {
    let src = "fn pair(a: int, b: int) -> int { println(a); println(b); return a + b } @fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x }\nfn first(x: int) -> int { return @outer(@inner(x)) } @fn wrap(v) { @outer(pair(@inner(v), @inner(v + 1))) }\nfn f(x: int) -> int { @wrap(x); return @outer(pair(@inner(x), @inner(x + 1))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let cpu = golda::cpu::CpuFeatures::baseline();
        let artifact = golda::compile_source_with_options(src, native_target(), cpu.clone(), tier, None).unwrap();
        let mut eager = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier)
            .with_test_mode(None).compile_unoptimized().unwrap();
        // Test mode forces eager lowering but substitutes a harness for main.
        let normal = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier).compile_unoptimized().unwrap();
        *eager.funcs.iter_mut().find(|f| f.name == "main").unwrap() = normal.funcs.into_iter().find(|f| f.name == "main").unwrap();
        golda::tiers::optimize_program_with_tier(&mut eager, tier, &cpu, None).unwrap();
        let eager_bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&eager, native_target(), &cpu, false, tier == OptTier::O0).unwrap();
        let run = |bytes: &[u8], suffix: &str| {
            let path = executable_path(&format!("multiple_nested_typed_{suffix}"));
            std::fs::write(&path, bytes).unwrap();
            make_executable(&path);
            let output = std::process::Command::new(&path).output().unwrap();
            std::fs::remove_file(path).unwrap();
            output
        };
        let lazy = run(&artifact.bytes, "lazy");
        let eager = run(&eager_bytes, "eager");
        assert_eq!(lazy.status.code(), Some(9), "{tier:?}");
        assert_eq!(lazy.status.code(), eager.status.code(), "{tier:?}");
        assert_eq!(lazy.stdout, eager.stdout, "{tier:?}");
    }
}

#[test]
fn typed_runtime_proof_selected_branches_preserve_effects() {
    let src = "@fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } @fn wrap(v) { @outer(@select(true, @inner(v), @inner(v + 1))) }\nfn f(x: int) -> int { @wrap(x); return @outer(@select(false, @inner(x + 1), @inner(x))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_select_branches_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(5), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n3\n4\n", "{tier:?}");
    }
}

#[test]
fn nested_typed_runtime_through_operators_preserves_effects_and_short_circuit() {
    let src = "@fn inner(x: int) -> int { println(x); return x + 1 }\n@fn check(x: bool) -> bool { println(9); return x }\n@fn outer(x: int) -> int { println(x); return x + 1 }\n@fn boolout(x: bool) -> int { if x { return 1 } return 0 }\nfn first(x: int, b: bool) -> int { @check(b); @boolout(b); return @outer(@inner(x)) } @fn wrap(v) { @outer((@inner(v) + 1) * 2) }\nfn f(x: int, b: bool) -> int { @wrap(x); @boolout(false and @check(b)); return @outer(@inner(x) + 1) } fn main() -> int { return f(@black_box(3), true) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_operator_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(6), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n10\n3\n5\n", "{tier:?}");
    }
}

#[test]
fn parameter_runtime_proof_through_intrinsics_preserves_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } @fn wrap(v) { @outer(@inner(@abs(effect(v)))) }\nfn f(x: int) -> int { @wrap(x); return @outer(@inner(@max(effect(x), 1))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("parameter_intrinsic_runtime_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(5), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n3\n4\n3\n3\n4\n", "{tier:?}");
    }
}

#[test]
fn parameter_runtime_cast_proof_preserves_native_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: float) -> float { return x + 1.0 }\nfn first(x: float) -> float { return @work(x) } fn f(x: int) -> float { @work(@float_cast(float, effect(x))); return @work(@float_cast(float, effect(x))) } fn main() -> int { if f(@black_box(3)) == 4.0 { return 7 } return 0 }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("parameter_cast_runtime_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(7), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n3\n", "{tier:?}");
    }
}

#[test]
fn nested_typed_runtime_casts_preserve_effects() {
    let src = "@fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: float) -> float { return x + 1.0 }\nfn first(x: int) -> float { return @outer(@float_cast(float, @inner(x))) } fn f(x: int) -> float { @outer(@float_cast(float, @inner(x))); return @outer(@float_cast(float, @inner(x))) } fn main() -> int { if f(@black_box(3)) == 5.0 { return 7 } return 0 }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_cast_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(7), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n3\n", "{tier:?}");
    }
}

#[test]
fn nested_typed_integer_cast_proof_preserves_native_effects() {
    let src = "@fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } fn f(x: int) -> int { @outer(@int_cast(u8, @inner(x))); return @outer(@truncate(u8, @inner(x))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("nested_typed_integer_cast_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(5), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n3\n4\n", "{tier:?}");
    }
}

#[test]
fn integer_cast_nonliteral_intrinsic_keeps_runtime_effects() {
    let src = "@fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } fn f(x: int) -> int { @outer(@truncate(u8, @abs(@inner(x)))); return @outer(@int_cast(u8, @black_box(@inner(x)))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("integer_cast_intrinsic_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(5), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n3\n", "{tier:?}");
    }
}

#[test]
fn grouped_scalar_calls_inside_integer_cast_match_eager_effects() {
    let src = "fn pair(a: int, b: int) -> int { println(a); println(b); return a + b } @fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x }\nfn first(x: int) -> int { return @outer(@inner(x)) } fn f(x: int) -> int { @outer(@int_cast(u8, ((pair(@inner(x), @inner(x + 1)))))); return @outer(@truncate(u8, (pair(@inner(x), @inner(x + 1))))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let cpu = golda::cpu::CpuFeatures::baseline();
        let lazy = golda::compile_source_with_options(src, native_target(), cpu.clone(), tier, None).unwrap();
        let mut eager = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier)
            .with_test_mode(None).compile_unoptimized().unwrap();
        let normal = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier).compile_unoptimized().unwrap();
        *eager.funcs.iter_mut().find(|f| f.name == "main").unwrap() = normal.funcs.into_iter().find(|f| f.name == "main").unwrap();
        golda::tiers::optimize_program_with_tier(&mut eager, tier, &cpu, None).unwrap();
        let eager_bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&eager, native_target(), &cpu, false, tier == OptTier::O0).unwrap();
        let run = |bytes: &[u8], suffix: &str| {
            let path = executable_path(&format!("integer_grouped_call_{suffix}"));
            std::fs::write(&path, bytes).unwrap();
            make_executable(&path);
            let output = std::process::Command::new(&path).output().unwrap();
            std::fs::remove_file(path).unwrap();
            output
        };
        let lazy = run(&lazy.bytes, "lazy");
        let eager = run(&eager_bytes, "eager");
        assert_eq!(lazy.status.code(), Some(9), "{tier:?}");
        assert_eq!(lazy.status.code(), eager.status.code(), "{tier:?}");
        assert_eq!(lazy.stdout, eager.stdout, "{tier:?}");
    }
}

#[test]
fn first_typed_specialization_keeps_source_order_natively() {
    let src = "const N = 2; @fn add(x: int) -> int { return x + N }\nfn before() -> bool { return @has_fn(\"__user_at_fn__add\") } fn first(x: int) -> int { return @add(x) } const N = 40; fn after() -> bool { return @has_fn(\"__user_at_fn__add\") } fn second(x: int) -> int { return @add(x) } fn main() -> int { if before() { return 99 } if after() { return second(@black_box(3)) } return 98 }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("first_typed_specialization_order");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(5), "{tier:?}");
    }
}

#[test]
fn mixed_typed_cached_projection_matches_eager_native_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn add(comptime n: int, x: int) -> int { println(x); return n + x }\nfn seed(x: int) -> int { return @add(2, x) } fn f(x: int) -> int { @add(2, effect(x)); return @add(2, effect(x)) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let cpu = golda::cpu::CpuFeatures::baseline();
        let lazy = golda::compile_source_with_options(src, native_target(), cpu.clone(), tier, None).unwrap();
        let mut eager = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier)
            .with_test_mode(None).compile_unoptimized().unwrap();
        let normal = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier).compile_unoptimized().unwrap();
        *eager.funcs.iter_mut().find(|f| f.name == "main").unwrap() = normal.funcs.into_iter().find(|f| f.name == "main").unwrap();
        golda::tiers::optimize_program_with_tier(&mut eager, tier, &cpu, None).unwrap();
        let eager_bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&eager, native_target(), &cpu, false, tier == OptTier::O0).unwrap();
        let run = |bytes: &[u8], suffix: &str| {
            let path = executable_path(&format!("mixed_typed_projection_{suffix}"));
            std::fs::write(&path, bytes).unwrap();
            make_executable(&path);
            let output = std::process::Command::new(&path).output().unwrap();
            std::fs::remove_file(path).unwrap();
            output
        };
        let lazy = run(&lazy.bytes, "lazy");
        let eager = run(&eager_bytes, "eager");
        assert_eq!(lazy.status.code(), Some(5), "{tier:?}");
        assert_eq!(lazy.status.code(), eager.status.code(), "{tier:?}");
        assert_eq!(lazy.stdout, eager.stdout, "{tier:?}");
    }
}

#[test]
fn nested_typed_cast_operators_and_type_queries_match_eager_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int, y: int) -> int { println(x); return x + y }\nfn seed(x: int) -> int { return @outer(x, @inner(x)) } fn f(x: int, b: bool) -> int { @outer(@truncate(u8, @inner(effect(x)) + 1), @size_of((@inner(effect(x))))); return @outer(@int_cast(u8, @select(b, @inner(effect(x)), 2)), @size_of((@inner(effect(x))))) } fn main() -> int { return f(@black_box(3), true) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let cpu = golda::cpu::CpuFeatures::baseline();
        let lazy = golda::compile_source_with_options(src, native_target(), cpu.clone(), tier, None).unwrap();
        let mut eager = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier)
            .with_test_mode(None).compile_unoptimized().unwrap();
        let normal = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier).compile_unoptimized().unwrap();
        *eager.funcs.iter_mut().find(|f| f.name == "main").unwrap() = normal.funcs.into_iter().find(|f| f.name == "main").unwrap();
        golda::tiers::optimize_program_with_tier(&mut eager, tier, &cpu, None).unwrap();
        let eager_bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&eager, native_target(), &cpu, false, tier == OptTier::O0).unwrap();
        let run = |bytes: &[u8], suffix: &str| {
            let path = executable_path(&format!("nested_typed_operators_query_{suffix}"));
            std::fs::write(&path, bytes).unwrap();
            make_executable(&path);
            let output = std::process::Command::new(&path).output().unwrap();
            std::fs::remove_file(path).unwrap();
            output
        };
        let lazy = run(&lazy.bytes, "lazy");
        let eager = run(&eager_bytes, "eager");
        assert_eq!(lazy.status.code(), eager.status.code(), "{tier:?}");
        assert_eq!(lazy.stdout, eager.stdout, "{tier:?}");
    }
}

#[test]
fn integer_cast_generated_and_numeric_helpers_match_eager_effects() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn inner(x: int) -> int { println(x); return x + 1 }\n@fn outer(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } fn seed(x: int) -> int { return @pack_u16_le(x, 0) } fn f(x: int) -> int { @outer(@truncate(u8, @max(@inner(effect(x)), 2))); return @outer(@int_cast(u8, @pack_u16_le(@inner(effect(x)), 0))) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let cpu = golda::cpu::CpuFeatures::baseline();
        let lazy = golda::compile_source_with_options(src, native_target(), cpu.clone(), tier, None).unwrap();
        let mut eager = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier)
            .with_test_mode(None).compile_unoptimized().unwrap();
        let normal = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier).compile_unoptimized().unwrap();
        *eager.funcs.iter_mut().find(|f| f.name == "main").unwrap() = normal.funcs.into_iter().find(|f| f.name == "main").unwrap();
        golda::tiers::optimize_program_with_tier(&mut eager, tier, &cpu, None).unwrap();
        let eager_bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&eager, native_target(), &cpu, false, tier == OptTier::O0).unwrap();
        let run = |bytes: &[u8], suffix: &str| {
            let path = executable_path(&format!("cast_generated_numeric_effects_{suffix}"));
            std::fs::write(&path, bytes).unwrap();
            make_executable(&path);
            let output = std::process::Command::new(&path).output().unwrap();
            std::fs::remove_file(path).unwrap();
            output
        };
        let lazy = run(&lazy.bytes, "lazy");
        let eager = run(&eager_bytes, "eager");
        assert_eq!(lazy.status.code(), Some(5), "{tier:?}");
        assert_eq!(lazy.status.code(), eager.status.code(), "{tier:?}");
        assert_eq!(lazy.stdout, eager.stdout, "{tier:?}");
    }
}

#[test]
fn deferred_field_get_preserves_runtime_effects_at_every_tier() {
    let src = "struct Pair { x: int } fn make() -> Pair { println(42); return new Pair { x: 9 } } fn f() -> int { return @field_get(make(), \"x\") } fn main() -> int { return f() }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("lazy_field_get_effects");
        std::fs::write(&path, artifact.bytes).unwrap();
        make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(9), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "42\n", "{tier:?}");
    }
}

#[test]
fn field_get_effects_match_eager_on_native_targets_and_tiers() {
    let src = "struct Pair { x: int } fn make() -> Pair { println(42); return new Pair { x: 9 } } fn f() -> int { return @field_get(make(), \"x\") } fn main() -> int { return f() }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let lazy_bytes = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap().bytes;
        let cpu = golda::cpu::CpuFeatures::baseline();
        let mut eager = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier)
            .with_test_mode(None).compile_unoptimized().unwrap();
        let normal = golda::frontend::SinglePassCompiler::with_cpu_and_tier(src, native_target(), cpu.clone(), tier).compile_unoptimized().unwrap();
        *eager.funcs.iter_mut().find(|f| f.name == "main").unwrap() = normal.funcs.into_iter().find(|f| f.name == "main").unwrap();
        golda::tiers::optimize_program_with_tier(&mut eager, tier, &cpu, None).unwrap();
        let eager_bytes = golda::codegen_x86_64::CodegenX86_64::emit_binary_with_mode(&eager, native_target(), &cpu, false, tier == OptTier::O0).unwrap();
        let run = |bytes: &[u8], label: &str| {
            let path = executable_path(label);
            std::fs::write(&path, bytes).unwrap(); make_executable(&path);
            let output = std::process::Command::new(&path).output().unwrap();
            std::fs::remove_file(path).unwrap(); output
        };
        let lazy = run(&lazy_bytes, "field_get_lazy");
        let eager = run(&eager_bytes, "field_get_eager");
        assert_eq!(lazy.status.code(), eager.status.code(), "{tier:?}");
        assert_eq!(lazy.stdout, eager.stdout, "{tier:?}");
    }
}

#[test]
fn twelve_new_intrinsics_run_on_native_targets_and_tiers() {
    let src = r#"
        struct Pair { a: int }
        enum Color { Red, Blue }
        fn make() -> Pair { return new Pair { a: 9 } }
        pure fn gen(x: int[0..10]) -> int { return x + 1 }
        fn f() -> int {
            let a = @splat(3, 5)
            let b = @bake_table(3, gen)
            return @bit_size_of(@IntFitting(0, 255)) + @bit_size_of(@UnsignedInt(9))
                + @bit_size_of(@SignedInt(12)) + @size_of(@TypeOf(1))
                + @size_of(@ElemType([int; 4])) + @size_of(@FieldType(Pair, "a"))
                + @size_of(@SelectType(true, int, bool)) + @select(@implements(int, Eq), 1, 0)
                + @variant_tag(Color::Blue) + @field_get(make(), "a") + @array_len((a)) + @array_len((b))
        }
        fn main() -> int { return f() }
    "#;
    run(src, "twelve_new_intrinsics", 78);
}

#[test]
fn local_array_and_struct_postfix_run_on_native_targets_and_tiers() {
    let src = "struct Pair { a: int, b: int } fn make() -> Pair { println(17); return new Pair { a: 7, b: 3 } } fn f(x: int) -> int { let values = @splat(3, x); let p = make(); return values[1] + p.a + p.b } fn main() -> int { return f(@black_box(5)) }";
    run(src, "deferred_local_aggregate_access", 15);
}

#[test]
fn deferred_struct_initializers_preserve_effect_order() {
    let src = "struct Pair { a: int, b: int } fn effect(x: int) -> int { println(x); return x } fn f(x: int) -> int { let p = new Pair { a: effect(x), b: effect(x + 1) }; return p.a + p.b } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_struct_init_effects");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(7), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n", "{tier:?}");
    }
}

#[test]
fn deferred_plain_struct_parameters_and_return_use_native_abi() {
    let src = "struct Pair { a: int, b: int } fn make(x: int) -> Pair { return new Pair { a: x, b: x + 1 } } fn sum(p: Pair) -> int { return p.a + p.b } fn main() -> int { return sum(make(@black_box(3))) }";
    run(src, "deferred_struct_abi", 7);
}

#[test]
fn deferred_plain_array_parameters_use_native_abi() {
    let src = "fn second(a: [int; 3]) -> int { return a[1] } fn outer(x: int) -> int { let a = @splat(3, x); return second(a) } fn main() -> int { return outer(@black_box(5)) }";
    run(src, "deferred_array_abi", 5);
}

#[test]
fn deferred_array_literals_preserve_order_and_values() {
    let src = "fn effect(x: int) -> int { println(x); return x } fn f(x: int) -> int { let a = [effect(x), effect(x + 1), 9]; return a[0] + a[1] } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_array_literal_effects");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let output = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(7), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"), "3\n4\n", "{tier:?}");
    }
}

#[test]
fn deferred_prelude_calls_execute_with_expected_effects() {
    let src = "fn f(x: int) -> int { println(x); return gcd(x, 6) } fn gcd(x: int, y: int) -> int { return x + y } fn main() -> int { return f(@black_box(9)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_prelude_effects");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(3), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"), "9\n", "{tier:?}");
    }
}

#[test]
fn deferred_contract_function_executes_at_all_tiers() {
    let src = "fn f(x: int) -> int requires x >= 0 ensures result >= x { return x + 1 } fn main() -> int { return f(@black_box(9)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_contract_function");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(10), "{tier:?}");
    }
}

#[test]
fn computed_deferred_index_preserves_call_effects() {
    let src = "fn idx(x: int) -> int { println(x); return x } fn f(x: int) -> int { let a = [4, 7, 9, 10]; return a[(idx(x) + 1) & 3] } fn main() -> int { return f(@black_box(1)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_computed_index");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(9), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"), "1\n", "{tier:?}");
    }
}

#[test]
fn annotated_local_plain_aggregates_execute_at_all_tiers() {
    let src = "struct Pair { a: int, b: int } fn f(x: int) -> int { let a: [int; 2] = [x, x + 1]; let p: Pair = new Pair { a: a[0], b: a[1] }; return p.a + p.b } fn main() -> int { return f(@black_box(4)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_annotated_aggregates");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(9), "{tier:?}");
    }
}

// Windows currently lacks the runtime scheduler-value helper; the same
// source panics in the baseline backend. Exercise native effects on Linux.
#[cfg(target_os = "linux")]
#[test]
fn deferred_async_body_executes_at_all_tiers() {
    let src = "async fn task(x: int) -> int { println(x); return x + 1 } fn main() -> int { return task(@black_box(4)).await }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_async");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(5), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"), "4\n", "{tier:?}");
    }
}

#[test]
fn deferred_enum_parameter_return_abi_executes_at_all_tiers() {
    let src = "enum Color { Red, Blue } fn identity(c: Color) -> Color { return c } fn main() -> int { if identity(Color::Red) == Color::Red { return 0 } return 1 }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_enum_abi");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(0), "{tier:?}");
    }
}

#[test]
fn deferred_buffer_lifetime_and_contents_execute_at_all_tiers() {
    let src = "fn f(x: int) -> int { let a = alloc_buf(4); let b = alloc_buf(4); buf_fill(a, x); buf_copy(b, a); let v = buf_read(b, 2, 0); free_buf(a); free_buf(b); return v } fn main() -> int { return f(@black_box(9)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_buffer_lifetime");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(9), "{tier:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn deferred_composed_async_executes_with_effects_at_all_tiers() {
    let src = "async fn inner(x: int) -> int { println(x); return x + 1 } async fn outer(x: int) -> int { let f = inner(x); let y = f.await; return y + 1 } fn main() -> int { return outer(@black_box(4)).await }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_composed_async");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(6), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"), "4\n", "{tier:?}");
    }
}

#[test]
fn deferred_owned_buffer_function_abi_executes_at_all_tiers() {
    let src = "fn make(x: int) -> OwnedBuf { let a = alloc_buf(2); buf_write(a, 0, x); return a } fn take(a: OwnedBuf) -> int { let v = buf_read(a, 0, 0); free_buf(a); return v } fn f(x: int) -> int { return take(make(x)) } fn main() -> int { return f(@black_box(11)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_owned_abi");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(11), "{tier:?}");
    }
}

#[test]
fn deferred_array_borrows_and_resize_run_at_all_tiers() {
    let src = "fn f(x: int) -> int { let a: [int; 2] = [x, x + 1]; let s: &[int] = &a; let v = slice_sum(s); let mut status: [int; 1] = [0]; let b = empty_buf(); let n = try_resize_buf(b, 2, &mut status); free_buf(n); return v + status[0] } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_borrow_resize");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(7), "{tier:?}");
    }
}

#[test]
fn deferred_borrowed_parameter_abi_executes_at_all_tiers() {
    let src = "fn sum(s: &[int]) -> int { return slice_sum(s) } fn f(x: int) -> int { let a = [x, x + 1]; return sum(&a) } fn main() -> int { return f(@black_box(3)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_slice_abi");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(7), "{tier:?}");
    }
}

#[test]
fn deferred_borrowed_return_abi_executes_at_all_tiers() {
    let src = "fn identity(x: &int) -> &int { return x } fn f(x: int) -> int { let r = identity(&x); return *r } fn main() -> int { return f(@black_box(7)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_reference_return");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(7), "{tier:?}");
    }
}

#[test]
fn deferred_mutable_slice_and_slice_return_abi_execute_at_all_tiers() {
    let src = "fn update(s: &mut [int], x: int) { s[0] = x } fn identity(s: &[int]) -> &[int] { return s } fn f(x: int) -> int { let mut a = [0, 1]; update(&mut a, x); let s = identity(&a); return s[0] } fn main() -> int { return f(@black_box(7)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_mutable_slice_abi");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(7), "{tier:?}");
    }
}

#[test]
fn deferred_function_defer_blocks_run_in_lifo_order_at_all_tiers() {
    let src = "fn effect(x: int) { println(x) } fn f(x: int) -> int { let b = alloc_buf(2); defer { free_buf(b) } defer { effect(x + 1) } defer { effect(x) } buf_write(b, 0, x); return buf_read(b, 0, 0) } fn main() -> int { return f(@black_box(4)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_defer_lifo");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(4), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"), "4\n5\n", "{tier:?}");
    }
}

#[test]
fn deferred_unbraced_cleanup_runs_in_order_at_all_tiers() {
    let src = "fn f(x: int) -> int { let b = alloc_buf(2); defer free_buf(b); defer println(x + 1); defer println(x); buf_write(b, 0, x); return buf_read(b, 0, 0) } fn main() -> int { return f(@black_box(4)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_unbraced_lifo");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(4), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"), "4\n5\n", "{tier:?}");
    }
}

#[test]
fn expanded_deferred_prelude_numeric_calls_run_at_all_tiers() {
    let src = "fn f(x: int) -> int { return float_to_int(fsqrt(int_to_float(x))) + @mul_hi64(x, 4) } fn main() -> int { return f(@black_box(9)) }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("deferred_extended_std");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(3), "{tier:?}");
    }
}

#[test]
fn deferred_qualified_std_calls_execute_at_all_tiers() {
    let src = "fn f(x: int) -> int { let a = [std.math.gcd(x, 6), x]; return std::math::gcd(a[0] + x, 15) } fn main() -> int { return f(@black_box(9)) }";
    run(src, "deferred_qualified_std", 3);
}

#[test]
fn deferred_local_aggregate_meta_intrinsics_run_at_all_tiers() {
    let src = "struct Pair { x: int, y: int } enum Color { Red, Blue } fn f(p: Pair, c: Color) -> int { let v = @field_get(p, 1); return v + @variant_tag(c) } fn main() -> int { return f(new Pair { x: @black_box(3), y: @black_box(4) }, Color::Blue) }";
    run(src, "deferred_local_meta", 5);
}

#[test]
fn cached_first_projection_runs_at_all_tiers() {
    let src = "pure fn vm(op: int, x: int) -> int { return op + x } fn prime(x: int) -> int { return @futamura_1(vm, 2, x) } fn f(x: int) -> int { return @specialize(vm, 2, x) } fn main() -> int { return prime(@black_box(3)) + f(@black_box(4)) }";
    run(src, "cached_first_projection", 11);
}

#[test]
fn cached_second_projection_runs_at_all_tiers() {
    let src = "pure fn vm(op: int, x: int) -> int { return op + x } comptime compiler = @futamura_2(vm); fn prime(x: int) -> int { return @futamura_compile(compiler, 2, x) } fn f(x: int) -> int { return @futamura_compile(compiler, 2, x) } fn main() -> int { return prime(@black_box(3)) + f(@black_box(4)) }";
    run(src, "cached_second_projection", 11);
}

#[test]
fn deferred_four_futamura_generators_run_at_all_tiers() {
    let src = "pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn mk3() -> str { return @futamura_3() } fn mk2() -> str { return @futamura_2(vm) } fn mkcompiler() -> str { return @cogen_compiler(engine, vm) } fn f(x: int) -> int { return @cogen_compile(engine, vm, 2, x) } fn main() -> int { mk3(); mk2(); mkcompiler(); return f(@black_box(5)) }";
    run(src, "four_futamura_generators", 7);
}

#[test]
fn deferred_cogen_static_array_capture_runs_at_all_tiers() {
    let src = "pure fn vm(prog: &[int], x: int) -> int { return x + prog[0] } comptime engine = @futamura_3(); const PROG = [2, 3]; fn f(x: int) -> int { return @cogen_compile(engine, vm, &PROG, x) } const PROG = [8, 9]; fn main() -> int { return f(@black_box(5)) }";
    run(src, "cogen_static_array_capture", 7);
}

#[test]
fn deferred_cogen_indexed_constant_and_trailing_comma_run_at_all_tiers() {
    let src = "pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); const PROG = [3, 8]; fn f(x: int) -> int { return @cogen_compile(engine, vm, PROG[0] + 1, x,) } const PROG = [9, 10]; fn main() -> int { return f(@black_box(5)) }";
    run(src, "cogen_indexed_const_trailing", 9);
}

#[test]
fn deferred_cogen_array_literal_runs_at_all_tiers() {
    let src = "pure fn vm(prog: [int; 2], x: int) -> int { return prog[0] + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, [2, 3], x) } fn main() -> int { return f(@black_box(5)) }";
    run(src, "cogen_array_literal", 7);
}

#[test]
fn deferred_known_generic_projection_executes_at_all_tiers() {
    let src = "pure fn identity[T](v: T) -> T { return v } pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn prime(x: int) -> int { return identity::[int](x) } fn f(x: int) -> int { return @cogen_compile(engine, vm, identity::[int](2), x) } fn main() -> int { return f(@black_box(5)) }";
    run(src, "known_generic_projection", 7);
}

#[test]
fn egraph_preserves_effect_at_all_tiers() {
    let effect = "fn effect() -> int { println(17); return 3 } fn main() -> int { return effect() * 0 }";
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(effect, native_target(), Default::default(), tier, None).unwrap();
        let path = executable_path("egraph_preserve_effect");
        std::fs::write(&path, artifact.bytes).unwrap(); make_executable(&path);
        let out = std::process::Command::new(&path).output().unwrap(); std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(0), "{tier:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n"), "17\n", "{tier:?}");

    }
}

#[test]
fn egraph_does_not_remove_termination_inside_multiplication() {
    let src = "fn fail() -> int { @unreachable(); return 7 } fn main() -> int { return fail() * 0 }";
    run(src, "egraph_preserve_termination", 101);
}

#[test]
fn gvn_commutative_reuse_keeps_versions_and_noncommutative_results() {
    let src = "fn calc(x: int, y: int) -> int { let a = (x + 7) * (y + 3); let b = (y + 3) * (x + 7); let c = x - y; let d = y - x; return a + b + c - d } fn main() -> int { let x = @black_box(5); let y = @black_box(2); return calc(x, y) }";
    run(src, "gvn_structural_keys", 126);
}
