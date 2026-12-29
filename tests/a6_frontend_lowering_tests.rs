#![forbid(unsafe_code)]

use golda::ast::{OptTier, TargetOs};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[path = "support/spawn.rs"]
mod spawn;
use spawn::output_executable;

fn compile_program(src: &str) -> golda::ast::CompiledProgram {
    golda::frontend::SinglePassCompiler::new(src, TargetOs::LinuxX86_64)
        .compile_unoptimized()
        .unwrap_or_else(|error| panic!("{}: {}", error.code, error.title))
}

fn run_native(src: &str, tag: &str, tier: OptTier) -> (i32, String) {
    let artifact = golda::compile_source_with_options(
        src,
        TargetOs::LinuxX86_64,
        Default::default(),
        tier,
        None,
    )
    .unwrap_or_else(|error| panic!("{tag} {tier:?}: {:?}", error));
    let path = std::env::temp_dir().join(format!("golda_a6_{tag}_{}.bin", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = output_executable(&path);
    let _ = std::fs::remove_file(path);
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

#[test]
fn runtime_numeric_edge_matrix_matches_constant_path() {
    let src = r#"
        fn div(a: int, b: int) -> int { return @div_floor(a, b) }
        fn modulo(a: int, b: int) -> int { return @mod_floor(a, b) }
        fn mul(a: int, b: int) -> bool { return @overflow_mul(a, b) }
        fn main() -> int {
            println(div(-7, 3)); println(@div_floor(-7, 3))
            println(modulo(-7, 3)); println(@mod_floor(-7, 3))
            println(div(7, -3)); println(@div_floor(7, -3))
            println(modulo(7, -3)); println(@mod_floor(7, -3))
            println(div(5, 0)); println(@div_floor(5, 0))
            println(modulo(5, 0)); println(@mod_floor(5, 0))
            println(div(MIN_I64, -1)); println(@div_floor(MIN_I64, -1))
            println(modulo(MIN_I64, -1)); println(@mod_floor(MIN_I64, -1))
            println(mul(5, 0)); println(@overflow_mul(5, 0))
            println(mul(0, 5)); println(@overflow_mul(0, 5))
            println(mul(MIN_I64, -1)); println(@overflow_mul(MIN_I64, -1))
            println(mul(4000000000, 4000000000)); println(@overflow_mul(4000000000, 4000000000))
            return 0
        }
    "#;
    let program = compile_program(src);
    golda::sir_verify::verify_program(&program).unwrap();
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let (code, out) = run_native(src, "numeric_edge_matrix", tier);
        assert_eq!(code, 0, "{tier:?}");
        assert_eq!(
            out,
            "-3\n-3\n2\n2\n-3\n-3\n-2\n-2\n0\n0\n0\n0\n-9223372036854775808\n-9223372036854775808\n0\n0\nfalse\nfalse\nfalse\nfalse\ntrue\ntrue\ntrue\ntrue\n",
            "{tier:?}"
        );
    }
}

#[test]
fn for_range_drains_bound_preludes_before_the_header() {
    let src = r#"
        fn start_bound() -> int { println(10); return 0 }
        fn end_bound() -> int { println(20); return 3 }
        fn calc() -> int {
            let mut total = 0
            for i in @div_floor(start_bound(), 1)..@div_floor(end_bound(), 1) {
                total += i
            }
            println(total)
            return 0
        }
        fn main() -> int { calc(); return 0 }
    "#;
    let program = compile_program(src);
    golda::sir_verify::verify_program(&program).unwrap();
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let (code, out) = run_native(src, "for_bound_preludes", tier);
        assert_eq!(code, 0, "{tier:?}");
        assert_eq!(out, "10\n20\n3\n", "{tier:?}");
    }
}

#[test]
fn runtime_numeric_operands_execute_once_in_source_order() {
    for (name, args, expected) in [
        ("overflow_add", "3, 4", "3\n4\n0\n"),
        ("overflow_sub", "3, 4", "3\n4\n0\n"),
        ("overflow_mul", "5, 0", "5\n0\n0\n"),
        ("div_floor", "-7, 3", "-7\n3\n-3\n"),
        ("mod_floor", "-7, 3", "-7\n3\n2\n"),
    ] {
        let body = if name.starts_with("overflow_") {
            format!("if @{name}(effect(a), effect(b)) {{ return 1 }} return 0")
        } else {
            format!("return @{name}(effect(a), effect(b))")
        };
        let src = format!(
            "fn effect(x: int) -> int {{ println(x); return x }}\nfn calc(a: int, b: int) -> int {{ {body} }}\nfn main() -> int {{ println(calc({args})); return 0 }}\n"
        );
        let program = compile_program(&src);
        golda::sir_verify::verify_program(&program).unwrap();
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            let (code, out) = run_native(&src, &format!("operand_order_{name}"), tier);
            assert_eq!(code, 0, "{name} {tier:?}");
            assert_eq!(out, expected, "{name} {tier:?}");
        }
    }
}

