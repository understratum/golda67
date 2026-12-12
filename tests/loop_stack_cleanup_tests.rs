#![cfg(all(any(target_os = "linux", target_os = "windows"), target_arch = "x86_64"))]

use golda::ast::{OptTier, TargetOs};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn native_target() -> TargetOs {
    if cfg!(windows) { TargetOs::WindowsX86_64 } else { TargetOs::LinuxX86_64 }
}

fn executable_path(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("golda_loop_stack_{label}_{}.{}", std::process::id(), if cfg!(windows) { "exe" } else { "bin" }))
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
