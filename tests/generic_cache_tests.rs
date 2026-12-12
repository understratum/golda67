use golda::ast::{OptTier, TargetOs};
use golda::frontend::SinglePassCompiler;

#[test]
fn generic_specializations_with_colliding_mangled_types_are_distinct() {
    let src = r#"
        struct Arr_2_int { x: int }
        fn marker[T](x: T) -> int { return 1 }
        fn main() -> int {
            let s = new Arr_2_int { x: 1 }
            let arr: [int; 2] = [1, 2]
            return marker::[Arr_2_int](s) + marker::[[int; 2]](arr) - 2
        }
    "#;
    let program = SinglePassCompiler::with_cpu_and_tier(src, TargetOs::LinuxX86_64, Default::default(), OptTier::O0)
        .compile_unoptimized().unwrap_or_else(|e| panic!("{}: {}", e.code, e.title));
    let specializations: Vec<_> = program.funcs.iter().filter(|f| f.name.starts_with("marker__Arr_2_int")).collect();
    assert_eq!(specializations.len(), 2);
    assert_ne!(specializations[0].params[0].1, specializations[1].params[0].1);
    golda::sir_verify::verify_program(&program).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
            let artifact = golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
            #[cfg(any(all(target_os = "linux", target_arch = "x86_64"), all(target_os = "windows", target_arch = "x86_64")))]
            if target == if cfg!(windows) { TargetOs::WindowsX86_64 } else { TargetOs::LinuxX86_64 } {
                let path = std::env::temp_dir().join(format!("golda_generic_collision_{}_{tier:?}.{}", std::process::id(), if cfg!(windows) { "exe" } else { "bin" }));
                std::fs::write(&path, artifact.bytes).unwrap();
                #[cfg(unix)] {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
                }
                let mut output = None;
                for _ in 0..20 {
                    match std::process::Command::new(&path).output() {
                        Ok(result) => { output = Some(result); break; }
                        Err(e) if e.raw_os_error() == Some(26) => std::thread::sleep(std::time::Duration::from_millis(2)),
                        Err(e) => panic!("execute {}: {e}", path.display()),
                    }
                }
                let result = output.expect("executable stayed busy");
                let _ = std::fs::remove_file(&path);
                assert!(result.status.success(), "{tier:?}: {result:?}");
            }
        }
    }
}

#[test]
fn generic_cache_reuses_exact_arguments_and_separates_constants() {
    let src = r#"
        fn count[const N: int](arr: [int; N]) -> int { return N }
        fn main() -> int {
            let a = count([1, 2])
            let b = count([3, 4])
            let c = count([5, 6, 7])
            return a + b + c - 7
        }
    "#;
    let program = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    let funcs: Vec<_> = program.funcs.iter().filter(|f| f.name.starts_with("count__")).collect();
    assert_eq!(funcs.len(), 2, "same arguments must not reanalyse a template");
    golda::sir_verify::verify_program(&program).unwrap();
}

#[test]
fn recursive_generic_resolves_in_progress_signature() {
    let src = r#"
        fn steps[T](v: T, n: int) -> int {
            if n <= 0 { return 0 }
            return 1 + steps::[T](v, n - 1)
        }
        fn main() -> int { return steps::[int](0, 3) - 3 }
    "#;
    let program = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    assert_eq!(program.funcs.iter().filter(|f| f.name.starts_with("steps__")).count(), 1);
    golda::sir_verify::verify_program(&program).unwrap();
}

#[test]
fn unused_generic_body_is_not_type_checked_until_instantiated() {
    let prefix = "fn broken[T](x: T) -> int { return true }\n";
    let unused = format!("{prefix} fn main() -> int {{ return 0 }}");
    SinglePassCompiler::new(&unused, TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    let used = format!("{prefix} fn main() -> int {{ return broken::[int](1) }}");
    let err = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).compile_unoptimized().unwrap_err();
    assert_eq!(err.code, "E0100");
}

#[test]
fn generic_instantiation_does_not_reuse_an_ordinary_function_symbol() {
    let src = r#"
        fn marker__int(x: int) -> bool { return false }
        fn marker[T](x: T) -> int { return 7 }
        fn main() -> int {
            if marker__int(2) { return 1 }
            return marker::[int](2) - 7
        }
    "#;
    let program = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    assert!(program.funcs.iter().any(|f| f.name == "marker__int"));
    assert!(program.funcs.iter().any(|f| f.name == "marker__int__spec1"));
    golda::sir_verify::verify_program(&program).unwrap();
}

#[test]
fn generic_specialization_observes_redefined_top_level_constant() {
    let src = r#"
        const VALUE = 1
        fn pick[T](x: T) -> int { return VALUE }
        const FIRST = pick::[int](0)
        const VALUE = 2
        const SECOND = pick::[int](0)
        fn main() -> int { return SECOND - FIRST - 1 }
    "#;
    let program = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    let value = golda::reference_eval::evaluate(&program, "main", &[], &mut 100_000).unwrap();
    assert_eq!(value, golda::reference_eval::Value::Int(0));
}

#[test]
fn generic_specialization_tracks_scoped_comptime_bindings_and_restores_context() {
    let src = r#"
        const X = 3
        fn pick[T](x: T) -> int { return X }
        @fn eval(X: int) -> int { return pick::[int](0) }
        fn main() -> int {
            return @eval(7) + @eval(9) + pick::[int](0) - 19
        }
    "#;
    let program = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    let value = golda::reference_eval::evaluate(&program, "main", &[], &mut 100_000).unwrap();
    assert_eq!(value, golda::reference_eval::Value::Int(0));
    assert_eq!(program.funcs.iter().filter(|f| f.name.starts_with("pick__int")).count(), 3);
}

#[test]
fn reassigning_identical_constant_keeps_generic_cache_valid() {
    let src = r#"
        const X = 3
        fn pick[T](x: T) -> int { return X }
        fn first() -> int { return pick::[int](0) }
        const X = 3
        fn second() -> int { return pick::[int](0) }
        fn main() -> int { return first() + second() - 6 }
    "#;
    let program = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    assert_eq!(program.funcs.iter().filter(|f| f.name.starts_with("pick__int")).count(), 1);
}

#[test]
fn generic_specialization_tracks_outer_generic_constant_bindings() {
    let src = r#"
        fn inner[T](x: T) -> int { return N }
        fn outer[const N: int](a: [int; N]) -> int { return inner::[int](0) }
        fn main() -> int { return outer([1, 2]) + outer([1, 2, 3]) - 5 }
    "#;
    let program = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).compile_unoptimized().unwrap();
    let value = golda::reference_eval::evaluate(&program, "main", &[], &mut 100_000).unwrap();
    assert_eq!(value, golda::reference_eval::Value::Int(0));
}

#[test]
fn generic_specialization_tracks_outer_generic_type_bindings() {
    let src = r#"
        fn inner[T](x: T) -> int { let y: U = x; return 0 }
        fn outer[U](x: U) -> int { return inner::[int](0) }
        fn main() -> int { return outer::[int](2) + outer::[bool](true) }
    "#;
    let err = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).compile_unoptimized().unwrap_err();
    assert_eq!(err.code, "E0100");
}