#[test]
fn runtime_numeric_lowering_matches_floor_and_overflow() {
    let src = r#"
        fn div(a: int, b: int) -> int { return @div_floor(a, b) }
        fn modulo(a: int, b: int) -> int { return @mod_floor(a, b) }
        fn mul(a: int, b: int) -> bool { return @overflow_mul(a, b) }
        fn main() -> int {
            println(div(-7, 3))
            println(modulo(-7, 3))
            println(div(7, -3))
            println(modulo(7, -3))
            println(mul(4000000000, 4000000000))
            println(mul(5, 0))
            return 0
        }
    "#;
    let program = compile_program(src);
    golda::sir_verify::verify_program(&program).unwrap();
    let (code, out) = run_native(src, "numeric_probe", OptTier::O0);
    assert_eq!(code, 0);
    assert_eq!(out, "-3\n2\n-3\n-2\ntrue\nfalse\n");
}

#[test]
fn for_range_drains_direct_and_aggregate_bound_preludes() {
    let src = r#"
        struct Pair { value: int }
        fn start_bound() -> int { println(10); return 0 }
        fn end_bound() -> int { println(20); return 3 }
        fn make(x: int) -> Pair { println(x); return new Pair { value: x } }
        fn get(p: Pair) -> int { return p.value }
        fn main() -> int {
            let mut total = 0
            for i in start_bound()..end_bound() { total += i }
            println(total)
            let mut aggregate_total = 0
            for i in get(make(0))..get(make(3)) { aggregate_total += i }
            println(aggregate_total)
            return 0
        }
    "#;
    let program = compile_program(src);
    golda::sir_verify::verify_program(&program).unwrap();
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let (code, out) = run_native(src, "for_direct_aggregate", tier);
        assert_eq!(code, 0, "{tier:?}");
        assert_eq!(out, "10\n20\n3\n0\n3\n3\n", "{tier:?}");
    }
}

#[test]
fn for_range_captures_pure_bounds_around_effectful_bounds() {
    let src = r#"
        fn set(a: &mut [int], x: int) -> int { a[0] = x; return x }
        fn main() -> int {
            let mut values: [int; 1] = [0]
            let mut total = 0
            for i in values[0]..set(&mut values, 3) { total += i }
            println(total)
            println(values[0])
            values[0] = 3
            let mut reverse_total = 0
            for i in set(&mut values, 0)..values[0] { reverse_total += i }
            println(reverse_total)
            println(values[0])
            return 0
        }
    "#;
    let program = compile_program(src);
    golda::sir_verify::verify_program(&program).unwrap();
    let main = program.funcs.iter().find(|f| f.name == "main").unwrap();
    let ranges = main
        .body
        .iter()
        .filter_map(|stmt| match stmt {
            golda::ast::SirStmt::ForRange { start, end, .. } => Some((start, end)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(ranges.len(), 2);
    for (start, end) in ranges {
        assert!(matches!(start, golda::ast::SirExpr::Var(_)));
        assert!(matches!(end, golda::ast::SirExpr::Var(_)));
    }
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let (code, out) = run_native(src, "for_mutable_start", tier);
        assert_eq!(code, 0, "{tier:?}");
        assert_eq!(out, "3\n3\n0\n0\n", "{tier:?}");
    }
}

#[test]
fn runtime_floor_lowering_compiles_for_all_targets() {
    let src = r#"
        fn div(a: int, b: int) -> int { return @div_floor(a, b) }
        fn modulo(a: int, b: int) -> int { return @mod_floor(a, b) }
        fn main() -> int {
            let mut a = -7
            let mut b = 3
            return div(a, b) + modulo(a, b)
        }
    "#;
    for target in [
        TargetOs::LinuxX86_64,
        TargetOs::WindowsX86_64,
        TargetOs::LinuxAarch64,
        TargetOs::LinuxRiscv64,
        TargetOs::BareMetalX86_64,
    ] {
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|error| panic!("{target:?} {tier:?}: {error:?}"));
        }
    }
}
