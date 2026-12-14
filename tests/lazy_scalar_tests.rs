use golda::ast::TargetOs;
use golda::frontend::SinglePassCompiler;

fn compile(src: &str) -> Result<golda::ast::CompiledProgram, golda::diag::Diagnostic> {
    SinglePassCompiler::new(src, TargetOs::LinuxX86_64).compile_unoptimized()
}

#[test]
fn unused_scalar_function_is_not_type_checked() {
    let src = "fn broken(x: int) -> int { return x + true }\nfn main() -> int { return 0 }";
    let program = compile(src).unwrap();
    assert!(!program.funcs.iter().any(|f| f.name == "broken"));
    let used = src.replace("return 0 }", "return broken(2) }");
    let error = compile(&used).unwrap_err();
    assert_eq!(error.code, "E0100");
    assert_eq!(&used[error.span.start as usize..error.span.end as usize], "+");
}

#[test]
fn called_scalar_function_is_compiled_and_runs() {
    let src = "fn diff(x: int, y: int) -> int { return x - y }\nfn main() -> int { return diff(8, 3) }";
    let program = compile(src).unwrap();
    assert_eq!(program.funcs.iter().filter(|f| f.name == "diff").count(), 1);
    golda::sir_verify::verify_program(&program).unwrap();
    let value = golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap();
    assert_eq!(value, golda::reference_eval::Value::Int(5));
}

#[test]
fn forward_declared_call_is_not_lost() {
    let src = "fn f(x: int) -> int;\nfn main() -> int { return f(4) }\nfn f(x: int) -> int { return x + 1 }";
    let program = compile(src).unwrap();
    assert_eq!(program.funcs.iter().filter(|f| f.name == "f").count(), 1);
    golda::sir_verify::verify_program(&program).unwrap();
}

#[test]
fn duplicate_and_missing_declarations_still_fail() {
    let duplicate = "fn f(x: int) -> int { return x }\nfn f(x: int) -> int { return x }\nfn main() -> int { return 0 }";
    assert_eq!(compile(duplicate).unwrap_err().code, "E0112");
    let missing = "fn f(x: int) -> int;\nfn main() -> int { return 0 }";
    assert_eq!(compile(missing).unwrap_err().code, "E0113");
}

#[test]
fn bodies_with_unsupported_initializers_remain_eager() {
    let src = "fn bad(x: int) -> int { let y = unknown(x); return y }\nfn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0012");
}

#[test]
fn futamura_projection_materializes_the_referenced_function() {
    let src = "fn add(x: int, y: int) -> int { return x + y }\ncomptime compiler = @futamura_2(add)\nfn main() -> int { return 0 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{}: {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name == "add"));
}

#[test]
fn scalar_call_compiles_for_all_targets_and_tiers() {
    let src = "fn diff(x: int, y: int) -> int { return x - y }\nfn main() -> int { return diff(8, 3) - 5 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn unused_scalar_control_flow_is_deferred_and_checked_on_call() {
    let prefix = "fn broken(x: int) -> int { if x > 0 { return true } else { return x } }\n";
    let unused = format!("{prefix}fn main() -> int {{ return 0 }}");
    assert!(!compile(&unused).unwrap().funcs.iter().any(|f| f.name == "broken"));
    let used = format!("{prefix}fn main() -> int {{ return broken(1) }}");
    let error = compile(&used).unwrap_err();
    assert_eq!(error.code, "E0100");
    assert_eq!(&used[error.span.start as usize..error.span.end as usize], "return");
}

#[test]
fn nested_scalar_control_flow_produces_verified_code() {
    let src = r#"
        fn abs(x: int) -> int {
            if x < 0 { return 0 - x } else { return x }
        }
        fn main() -> int { return abs(7) - abs(3) }
    "#;
    let program = compile(src).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(4));
}

#[test]
fn unused_scalar_missing_return_and_loop_body_are_checked_when_used() {
    for body in ["if x > 0 { return x }", "while x > 0 { break } return true"] {
        let prefix = format!("fn broken(x: int) -> int {{ {body} }}\n");
        let unused = format!("{prefix}fn main() -> int {{ return 0 }}");
        assert!(compile(&unused).is_ok(), "{body}");
        let used = format!("{prefix}fn main() -> int {{ return broken(1) }}");
        assert!(compile(&used).is_err(), "{body}");
    }
}

#[test]
fn bodies_with_calls_and_globals_are_not_deferred() {
    let called = "fn bad(x: int) -> int { return unknown(x) }\nfn main() -> int { return 0 }";
    assert_eq!(compile(called).unwrap_err().code, "E0012");
    let global = "fn bad(x: int) -> int { return x + unknown }\nfn main() -> int { return 0 }";
    assert_eq!(compile(global).unwrap_err().code, "E0012");
}

#[test]
fn introspection_materializes_control_flow_and_reports_body_errors() {
    let src = "fn branch(x: int) -> int { if x > 0 { return x } else { return 0 } }\nfn main() -> int { assert(not @is_branchless(branch)); return 0 }";
    let program = compile(src).unwrap();
    assert!(program.funcs.iter().any(|f| f.name == "branch"));
    let invalid = "fn branch(x: int) -> int { if x > 0 { return true } else { return 0 } }\nfn main() -> int { assert(not @is_branchless(branch)); return 0 }";
    assert_eq!(compile(invalid).unwrap_err().code, "E0100");
}

#[test]
fn unclosed_lazy_candidate_is_still_rejected_while_scanning() {
    let src = "fn broken(x: int) -> int { if x > 0 { return x }\n";
    assert!(compile(src).is_err());
}

#[test]
fn condition_types_are_checked_only_when_function_is_needed() {
    let prefix = "fn bad(x: int) -> int { if x + 1 { return 1 } else { return 2 } }\n";
    let unused = format!("{prefix}fn main() -> int {{ return 0 }}");
    assert!(compile(&unused).is_ok());
    let used = format!("{prefix}fn main() -> int {{ return bad(0) }}");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn local_scalar_declarations_are_checked_only_when_called() {
    let prefix = "fn bad(x: int) -> int { let y = true; return x + y }\n";
    let unused = format!("{prefix}fn main() -> int {{ return 0 }}");
    assert!(!compile(&unused).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let used = format!("{prefix}fn main() -> int {{ return bad(1) }}");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn deferred_locals_support_shadowing_and_mutable_loops() {
    let src = r#"
        fn sum(n: int) -> int {
            let mut i: int = 0;
            let mut result: int = 0;
            while i < n {
                let old = result;
                result = old + i;
                i = i + 1;
            }
            return result
        }
        fn main() -> int { return sum(4) }
    "#;
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 10000).unwrap(),
        golda::reference_eval::Value::Int(6));
}

#[test]
fn scanner_never_resolves_a_local_before_its_initializer_or_outside_its_scope() {
    let initializer = "fn bad() -> int { let x = x + 1; return x }\nfn main() -> int { return 0 }";
    assert_eq!(compile(initializer).unwrap_err().code, "E0012");
    let escaped = "fn bad(flag: bool) -> int { if flag { let x = 1; } return x }\nfn main() -> int { return 0 }";
    assert_eq!(compile(escaped).unwrap_err().code, "E0012");
    let shadow = "fn f(x: int) -> int { let x = x + 1; return x }\nfn main() -> int { return f(4) }";
    let program = compile(shadow).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(5));
}

#[test]
fn later_global_does_not_change_initializers() {
    let src = "const value = 3;\nfn f() -> int { let value = value + 1; return value }\nconst value = 99;\nfn main() -> int { return f() }";
    let program = compile(src).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(4));
}

#[test]
fn local_loop_generates_code_for_both_targets_and_all_tiers() {
    let src = "fn sum(n: int) -> int { let mut i: int = 0; let mut s: int = 0; while i < n { s = s + i; i = i + 1; } return s } fn main() -> int { return sum(4) - 6 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn newline_terminated_locals_are_lazy_and_execute_correctly() {
    let prefix = "fn f(x: int) -> int {\n let y = x + 1\n let z: int = y + 2\n return z\n}\n";
    let unused = format!("{prefix}fn main() -> int {{ return 0 }}");
    assert!(!compile(&unused).unwrap().funcs.iter().any(|f| f.name == "f"));
    let used = format!("{prefix}fn main() -> int {{ return f(4) }}");
    let program = compile(&used).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(7));
}

#[test]
fn newline_local_boundary_preserves_errors_and_visibility() {
    let prefix = "fn bad(x: int) -> int {\n let y = x\n return y + true\n}\n";
    let unused = format!("{prefix}fn main() -> int {{ return 0 }}");
    assert!(compile(&unused).is_ok());
    let used = format!("{prefix}fn main() -> int {{ return bad(1) }}");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
    let unknown = "fn bad() -> int {\n let x = x\n return x\n}\nfn main() -> int { return 0 }";
    assert_eq!(compile(unknown).unwrap_err().code, "E0012");
}

#[test]
fn multiline_operator_initializer_falls_back_to_eager_analysis() {
    let src = "fn bad(x: int) -> int {\n let y = x\n + true\n return y\n}\nfn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0100");
}

#[test]
fn closing_brace_terminates_scalar_initializer() {
    let src = "fn f(x: int) -> int { if x > 0 { let y = x } return x } fn main() -> int { return f(3) }";
    let program = compile(src).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(3));
}

#[test]
fn calls_between_scalar_functions_are_lazy_and_materialize_transitively() {
    let defs = "fn inc(x: int) -> int { return x + 1 }\nfn twice(x: int) -> int { let y = inc(x); return inc(y) }\n";
    let unused = format!("{defs}fn main() -> int {{ return 0 }}");
    let program = compile(&unused).unwrap();
    assert!(!program.funcs.iter().any(|f| f.name == "inc" || f.name == "twice"));
    let used = format!("{defs}fn main() -> int {{ return twice(4) }}");
    let program = compile(&used).unwrap();
    assert_eq!(program.funcs.iter().filter(|f| f.name == "inc" || f.name == "twice").count(), 2);
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(6));
}

#[test]
fn recursive_scalar_call_is_materialized_once() {
    let defs = "fn sum(n: int) -> int { if n <= 0 { return 0 } else { return n + sum(n - 1) } }\n";
    let program = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!program.funcs.iter().any(|f| f.name == "sum"));
    let program = compile(&format!("{defs}fn main() -> int {{ return sum(4) }}")).unwrap();
    assert_eq!(program.funcs.iter().filter(|f| f.name == "sum").count(), 1);
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(10));
}

#[test]
fn scalar_call_type_errors_are_delayed_with_the_caller() {
    let defs = "fn inc(x: int) -> int { return x + 1 }\nfn bad(x: int) -> int { return inc(true) }\n";
    assert!(compile(&format!("{defs}fn main() -> int {{ return 0 }}")).is_ok());
    assert_eq!(compile(&format!("{defs}fn main() -> int {{ return bad(1) }}")).unwrap_err().code, "E0100");
}

#[test]
fn later_expression_macro_does_not_rebind_deferred_calls() {
    let src = "fn inc(x: int) -> int { return x + 1 }\nfn wrapper(x: int) -> int { return inc(x) }\nmacro inc(x) => x + 100\nfn main() -> int { return wrapper(3) + inc(3) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(107));
}

#[test]
fn expression_macro_existing_at_definition_keeps_the_eager_path() {
    let src = "fn inc(x: int) -> int { return x + 1 }\nmacro inc(x) => x + true\nfn bad(x: int) -> int { return inc(x) }\nfn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0100");
}

#[test]
fn nested_deferred_calls_preserve_each_definition_time_binding() {
    let src = r#"
        fn leaf(x: int) -> int { return x + 1 }
        fn middle(x: int) -> int { return leaf(x) }
        macro leaf(x) => x + 100
        fn outer(x: int) -> int { return middle(x) }
        macro middle(x) => x + 1000
        fn main() -> int { return outer(2) + leaf(2) + middle(2) }
    "#;
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(1107));
}

#[test]
fn deferred_call_still_resolves_function_before_parameter() {
    let src = "fn f(x: int) -> int { return x + 1 }\nfn g(f: int) -> int { return f(3) + f }\nfn main() -> int { return g(8) }";
    let program = compile(src).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(12));
}

#[test]
fn transitive_call_reports_the_callee_error_in_original_source() {
    let defs = "fn broken(x: int) -> int { return x + true }\nfn wrapper(x: int) -> int { return broken(x) }\n";
    assert!(compile(&format!("{defs}fn main() -> int {{ return 0 }}")).is_ok());
    let src = format!("{defs}fn main() -> int {{ return wrapper(1) }}");
    let err = compile(&src).unwrap_err();
    assert_eq!(err.code, "E0100");
    assert_eq!(&src[err.span.start as usize..err.span.end as usize], "+");
}

#[test]
fn deferred_call_chain_compiles_at_every_tier_and_target() {
    let src = "fn inc(x: int) -> int { return x + 1 } fn twice(x: int) -> int { return inc(inc(x)) } fn main() -> int { return twice(4) - 6 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn later_struct_does_not_change_parameter_before_brace_resolution() {
    let src = "fn f(flag: bool) -> int { if flag { return 1 } else { return 0 } }\nstruct flag { a: int }\nfn main() -> int { return f(true) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(1));
}

#[test]
fn global_scalar_constants_are_captured_at_definition_time() {
    let definitions = "const VALUE = 3;\nfn f(x: int) -> int { let y = VALUE + x; return y }\nconst VALUE = 99;\n";
    let unused = compile(&format!("{definitions}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let program = compile(&format!("{definitions}fn main() -> int {{ return f(4) + VALUE }}")).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(106));
}

#[test]
fn nested_deferred_functions_restore_their_own_constant_contexts() {
    let src = "const VALUE = 2;\nfn earlier(x: int) -> int { return x + VALUE }\nconst VALUE = 7;\nfn later(x: int) -> int { return earlier(x) + VALUE }\nconst VALUE = 20;\nfn main() -> int { return later(1) + VALUE }";
    let program = compile(src).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(30));
}

#[test]
fn deferred_global_is_not_shadowed_by_callers_generic_constant() {
    let src = "const N = 2;\nfn f() -> int { return N }\nfn outer[const N: int](x: int) -> int { return f() + N + x }\nfn main() -> int { return outer::[9](1) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(12));
}

#[test]
fn global_constant_errors_are_deferred_until_called() {
    let defs = "const FLAG = true;\nfn bad(x: int) -> int { return x + FLAG }\n";
    assert!(compile(&format!("{defs}fn main() -> int {{ return 0 }}")).is_ok());
    assert_eq!(compile(&format!("{defs}fn main() -> int {{ return bad(1) }}")).unwrap_err().code, "E0100");
}

#[test]
fn captured_constants_generate_code_for_both_targets_and_all_tiers() {
    let src = "const OFFSET = 3; fn f(x: int) -> int { return x + OFFSET } const OFFSET = 99; fn main() -> int { return f(4) - 7 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn explicitly_pure_scalar_body_is_lazy_and_retains_purity() {
    let defs = "pure fn twice(x: int) -> int { return x * 2 }\n";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "twice"));
    let program = compile(&format!("{defs}fn main() -> int {{ return twice(4) }}")).unwrap();
    assert!(program.funcs.iter().find(|f| f.name == "twice").unwrap().is_pure);
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(8));
}

#[test]
fn pure_scalar_body_checks_effects_when_materialized() {
    let defs = "fn effect(x: int) -> int { println(x); return x }\npure fn bad(x: int) -> int { return effect(x) }\n";
    assert!(compile(&format!("{defs}fn main() -> int {{ return 0 }}")).is_ok());
    assert_eq!(compile(&format!("{defs}fn main() -> int {{ return bad(1) }}")).unwrap_err().code, "E0301");
}

#[test]
fn bake_table_materializes_a_deferred_pure_generator() {
    let src = "pure fn double(x: int) -> int { return x * 2 }\nfn main() -> int { let a = @bake_table(3, double); return a[2] }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name == "double"));
    golda::sir_verify::verify_program(&program).unwrap();
    golda::compile_source_with_options(src, TargetOs::LinuxX86_64, Default::default(), golda::ast::OptTier::O0, None).unwrap();
}

#[test]
fn bake_table_reports_errors_in_deferred_generator() {
    let src = "pure fn bad(x: int) -> int { return x + true }\nfn main() -> int { let a = @bake_table(3, bad); return a[0] }";
    assert_eq!(compile(src).unwrap_err().code, "E0100");
}

#[test]
fn generated_pure_intrinsic_helper_is_materialized_for_comptime_and_runtime() {
    let src = "fn main() -> int { let x = @utf8_seq_len(65); return x - 1 }";
    let program = compile(src).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(0));
    let runtime = "fn length(x: int) -> int { return @utf8_seq_len(x) } fn main() -> int { return length(65) - 1 }";
    golda::compile_source_with_options(runtime, TargetOs::LinuxX86_64, Default::default(), golda::ast::OptTier::O0, None).unwrap();
}

#[test]
fn pure_prototype_allows_lazy_mutual_recursion() {
    let defs = r#"
        pure fn even(n: int) -> bool;
        pure fn odd(n: int) -> bool {
            if n <= 0 { return false } else { return even(n - 1) }
        }
        pure fn even(n: int) -> bool {
            if n <= 0 { return true } else { return odd(n - 1) }
        }
    "#;
    let program = compile(&format!("{defs}\nfn main() -> int {{ return 0 }}")).unwrap();
    assert!(!program.funcs.iter().any(|f| f.name == "even" || f.name == "odd"));
    let used = format!("{defs}\nfn main() -> int {{ if even(6) {{ return 1 }} else {{ return 0 }} }}");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(program.funcs.iter().filter(|f| f.name == "even" || f.name == "odd").count(), 2);
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 10000).unwrap(),
        golda::reference_eval::Value::Int(1));
}

#[test]
fn pure_prototype_called_before_definition_is_still_emitted() {
    let src = "pure fn f(x: int) -> int;\npure fn wrapper(x: int) -> int { return f(x) }\nfn main() -> int { return wrapper(4) }\npure fn f(x: int) -> int { return x + 1 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name == "f"));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(5));
}

#[test]
fn ordinary_prototype_does_not_fabricate_purity() {
    let src = "fn f(x: int) -> int;\npure fn wrapper(x: int) -> int { return f(x) }\nfn f(x: int) -> int { return x }\nfn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0301");
}

#[test]
fn missing_pure_prototype_is_still_rejected_if_caller_unused() {
    let src = "pure fn f(x: int) -> int;\npure fn wrapper(x: int) -> int { return f(x) }\nfn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0113");
}

#[test]
fn mutual_recursion_via_pure_prototype_compiles_all_tiers_and_targets() {
    let src = "pure fn even(n: int) -> bool; pure fn odd(n: int) -> bool { if n <= 0 { return false } else { return even(n - 1) } } pure fn even(n: int) -> bool { if n <= 0 { return true } else { return odd(n - 1) } } fn main() -> int { if even(6) { return 0 } else { return 1 } }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn pure_prototype_signature_conflict_is_not_hidden_by_lazy_caller() {
    let src = "pure fn f(x: int) -> int;\npure fn caller(x: int) -> int { return f(x) }\npure fn f(x: bool) -> int { return 0 }\nfn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0112");
}

#[test]
fn unused_void_function_body_is_not_checked_until_called() {
    let defs = "fn broken(x: int) { let y = x + true; return }\n";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "broken"));
    let used = format!("{defs}fn main() -> int {{ broken(2); return 0 }}");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn void_calls_are_materialized_transitively() {
    let defs = "fn leaf(x: int) -> void { return }\nfn wrapper(x: int) { leaf(x); return }\n";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "leaf" || f.name == "wrapper"));
    let used = format!("{defs}fn main() -> int {{ wrapper(2); return 0 }}");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(program.funcs.iter().filter(|f| f.name == "leaf" || f.name == "wrapper").count(), 2);
    golda::sir_verify::verify_program(&program).unwrap();
    golda::compile_source_with_options(&used, TargetOs::LinuxX86_64, Default::default(), golda::ast::OptTier::O0, None).unwrap();
}

#[test]
fn pure_void_function_checks_effects_when_called() {
    let defs = "fn effect(x: int) -> int { println(x); return x }\npure fn bad(x: int) { effect(x); return }\n";
    assert!(compile(&format!("{defs}fn main() -> int {{ return 0 }}")).is_ok());
    assert_eq!(compile(&format!("{defs}fn main() -> int {{ bad(1); return 0 }}")).unwrap_err().code, "E0301");
}

#[test]
fn void_call_cannot_be_used_as_scalar_initializer() {
    let defs = "fn noop() { return }\nfn bad() -> int { let x = noop(); return x }\n";
    assert!(compile(&format!("{defs}fn main() -> int {{ return 0 }}")).is_ok());
    assert_eq!(compile(&format!("{defs}fn main() -> int {{ return bad() }}")).unwrap_err().code, "E0111");
}

#[test]
fn void_function_rejects_a_return_value_when_called() {
    let defs = "fn bad() -> void { return 1 }\n";
    assert!(compile(&format!("{defs}fn main() -> int {{ return 0 }}")).is_ok());
    assert_eq!(compile(&format!("{defs}fn main() -> int {{ bad(); return 0 }}")).unwrap_err().code, "E0100");
}

#[test]
fn void_call_chain_compiles_at_every_tier_and_target() {
    let src = "fn leaf(x: int) -> void { return } fn wrapper(x: int) { leaf(x); return } fn main() -> int { wrapper(4); return 0 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn fixed_width_scalar_functions_are_deferred_and_checked_when_called() {
    let defs = "fn bad(x: u8) -> u8 { return true }\n";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = format!("{defs}fn main() -> int {{ return bad(1) }}");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn fixed_width_signature_survives_later_type_shadowing() {
    let src = "fn id(x: u8) -> u8 { return x }\nstruct u8 { value: int }\nfn main() -> int { return id(7) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let id = program.funcs.iter().find(|f| f.name == "id").unwrap();
    assert_eq!(id.params[0].1, golda::ast::Type::BitInt { signed: false, bits: 8 });
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(7));
}

#[test]
fn fixed_width_signature_survives_generic_type_shadowing() {
    let src = "fn id(x: u8) -> u8 { return x }\nfn call[u8](x: u8) -> int { let y = id(7); let z: u8 = x; return z + y }\nfn main() -> int { return call::[int](4) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let id = program.funcs.iter().find(|f| f.name == "id").unwrap();
    assert_eq!(id.params[0].1, golda::ast::Type::BitInt { signed: false, bits: 8 });
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(11));
}

#[test]
fn fixed_width_callees_are_materialized_transitively() {
    let src = "fn id(x: u8) -> u8 { return x }\nfn wrapper(x: u8) -> u8 { return id(x) }\nfn main() -> int { return wrapper(7) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(program.funcs.iter().filter(|f| f.name == "id" || f.name == "wrapper").count(), 2);
    golda::sir_verify::verify_program(&program).unwrap();
}

#[test]
fn fixed_width_chain_compiles_for_targets_and_tiers() {
    let src = "fn id(x: u23) -> u23 { return x } fn wrapper(x: u23) -> u23 { return id(x) } fn main() -> int { return wrapper(7) - 7 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn fixed_width_local_type_is_checked_only_when_called() {
    let defs = "fn bad(x: int) -> int { let y: u8 = true; return y }\n";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    assert_eq!(compile(&format!("{defs}fn main() -> int {{ return bad(1) }}")).unwrap_err().code, "E0100");
}

#[test]
fn fixed_width_local_type_survives_later_struct_declaration() {
    let src = "fn f(x: int) -> int { let y: u8 = x; return y }\nstruct u8 { value: int }\nfn main() -> int { return f(7) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let f = program.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(f.locals.iter().any(|local| local.ty == golda::ast::Type::BitInt { signed: false, bits: 8 }));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(7));
}

#[test]
fn fixed_width_local_type_survives_and_restores_generic_context() {
    let src = "fn f(x: int) -> int { let y: u8 = x; return y }\nfn call[u8](x: u8) -> int { let a = f(7); let b: u8 = x; return a + b }\nfn main() -> int { return call::[int](4) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let f = program.funcs.iter().find(|f| f.name == "f").unwrap();
    assert!(f.locals.iter().any(|local| local.ty == golda::ast::Type::BitInt { signed: false, bits: 8 }));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(11));
}

#[test]
fn width_spelling_already_bound_to_struct_stays_eager() {
    let src = "struct u8 { value: int }\nfn f() -> int { let y: u8 = true; return 0 }\nfn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0100");
}

#[test]
fn fixed_width_locals_compile_for_targets_and_tiers() {
    let src = "fn f(x: int) -> int { let y: u23 = x; return y } fn main() -> int { return f(7) - 7 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn bitwise_and_in_returns_and_initializers_is_lazy() {
    let defs = "fn mask(x: int) -> int { let y = x & 7; return (y & 3) + 1 }\n";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "mask"));
    let program = compile(&format!("{defs}fn main() -> int {{ return mask(6) }}")).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(3));
}

#[test]
fn bitwise_and_type_errors_are_deferred() {
    let defs = "fn bad(x: int) -> int { let y = x & true; return y }\n";
    assert!(compile(&format!("{defs}fn main() -> int {{ return 0 }}")).is_ok());
    assert_eq!(compile(&format!("{defs}fn main() -> int {{ return bad(1) }}")).unwrap_err().code, "E0100");
}

#[test]
fn compound_bitwise_and_is_lazy_and_verified() {
    let src = "fn mask(x: int) -> int { let mut y = x; y &= 3; return y } fn main() -> int { return mask(7) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(3));
}

#[test]
fn unary_borrow_is_deferred_without_being_mistaken_for_bitwise_and() {
    for expr in ["&x", "(&x)"] {
        let src = format!("fn bad(x: int) -> int {{ let p = {expr}; return true }} fn main() -> int {{ return 0 }}");
        assert!(!compile(&src).unwrap().funcs.iter().any(|f| f.name == "bad"));
        let used = src.replace("return 0 }", "return bad(1) }");
        let lazy = compile(&used).unwrap_err();
        let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
}

#[test]
fn bitwise_and_compiles_for_targets_and_tiers() {
    let src = "fn mask(x: int) -> int { let mut y = x & 7; y &= 3; return y } fn main() -> int { return mask(6) - 2 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn local_scalar_const_is_lazy_and_checked_when_called() {
    let defs = "fn bad(x: int) -> int { const n = x; return n }\n";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    assert_eq!(compile(&format!("{defs}fn main() -> int {{ return bad(1) }}")).unwrap_err().code, "E0402");
}

#[test]
fn local_const_supports_newlines_and_lazy_pure_calls() {
    let src = "pure fn twice(x: int) -> int { return x * 2 }\nfn f(x: int) -> int {\n let y = x + 1\n const n: int = twice(3)\n return y + n\n}\nfn main() -> int { return f(4) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(11));
}

#[test]
fn local_const_initializer_uses_preexisting_shadowed_global() {
    let src = "const N = 3;\nfn f() -> int { const N: u8 = N + 1; return N }\nconst N = 90;\nstruct u8 { value: int }\nfn main() -> int { return f() }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(),
        golda::reference_eval::Value::Int(4));
}

#[test]
fn local_const_does_not_escape_its_block() {
    let src = "fn bad(x: int) -> int { if x > 0 { const k = 1; } return k } fn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0012");
}

#[test]
fn local_const_compiles_for_targets_and_tiers() {
    let src = "fn f(x: int) -> int { const C: u23 = 3 + 4; return x + C } fn main() -> int { return f(4) - 11 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn unmatched_parentheses_in_unused_bodies_are_rejected() {
    for body in [
        "return (x + 1",
        "return x + 1)",
        "if (x > 0 { return x } return 0",
        "let y = (x + 1; return y",
        "const y = (1 + 2; return y",
        "let y = 1); return y",
    ] {
        let src = format!("fn broken(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "unmatched delimiters accepted: {body}");
    }
}

#[test]
fn balanced_parentheses_remain_lazy_in_bodies_and_initializers() {
    let src = "fn f(x: int) -> int { let y = ((x + 1) * (2 + 3)); if (y > 0) { return (y) } return 0 } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("return 0 } fn main() -> int { return 0", "return 0 } fn main() -> int { return f(2)");
    let program = compile(&used).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(15));
}

#[test]
fn scalar_for_loops_are_lazy_and_execute() {
    let src = "fn sum(n: int) -> int { let mut total = 0; for i in 0..(n) { for j in 0..=1 { total += i + j } } return total } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "sum"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return sum(3) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(9));
}

#[test]
fn scalar_for_loop_errors_are_checked_when_called() {
    for body in ["for i in 0..3 { i += 1 } return 0", "for i in false..3 { return i } return 0"] {
        let prefix = format!("fn bad() -> int {{ {body} }} ");
        assert!(compile(&format!("{prefix}fn main() -> int {{ return 0 }}")).is_ok());
        assert!(compile(&format!("{prefix}fn main() -> int {{ return bad() }}")).is_err());
    }
}

#[test]
fn scalar_for_loop_variable_scope_and_bound_binding_are_preserved() {
    let src = "const i = 2; fn f() -> int { let mut result = 0; for i in i..4 { result += i } return result } const i = 100; fn main() -> int { return f() }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(5));
    let leaked = "fn f() -> int { for i in 0..2 { } return i } fn main() -> int { return 0 }";
    assert_eq!(compile(leaked).unwrap_err().code, "E0012");
    let bad_bound = "fn f() -> int { for i in i..2 { } return 0 } fn main() -> int { return 0 }";
    assert_eq!(compile(bad_bound).unwrap_err().code, "E0012");
}

#[test]
fn scalar_for_loops_compile_for_targets_and_tiers() {
    let src = "fn sum(n: int) -> int { let mut s = 0; for i in 0..(n) { s += i } return s } fn main() -> int { return sum(3) - 3 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn float_scalar_functions_are_lazy_and_checked_when_called() {
    let prefix = "fn bad(x: float) -> float { return x + true } ";
    let unused = compile(&format!("{prefix}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    assert_eq!(compile(&format!("{prefix}fn main() -> int {{ bad(1.0); return 0 }}")).unwrap_err().code, "E0100");
}

#[test]
fn float_scalar_calls_locals_and_constants_keep_definition_bindings() {
    let src = "const SCALE = 2.5; pure fn scale(x: float) -> float { return x * SCALE } fn f(x: float) -> float {\n let n: float = 1.5\n const delta: float = 0.5\n return scale(x + n) + delta\n} const SCALE = 100.0; fn main() -> int { f(0.5); return 0 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "f", &[golda::reference_eval::Value::FloatBits(0.5f64.to_bits())], &mut 1000).unwrap(), golda::reference_eval::Value::FloatBits(5.5f64.to_bits()));
}

#[test]
fn float_scalar_compile_for_targets_and_tiers() {
    let src = "fn f(x: float) -> float { let y: float = 1.5; return x * y + 0.5 } fn main() -> int { f(2.0); return 0 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn float_constants_and_purity_are_checked_when_materialized() {
    let src = "pure fn f(x: float) -> float { const c: float = x; return PI + c } fn main() -> int { return 0 }";
    let program = compile(src).unwrap();
    assert!(!program.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("return 0 }", "f(1.0); return 0 }");
    assert_eq!(compile(&used).unwrap_err().code, "E0402");
}

#[test]
fn float_alias_signatures_are_lazy_and_type_checked_when_called() {
    for ty in ["f32", "f64"] {
        let src = format!("fn f(x: {ty}) -> {ty} {{ return x + true }} fn main() -> int {{ return 0 }}");
        let unused = compile(&src).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{ty}");
        let used = src.replace("return 0 }", "f(1.0); return 0 }");
        assert_eq!(compile(&used).unwrap_err().code, "E0100", "{ty}");
    }
}

#[test]
fn float_alias_bindings_survive_later_structs_and_generic_context() {
    for (ty, expected) in [("f32", golda::ast::Type::F32), ("f64", golda::ast::Type::float())] {
        let src = format!("fn id(x: {ty}) -> {ty} {{ let y: {ty} = x; return y }} struct {ty} {{ value: int }} fn main() -> int {{ id(1.5); return 0 }}");
        let program = compile(&src).unwrap_or_else(|e| panic!("{ty}: {} {}", e.code, e.title));
        let id = program.funcs.iter().find(|f| f.name == "id").unwrap();
        assert_eq!(id.params[0].1, expected);
        assert!(id.locals.iter().any(|local| local.ty == expected));
        golda::sir_verify::verify_program(&program).unwrap();
        let generic = format!("fn id(x: {ty}) -> {ty} {{ let y: {ty} = x; return y }} fn call[{ty}](x: {ty}) -> int {{ id(1.5); let z: {ty} = x; return z }} fn main() -> int {{ return call::[int](4) }}");
        let program = compile(&generic).unwrap_or_else(|e| panic!("{ty}: {} {}", e.code, e.title));
        let id = program.funcs.iter().find(|f| f.name == "id").unwrap();
        assert_eq!(id.params[0].1, expected);
        assert!(id.locals.iter().any(|local| local.ty == expected));
        golda::sir_verify::verify_program(&program).unwrap();
    }
}

#[test]
fn float_alias_preexisting_struct_still_uses_eager_analysis() {
    for ty in ["f32", "f64"] {
        let src = format!("struct {ty} {{ value: int }} fn bad() -> int {{ let x: {ty} = true; return 0 }} fn main() -> int {{ return 0 }}");
        assert_eq!(compile(&src).unwrap_err().code, "E0100", "{ty}");
    }
}

#[test]
fn float_alias_transitive_calls_compile_for_targets_and_tiers() {
    for ty in ["f32", "f64"] {
        let src = format!("fn id(x: {ty}) -> {ty} {{ let y: {ty} = x; return y }} fn wrap(x: {ty}) -> {ty} {{ return id(x) }} fn main() -> int {{ wrap(1.5); return 0 }}");
        let program = compile(&src).unwrap_or_else(|e| panic!("{ty}: {} {}", e.code, e.title));
        assert!(program.funcs.iter().any(|f| f.name == "id"));
        assert!(program.funcs.iter().any(|f| f.name == "wrap"));
        golda::sir_verify::verify_program(&program).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None)
                    .unwrap_or_else(|e| panic!("{ty} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn isize_and_usize_signatures_and_locals_are_lazy() {
    for ty in ["isize", "usize"] {
        let src = format!("fn bad(x: {ty}) -> {ty} {{ let y: {ty} = true; return y }} fn main() -> int {{ return 0 }}");
        let program = compile(&src).unwrap();
        assert!(!program.funcs.iter().any(|f| f.name == "bad"), "{ty}");
        let called = src.replace("return 0 }", "bad(1); return 0 }");
        assert_eq!(compile(&called).unwrap_err().code, "E0100", "{ty}");
    }
}

#[test]
fn isize_bindings_survive_later_struct_and_generic_context() {
    let src = "fn id(x: isize) -> isize { let y: isize = x; return y } struct isize { value: int } fn main() -> int { return id(7) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let id = program.funcs.iter().find(|f| f.name == "id").unwrap();
    assert_eq!(id.params[0].1, golda::ast::Type::int());
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(7));
    let src = "fn id(x: isize) -> isize { let y: isize = x; return y } fn call[isize](x: isize) -> int { let y = id(7); let z: isize = x; return y + z } fn main() -> int { return call::[int](4) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(11));
}

#[test]
fn isize_preexisting_struct_stays_eager() {
    let src = "struct isize { value: int } fn bad() -> int { let x: isize = true; return 0 } fn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0100");
}

#[test]
fn isize_usize_calls_compile_for_targets_and_tiers() {
    for ty in ["isize", "usize"] {
        let src = format!("fn id(x: {ty}) -> {ty} {{ let y: {ty} = x; return y }} fn wrap(x: {ty}) -> {ty} {{ return id(x) }} fn main() -> int {{ return wrap(7) - 7 }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None)
                    .unwrap_or_else(|e| panic!("{ty} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn missing_for_range_bounds_are_syntax_errors_even_when_unused() {
    for header in ["..3", "0..", "0 + ..3", "0..1 +", "..=3", "0..="] {
        let src = format!("fn broken() -> int {{ for i in {header} {{ }} return 0 }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "invalid range accepted: {header}");
    }
}

#[test]
fn valid_computed_for_bounds_remain_lazy() {
    let src = "pure fn identity(x: int) -> int { return x } fn sum(n: int) -> int { let mut total = 0; for i in identity(0)..=(identity(n) - 1) { total += i } return total } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "sum"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return sum(4) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(6));
}

#[test]
fn parenthesized_multiline_initializers_are_lazy_and_execute() {
    let src = "const K = 4; pure fn twice(x: int) -> int { return x * 2 } fn f(x: int) -> int {\n let y = (\n  twice(\n    x + K\n  )\n  + 1\n )\n const c = (\n  2 +\n  3\n )\n return y + c\n} const K = 99; fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(2) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(18));
}

#[test]
fn multiline_initializer_errors_are_deferred_and_scope_is_preserved() {
    let prefix = "fn bad(x: int) -> int { let y = (\n x + true\n ); return y } ";
    let unused = compile(&format!("{prefix}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    assert_eq!(compile(&format!("{prefix}fn main() -> int {{ return bad(1) }}")).unwrap_err().code, "E0100");
    let leaked = "fn bad(x: int) -> int { if x > 0 { let y = (\n x + 1\n ) } return y } fn main() -> int { return 0 }";
    assert_eq!(compile(leaked).unwrap_err().code, "E0012");
}

#[test]
fn multiline_initializers_compile_for_targets_and_tiers() {
    let src = "fn f(x: int) -> int { let y = (\n x * 2\n + 1\n ); return y } fn main() -> int { return f(3) - 7 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn missing_operands_in_unused_bodies_are_syntax_errors() {
    for body in ["return x + ;", "return x * }", "return (x + )", "if x > { return x } return 0", "while { break } return 0", "x += ; return 0", "return id(x + , x)"] {
        let src = format!("fn id(a: int, b: int) -> int {{ return a + b }} fn bad(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "missing operand accepted: {body}");
    }
}

#[test]
fn valid_unary_operators_empty_calls_and_void_returns_stay_lazy() {
    let src = "pure fn one() -> int { return 1 } fn f(x: int) -> int { let y = -one(); if not (x == 0) { return y + ~x } return y } fn noop() -> void { return } fn main() -> int { return 0 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!program.funcs.iter().any(|f| f.name == "f" || f.name == "noop"));
}

#[test]
fn unary_scalar_intrinsics_are_lazy_and_checked_when_used() {
    let src = "fn bad(x: int) -> int { if @likely(x) { return @abs(x) } return 0 } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad(1) }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn unary_scalar_intrinsics_work_in_locals_and_conditions() {
    let src = "pure fn f(x: int) -> int { let n = @abs(x); if @likely(n > 2) { return @pop_count(n) } return 0 } fn main() -> int { return f(-7) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(3));
}

#[test]
fn binary_scalar_intrinsics_are_lazy_and_execute() {
    let src = "fn f(x: int) -> int { let y = @max(x, 3); return @min(y + 1, 8) } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(5) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(6));
}

#[test]
fn unsupported_and_user_intrinsics_remain_eager() {
    let compile_error = "fn f() -> int { @compile_error(\"fail\"); return 0 } fn main() -> int { return 0 }";
    assert!(!compile(compile_error).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert_eq!(compile(&compile_error.replace("fn main() -> int { return 0 }", "fn main() -> int { return f() }")).unwrap_err().code, "E0405");
    let user = "@fn foo(x) => x + true\nfn f(x: int) -> int { return @foo(x) } fn main() -> int { return 0 }";
    assert!(!compile(user).unwrap().funcs.iter().any(|f| f.name == "f"));
    let used = user.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(1) }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
    let reserved = "@fn abs(x) => x\nfn main() -> int { return 0 }";
    assert_eq!(compile(reserved).unwrap_err().code, "E0801");
}

#[test]
fn scalar_intrinsics_compile_for_all_targets_and_tiers() {
    let src = "fn f(x: int) -> int { let a = @abs(x); let b = @max(a, 3); if @likely(b > 0) { return @min(b, 8) } return 0 } fn main() -> int { return f(-5) - 5 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn invalid_scalar_intrinsic_arity_is_reported_for_unused_functions() {
    for expr in ["@abs()", "@abs(1, 2)", "@min(1)", "@min(1,)", "@max(, 2)", "@max(1, 2, 3)"] {
        for initializer in [false, true] {
            let body = if initializer { format!("let n = {expr}; return n") } else { format!("return {expr}") };
            let src = format!("fn bad() -> int {{ {body} }} fn main() -> int {{ return 0 }}");
            assert!(compile(&src).is_err(), "invalid intrinsic arity accepted: {body}");
        }
    }
}

#[test]
fn nested_scalar_intrinsic_arguments_are_lazy() {
    let src = "pure fn add(a: int, b: int) -> int { return a + b } fn f(x: int) -> int { let y = @max(@abs(x), add(2, 3)); return @min(y, 7) } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(-6) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(6));
}

#[test]
fn float_intrinsics_are_deferred_and_materialized_transitively() {
    let src = "fn calc(x: float) -> float { let y = @sqrt(x); return @fma(y, 2.0, 1.0) } fn wrap(x: float) -> float { return calc(x) } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "calc" || f.name == "wrap"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { wrap(9.0); return 0 }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "wrap", &[golda::reference_eval::Value::FloatBits(9.0f64.to_bits())], &mut 1000).unwrap(), golda::reference_eval::Value::FloatBits(7.0f64.to_bits()));
}

#[test]
fn ternary_scalar_intrinsics_are_lazy_and_execute() {
    let src = "fn f(x: int) -> int { let y = @clamp(x, 1, 8); return @select(y > 4, y, 4) } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(12) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(8));
}

#[test]
fn ternary_and_float_intrinsics_check_arity_before_deferral() {
    for expr in ["@sqrt()", "@sqrt(1.0, 2.0)", "@clamp(1, 2)", "@clamp(1, 2, 3, 4)", "@select(true, 1,)", "@fma(1.0, 2.0)"] {
        for initializer in [false, true] {
            let body = if initializer { format!("let n = {expr}; return 0") } else { format!("{expr}; return 0") };
            let src = format!("fn bad() -> int {{ {body} }} fn main() -> int {{ return 0 }}");
            assert!(compile(&src).is_err(), "invalid intrinsic arity accepted: {body}");
        }
    }
}

#[test]
fn scalar_intrinsic_argument_type_error_is_deferred() {
    let src = "fn bad(x: int) -> int { let y = @clamp(x, 1, 8); return y + true } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad(1) }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn ternary_and_float_intrinsics_compile_for_targets_and_tiers() {
    let src = "fn calc(x: float) -> float { return @fma(@sqrt(x), 2.0, 1.0) } fn bounded(x: int) -> int { return @select(x > 0, @clamp(x, 1, 8), 1) } fn main() -> int { calc(9.0); return bounded(5) - 5 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn arithmetic_intrinsics_are_lazy_and_checked_when_used() {
    for intrinsic in ["overflow_add", "overflow_sub", "overflow_mul"] {
        let src = format!("fn bad(x: int) -> int {{ let b = @{intrinsic}(x, 1); return b + true }} fn main() -> int {{ return 0 }}");
        let program = compile(&src).unwrap_or_else(|e| panic!("{intrinsic}: {} {}", e.code, e.title));
        assert!(!program.funcs.iter().any(|f| f.name == "bad"));
        let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad(1) }");
        assert_eq!(compile(&used).unwrap_err().code, "E0100", "{intrinsic}");
    }
    for intrinsic in ["div_trunc", "div_floor", "div_exact", "mod_floor"] {
        let src = format!("fn bad(x: int) -> int {{ return @{intrinsic}(x, 2) + true }} fn main() -> int {{ return 0 }}");
        let program = compile(&src).unwrap_or_else(|e| panic!("{intrinsic}: {} {}", e.code, e.title));
        assert!(!program.funcs.iter().any(|f| f.name == "bad"));
        let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad(1) }");
        assert_eq!(compile(&used).unwrap_err().code, "E0100", "{intrinsic}");
    }
}

#[test]
fn arithmetic_intrinsics_preserve_constant_folding() {
    let src = "const N = -7; fn f() -> int { let a = @div_floor(N, 3); let b = @mod_floor(N, 3); if @overflow_add(1, 2) { return 100 } return a * 10 + b } const N = 7; fn main() -> int { return f() }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(-28));
}

#[test]
fn malformed_new_arithmetic_intrinsics_stay_eager() {
    for intrinsic in ["overflow_add", "overflow_sub", "overflow_mul", "div_trunc", "div_floor", "div_exact", "mod_floor"] {
        for args in ["1", "1,", "1, 2, 3"] {
            let src = format!("fn bad() -> int {{ @{intrinsic}({args}); return 0 }} fn main() -> int {{ return 0 }}");
            assert!(compile(&src).is_err(), "@{intrinsic}({args}) was accepted");
        }
    }
}

#[test]
fn scalar_intrinsics_in_for_bounds_are_lazy_and_execute() {
    let src = "const LIMIT = 4; fn f(x: int) -> int { let mut total = 0; for i in @max(0, 1)..@min(x, LIMIT) { total += i } return total } const LIMIT = 99; fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(8) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(6));
}

#[test]
fn for_bound_intrinsic_errors_and_unsupported_intrinsics_are_eager() {
    for bound in ["@max(1)", "@max(1,)"] {
        let src = format!("fn f() -> int {{ for i in 0..{bound} {{ }} return 0 }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "invalid or unsupported bound accepted: {bound}");
    }
}

#[test]
fn arithmetic_and_for_bound_intrinsics_compile_for_targets_and_tiers() {
    let src = "fn sum(n: int) -> int { let mut s = 0; for i in 0..@min(n, 4) { s += i } if @overflow_add(s, 1) { return 0 } return @div_trunc(s, 2) } fn main() -> int { return sum(4) - 3 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn string_signatures_and_literals_are_lazy_and_checked_when_called() {
    let src = "fn bad(s: str) -> bool { return s + true } fn main() -> int { return 0 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!program.funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { bad(\"a\"); return 0 }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn string_literals_and_constants_are_interned_when_materialized() {
    let src = "const GREETING = \"hello\"; fn eq(s: str) -> bool { let t: str = GREETING; return s == t } fn wrap(s: str) -> bool { return eq(s) } const GREETING = \"later\"; fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "eq" || f.name == "wrap"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { if wrap(\"hello\") { return 7 } return 1 }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name == "eq"));
    assert!(program.funcs.iter().any(|f| f.name == "wrap"));
    assert!(program.strings.iter().any(|s| s == "hello"));
    golda::sir_verify::verify_program(&program).unwrap();
}

#[test]
fn string_function_chain_compiles_for_targets_and_tiers() {
    let src = "fn id(s: str) -> str { let t: str = s; return t } fn eq(s: str) -> bool { return id(s) == \"hi\" } fn main() -> int { if eq(\"hi\") { return 0 } return 1 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn string_functions_execute_with_definition_time_constants() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const WORD = \"hello\"; fn id(s: str) -> str { return s } fn check(s: str) -> bool { let name: str = WORD; return id(s) == name } const WORD = \"changed\"; fn main() -> int { if check(\"hello\") { return 17 } return 1 }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let path = std::env::temp_dir().join(format!("golda_lazy_string_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(17));
}

#[test]
fn string_locals_constants_and_pure_prototypes_are_deferred() {
    let src = "const WORD = \"Привет\"; pure fn id(s: str) -> str; fn check(s: str) -> bool {\n const word: str = WORD\n let copy: str = id(s)\n return copy == word\n} pure fn id(s: str) -> str { return s } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "check"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { if check(\"Привет\") { return 0 } return 1 }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name == "check"));
    golda::sir_verify::verify_program(&program).unwrap();
}

#[test]
fn unsupported_string_methods_remain_eager() {
    let src = "fn bad(s: str) -> int { return s.no_such_method() } fn main() -> int { return 0 }";
    assert!(compile(src).is_err());
}

#[test]
fn regex_generated_string_helpers_are_materialized_before_direct_sir_calls() {
    let src = "fn matches(s: str) -> bool { return @regex_match(\"^(ab|a)+b$\", s) } fn find(s: str) -> int { return @regex_find(\"[0-9]+\", s) } fn leaf(x: int) -> int { return x + 1 } fn main() -> int { if matches(\"aab\") { find(\"a42\"); return @code_size_of(leaf) - @code_size_of(leaf) } return 1 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    golda::compile_source_with_options(src, TargetOs::LinuxX86_64, Default::default(), golda::ast::OptTier::O0, None)
        .unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
}

#[test]
fn math_and_optimization_intrinsics_are_lazy_and_checked_when_used() {
    for expr in ["@black_box(x) + true", "@ulp_bound(x) + true", "@fast_math(x + true)"] {
        let src = format!("fn bad(x: float) -> float {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let unused = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
        let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { bad(1.0); return 0 }");
        assert_eq!(compile(&used).unwrap_err().code, "E0100", "{expr}");
    }
}

#[test]
fn fast_math_and_black_box_preserve_lowering_and_execution() {
    let src = "fn f(x: float) -> float { let y = @black_box(x); return @fast_math(y * 2.0 + 1.0) } fn ulps(x: float) -> int { return @ulp_bound(x) } fn main() -> int { f(3.0); return ulps(3.0) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "f", &[golda::reference_eval::Value::FloatBits(3.0f64.to_bits())], &mut 1000).unwrap(), golda::reference_eval::Value::FloatBits(7.0f64.to_bits()));
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(0));
}

#[test]
fn math_intrinsic_arity_errors_remain_eager() {
    for name in ["black_box", "fast_math", "ulp_bound"] {
        for args in ["", "1, 2"] {
            let src = format!("fn bad() -> int {{ @{name}({args}); return 0 }} fn main() -> int {{ return 0 }}");
            assert!(compile(&src).is_err(), "@{name}({args}) should be rejected");
        }
    }
}

#[test]
fn intrinsic_lookahead_budget_falls_back_to_eager_analysis() {
    let expr = format!("{}true", "1 + ".repeat(520));
    let src = format!("fn bad() -> int {{ return @abs({expr}) }} fn main() -> int {{ return 0 }}");
    assert_eq!(compile(&src).unwrap_err().code, "E0100");
    let short = "fn bad(x: int) -> int { return @abs(x + true) } fn main() -> int { return 0 }";
    let program = compile(short).unwrap();
    assert!(!program.funcs.iter().any(|f| f.name == "bad"));
}

#[test]
fn math_intrinsics_compile_for_targets_and_tiers() {
    let src = "fn f(x: float) -> float { return @fast_math(@black_box(x) * 2.0 + 1.0) } fn ulps(x: float) -> int { return @ulp_bound(x) } fn main() -> int { f(3.0); return ulps(3.0) }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn platform_intrinsics_are_lazy_and_target_specific() {
    let src = "fn is_windows() -> bool { return @target_os() == \"windows\" } fn abi() -> str { return @target_abi() } fn main() -> int { if is_windows() { abi(); return 1 } return 0 }";
    let unused_src = "fn f() -> str { return @target_os() } fn main() -> int { return 0 }";
    let unused = compile(unused_src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    for (target, expected, abi) in [(TargetOs::LinuxX86_64, false, "sysv"), (TargetOs::WindowsX86_64, true, "win64")] {
        let program = SinglePassCompiler::new(src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{target:?}: {} {}", e.code, e.title));
        golda::sir_verify::verify_program(&program).unwrap();
        assert_eq!(golda::reference_eval::evaluate(&program, "is_windows", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Bool(expected));
        assert!(program.strings.iter().any(|s| s == abi));
    }
}

#[test]
fn cpu_feature_intrinsic_captures_definition_time_string() {
    let cpu = golda::cpu::CpuFeatures::baseline();
    let expected = cpu.has_feature("sse2");
    let src = "const FEATURE = \"sse2\"; fn feature() -> bool { return @cpu_has(FEATURE) } const FEATURE = \"not-a-real-feature\"; fn main() -> int { if feature() { return 1 } return 0 }";
    let program = SinglePassCompiler::with_cpu_and_tier(src, TargetOs::LinuxX86_64, cpu, golda::ast::OptTier::O0).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "feature", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Bool(expected));
    let prefix = "fn bad(s: str) -> bool { return @cpu_has(s) } ";
    let unused = compile(&format!("{prefix}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    assert_eq!(compile(&format!("{prefix}fn main() -> int {{ bad(\"sse2\"); return 0 }}")).unwrap_err().code, "E0402");
}

#[test]
fn source_location_intrinsics_keep_original_function_context() {
    let src = "\nfn lineno() -> int {\n    return @line()\n}\nfn column() -> int { return @column() }\nfn called_name() -> str { return @fn_name() }\nfn main() -> int { called_name(); return lineno() + column() }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "lineno", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(3));
    let line = src.lines().nth(4).unwrap();
    let column = line.find("@column").unwrap() as i64 + 1;
    assert_eq!(golda::reference_eval::evaluate(&program, "column", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(column));
    assert!(program.strings.iter().any(|s| s == "called_name"));
}

#[test]
fn noarg_intrinsic_arity_and_contextual_intrinsics_stay_eager() {
    for name in ["line", "target_os", "fn_name", "opt_tier"] {
        let src = format!("fn bad() -> int {{ @{name}(1); return 0 }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "@{name}(1) should fail");
    }
    let contextual = "fn bad() -> int { if @has_fn(\"later\") { return 1 + true } return 0 } fn main() -> int { return 0 }";
    assert!(!compile(contextual).unwrap().funcs.iter().any(|f| f.name == "bad"));
    assert_eq!(compile(&contextual.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad() }")).unwrap_err().code, "E0100");
}

#[test]
fn platform_and_source_intrinsics_compile_for_targets_and_tiers() {
    let src = "fn platform() -> bool { return @target_os() == \"linux\" } fn where_am_i() -> int { let n = @line(); return n + @column() + @opt_tier() } fn main() -> int { if platform() { return where_am_i() } return 0 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn simple_type_queries_are_lazy_and_execute() {
    let src = "fn query() -> int { let a = @size_of(int); let b = @bit_size_of(u23); let c = @align_of(str); if @is_unsigned(u23) { return a + b + c } return 0 } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "query"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return query() }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(39));
}

#[test]
fn type_equality_and_nested_queries_are_deferred() {
    let src = "fn equal() -> bool { return @type_eq(f64, float) and @is_float(f32) } fn f() -> int { return @max(@size_of(int), 1) } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "equal" || f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { if equal() { return f() } return 1 }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(8));
}

#[test]
fn type_query_bindings_survive_later_struct_and_generic_shadowing() {
    let src = "fn bits() -> int { return @bit_size_of(u8) } struct u8 { value: int } fn main() -> int { return bits() }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(8));
    let generic = "fn bits() -> int { return @bit_size_of(u8) } fn call[u8](x: u8) -> int { let a = bits(); let b: u8 = x; return a + b } fn main() -> int { return call::[int](4) }";
    let program = compile(generic).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(12));
}

#[test]
fn ambiguous_or_malformed_type_queries_remain_eager() {
    let shadowed = "fn bad(u8: int) -> int { return @size_of(u8) + true } fn main() -> int { return 0 }";
    let unused = compile(shadowed).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = shadowed.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad(1) }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
    let user_type = "struct u8 { value: int } fn bad() -> int { return @size_of(u8) + true } fn main() -> int { return 0 }";
    assert_eq!(compile(user_type).unwrap_err().code, "E0100");
    for query in ["@size_of()", "@size_of(int, bool)", "@type_eq(int)", "@type_eq(int,)"] {
        let src = format!("fn bad() -> int {{ {query}; return 0 }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "malformed query accepted: {query}");
    }
}

#[test]
fn simple_type_queries_compile_for_targets_and_tiers() {
    let src = "fn f() -> int { let n = @bit_size_of(u23); if @type_eq(f32, f32) { return n } return 0 } fn main() -> int { return f() - 23 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn type_queries_accept_local_values_and_literals_lazily() {
    let src = "fn inspect(x: int) -> int { let s: str = \"hello\"; let n = @size_of(s); if @is_int(x) and @type_eq(float, 1.0) and @is_str(\"text\") { return n } return 0 } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "inspect"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return inspect(3) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "inspect", &[golda::reference_eval::Value::Int(3)], &mut 1000), Err(golda::reference_eval::EvalError::Unsupported));
    let int_only = "fn inspect(x: int) -> int { if @is_int(x) and @type_eq(float, 1.0) { return @size_of(x) } return 0 } fn main() -> int { return inspect(3) }";
    let program = compile(int_only).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(8));
}

#[test]
fn parenthesized_global_value_type_queries_capture_definition_context() {
    let src = "const VALUE = 7; fn f() -> bool { return @is_int(((VALUE))) and @type_eq((VALUE), 7) } const VALUE = \"later\"; struct VALUE { x: int } fn main() -> int { if f() { return 5 } return 0 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(5));
}

#[test]
fn type_query_locals_obey_visibility_and_shadowing() {
    let src = "const u8 = 7; fn f() -> int { let u8: float = 1.0; if @is_float(u8) { return @size_of(u8) } return 0 } struct u8 { value: int } fn main() -> int { return f() }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(8));
    let leaked = "fn f(x: int) -> int { if x > 0 { let a = 1 } if @is_int(a) { return 1 } return 0 } fn main() -> int { return 0 }";
    assert_eq!(compile(leaked).unwrap_err().code, "E0012");
}

#[test]
fn ambiguous_type_query_expressions_continue_to_use_eager_parser() {
    for arg in ["missing", "(missing)"] {
        let src = format!("const GLOBAL = 1; fn bad() -> int {{ @size_of({arg}); return true }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "ambiguous query unexpectedly deferred: {arg}");
    }
}

#[test]
fn type_queries_with_values_compile_for_targets_and_tiers() {
    let src = "const OLD = 5; fn f(x: int) -> int { let n = @size_of(x); if @is_int((OLD)) and @type_eq(x, int) { return n } return 0 } const OLD = \"later\"; fn main() -> int { return f(1) - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn unary_values_in_type_queries_are_lazy_and_checked_when_called() {
    let src = "fn f(x: int, b: bool) -> int { let n = @size_of(-x); if @is_bool(not b) and @is_int(~x) and @is_int(-3) { return n } return 0 } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(2, true) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(8));
    let bad = "fn f(b: bool) -> int { return @size_of(-b) } fn main() -> int { return 0 }";
    let unused = compile(bad).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = bad.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(true) }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn unary_global_type_queries_keep_original_constant_binding() {
    let src = "const VAL = 7; fn f() -> bool { return @is_int(-VAL) and @type_eq(-VAL, -7) } const VAL = \"late\"; struct VAL { value: int } fn main() -> int { if f() { return 1 } return 0 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(1));
}

#[test]
fn type_queries_in_for_bounds_are_lazy_and_capture_types() {
    let src = "fn count() -> int { let mut n = 0; for i in 0..@size_of(u8) { n += 1 } return n } struct u8 { value: int } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "count"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return count() }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(1));
}

#[test]
fn type_queries_in_for_bounds_respect_scope_and_eager_fallback() {
    let src = "fn f(x: int) -> int { let mut n = 0; for x in 0..@size_of(x) { n += 1 } return n } fn main() -> int { return f(3) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(8));
    let unbound = "fn f() -> int { for i in 0..@size_of(i) { } return 0 } fn main() -> int { return 0 }";
    assert_eq!(compile(unbound).unwrap_err().code, "E0012");
    let deferred = "fn f() -> int { for i in 0..@compile_error(\"bad\") { } return 0 } fn main() -> int { return 0 }";
    assert!(!compile(deferred).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert_eq!(compile(&deferred.replace("fn main() -> int { return 0 }", "fn main() -> int { return f() }")).unwrap_err().code, "E0405");
}

#[test]
fn unary_type_queries_and_for_bounds_compile_for_targets_and_tiers() {
    let src = "const C = 7; fn f(x: int) -> int { let mut n = 0; for i in 0..@size_of(-x) { n += 1 } if @type_eq(-C, -7) { return n } return 0 } const C = 9; fn main() -> int { return f(1) - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn bare_global_type_queries_keep_value_binding_across_later_types() {
    let src = "const VALUE = 7; fn f() -> bool { return @is_int(VALUE) and @type_eq(VALUE, 7) } const VALUE = \"later\"; struct VALUE { x: int } fn main() -> int { if f() { return 5 } return 0 }";
    let unused_src = "const VALUE = 7; fn f() -> bool { return @is_int(VALUE) } fn main() -> int { return 0 }";
    let unused = compile(unused_src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(5));
}

#[test]
fn nested_bare_value_queries_restore_each_function_context() {
    let src = "const V = \"hello\"; fn inner() -> bool { return @is_str(V) } const V = 7; fn outer() -> bool { return @is_int(V) and inner() and @is_int(V) } const V = false; struct V { x: int } fn main() -> int { if outer() { return 1 } return 0 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(1));
}

#[test]
fn bare_width_name_keeps_type_precedence_over_global_constant() {
    let src = "const u8 = 1234; fn bits() -> int { return @bit_size_of(u8) } struct u8 { x: int } fn main() -> int { return bits() }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(8));
}

#[test]
fn interval_queries_defer_and_capture_global_values() {
    let src = "const C = 7; fn f() -> int { let x = 4; return @interval_lo(x) + @interval_hi(C) } const C = 99; struct C { x: int } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f() }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(11));
}

#[test]
fn interval_and_bare_queries_compile_for_targets_and_tiers() {
    let src = "const C = 7; fn f() -> int { if @is_int(C) { return @interval_hi(C) } return 0 } const C = \"changed\"; struct C { x: int } fn main() -> int { return f() - 7 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn initializer_syntax_is_checked_without_type_checking_unused_body() {
    let prefix = "fn sum(a: int, b: int) -> int { return a + b } ";
    for init in ["1 + * 2", "sum(1,,2)", "(1 + )"] {
        let src = format!("{prefix}fn bad() -> int {{ let x = {init}; return x }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "malformed initializer accepted: {init}");
    }
    let src = "fn bad() -> int { let x = true + 1; return x } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad() }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn for_range_syntax_is_checked_without_type_checking_unused_body() {
    for bounds in ["1 + * 2..3", "0..1 + * 2", "0..(1 + )"] {
        let src = format!("fn bad() -> int {{ for i in {bounds} {{ }} return 0 }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "malformed range accepted: {bounds}");
    }
    let src = "fn bad() -> int { for i in true..3 { } return 0 } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad() }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn return_expression_syntax_is_checked_without_type_checking_unused_function() {
    let prefix = "fn sum(a: int, b: int) -> int { return a + b } ";
    for expr in ["1 + * 2", "sum(1,,2)", "(1 + )", "1 < 2 < 3"] {
        let src = format!("{prefix}fn bad() -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "malformed return accepted: {expr}");
    }
    let src = "fn bad() -> int { return true + 1 } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad() }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn condition_syntax_is_checked_without_type_checking_unused_function() {
    for condition in ["1 + * 2 > 0", "(1 + ) > 0", "1 < 2 < 3"] {
        for keyword in ["if", "while"] {
            let src = format!("fn bad() -> int {{ {keyword} {condition} {{ return 1 }} return 0 }} fn main() -> int {{ return 0 }}");
            assert!(compile(&src).is_err(), "malformed {keyword} condition accepted: {condition}");
        }
    }
    for keyword in ["if", "while"] {
        let src = format!("fn bad(x: int) -> int {{ {keyword} x + 1 {{ return 1 }} return 0 }} fn main() -> int {{ return 0 }}");
        let unused = compile(&src).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
        let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad(0) }");
        assert_eq!(compile(&used).unwrap_err().code, "E0100");
    }
}

#[test]
fn valid_nested_conditions_and_return_calls_remain_lazy() {
    let src = "pure fn id(x: int) -> int { return x } fn f(x: int) -> int { if @likely((x > 0) and (id(x) < 9)) { return id(x + 1) } else if x == 0 { return 0 } while x < 0 { return -1 } return 2 } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(3) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(4));
}

#[test]
fn condition_and_return_syntax_compile_for_targets_and_tiers() {
    let src = "fn f(x: int) -> int { if (x > 1) and (x < 9) { return x + 1 } return 0 } fn main() -> int { return f(3) - 4 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn assignment_syntax_is_checked_before_deferring_unused_body() {
    for op in ["=", "+=", "-=", "*=", "&=", "|=", "^="] {
        let src = format!("fn bad() -> int {{ let mut x = 0; x {op} 1 + * 2; return x }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "malformed assignment accepted: {op}");
    }
    let src = "fn bad(x: int) -> int { x = 1; return x } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad(0) }");
    let error = compile(&used).unwrap_err();
    assert_eq!(error.code, "E0109", "{}", error.title);
}

#[test]
fn expression_statement_syntax_is_checked_before_deferral() {
    let prefix = "pure fn add(a: int, b: int) -> int { return a + b } ";
    for expr in ["add(1,,2)", "add(1 + * 2, 3)", "@max(1 + * 2, 3)"] {
        let src = format!("{prefix}fn bad() -> int {{ {expr}; return 0 }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "malformed expression statement accepted: {expr}");
    }
    let src = format!("{prefix}fn bad() -> int {{ add(true, 1); return 0 }} fn main() -> int {{ return 0 }}");
    let unused = compile(&src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad() }");
    assert_eq!(compile(&used).unwrap_err().code, "E0100");
}

#[test]
fn valid_nested_assignments_and_expression_statements_remain_lazy() {
    let src = "pure fn id(x: int) -> int { return x } fn f(x: int) -> int { let mut y = x; y += id(2); if y > 0 { y *= 2; id(y); } return y } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(3) }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(10));
}

#[test]
fn assignment_syntax_compiles_for_targets_and_tiers() {
    let src = "fn f(x: int) -> int { let mut y = x; y += 2; y *= 2; return y } fn main() -> int { return f(3) - 10 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn body_structure_errors_are_rejected_even_when_unused() {
    for body in ["else { return 1 } return 0", "if true { } else else { } return 0", "if true { } else 1 return 0", "for i in 0..3 return i"] {
        let src = format!("fn bad() -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "malformed body accepted: {body}");
    }
}

#[test]
fn body_syntax_pass_does_not_check_control_flow_semantics() {
    for keyword in ["break", "continue"] {
        let src = format!("fn bad() -> int {{ {keyword}; return 0 }} fn main() -> int {{ return 0 }}");
        let unused = compile(&src).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
        let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad() }");
        assert_eq!(compile(&used).unwrap_err().code, "E0014");
    }
}

#[test]
fn nested_blocks_remain_lazy_and_compile_for_targets_and_tiers() {
    let src = "fn f(x: int) -> int { let mut y = 0; { if x > 0 { for i in 0..3 { y += i } } else if x == 0 { y = 1 } else { while y < 1 { y += 1; break } } } return y } fn main() -> int { return f(1) - 3 }";
    let program = compile(&src.replace("return f(1) - 3", "return 0")).unwrap();
    assert!(!program.funcs.iter().any(|f| f.name == "f"));
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn body_syntax_pass_still_rejects_bad_initializers_conditions_and_ranges() {
    for body in [
        "let x = 1 + * 2; return x",
        "let x = (1 + ); return x",
        "if 1 + * 2 > 0 { return 1 } return 0",
        "while 1 + * 2 > 0 { break } return 0",
        "for i in 1 + * 2..3 { } return 0",
        "for i in 0..1 + * 2 { } return 0",
    ] {
        let src = format!("fn bad() -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "malformed body accepted: {body}");
    }
}

#[test]
fn body_syntax_and_binding_scan_preserve_shadowing_after_deduplication() {
    let src = "const LIMIT = 4; fn f(x: int) -> int { let mut n = 0; let start = (\n x + 1\n ); for i in start..(LIMIT) { if i > 0 { n += i } } return n } const LIMIT = 99; fn main() -> int { return f(0) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(6));
}

#[test]
fn missing_terminators_between_loop_controls_are_not_deferred() {
    for controls in ["break continue", "continue break", "break break", "continue continue"] {
        let source = format!("fn bad() -> int {{ while true {{ {controls} }} return 0 }} fn main() -> int {{ return 0 }}");
        let error = compile(&source).unwrap_err();
        assert_eq!(error.code, "E0016", "{controls}: {}", error.title);
    }
}

#[test]
fn newline_after_initializer_allows_scalar_expression_statements() {
    for statement in ["@abs(-2)", "42", "true", "\"text\""] {
        let prefix = format!("fn f(x: int) -> int {{ let y = x + 1\n{statement}\nreturn y }}\n");
        let unused = format!("{prefix}fn main() -> int {{ return 0 }}");
        assert!(!compile(&unused).unwrap_or_else(|e| panic!("{statement}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "f"), "{statement}");
        let used = format!("{prefix}fn main() -> int {{ return f(3) }}");
        let program = compile(&used).unwrap_or_else(|e| panic!("{statement}: {} {}", e.code, e.title));
        golda::sir_verify::verify_program(&program).unwrap();
        assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(4));
    }
}

#[test]
fn newline_binary_operator_remains_part_of_initializer() {
    let src = "fn f(x: int) -> int { let y = x\n- 2; return y } fn main() -> int { return f(5) }";
    let program = compile(src).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(3));
}

#[test]
fn preexisting_statement_macro_takes_precedence_over_function_call() {
    let src = "fn bump(x: int) -> int { return x + 1 }\nmacro bump(v) { v = v + 10 }\nfn wrapper(x: int) -> int { let mut y = x; bump(y); return y }\nfn main() -> int { return wrapper(1) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(11));
}

#[test]
fn later_statement_macro_does_not_rebind_deferred_function_call() {
    let src = "fn bump(x: int) -> int { return x + 1 }\nfn wrapper(x: int) -> int { let mut y = x; bump(y); return y }\nmacro bump(v) { v = v + 10 }\nfn main() -> int { return wrapper(1) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(1));
}

#[test]
fn preexisting_statement_macro_forces_eager_errors_in_unused_caller() {
    let src = "fn bump(x: int) -> int { return x + 1 }\nmacro bump(v) { v = v + true }\nfn bad(x: int) -> int { let mut y = x; bump(y); return y }\nfn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0100");
}

#[test]
fn later_statement_macro_is_restored_for_surrounding_caller() {
    let src = "fn bump(x: int) -> int { return x + 1 }\nfn wrapper(x: int) -> int { let mut y = x; bump(y); return y }\nmacro bump(v) { v = v + 10 }\nfn main() -> int { let mut n = wrapper(1); bump(n); return n }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(11));
}

#[test]
fn nested_materialization_restores_generic_constant_and_type_context() {
    let src = r#"
        const VALUE = 2;
        fn leaf() -> int { return VALUE + @bit_size_of(u8) }
        const VALUE = 7;
        fn middle() -> int { return leaf() + VALUE + @bit_size_of(u8) }
        const VALUE = 20;
        struct u8 { value: int }
        fn call[u8, const VALUE: int](x: u8) -> int {
            let first = middle();
            let again: u8 = x;
            return first + VALUE + again
        }
        fn main() -> int { return call::[int, 9](3) + VALUE }
    "#;
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(57));
}

#[test]
fn nested_materialization_restores_loop_and_local_scope() {
    let src = r#"
        const STEP = 2;
        fn leaf(x: int) -> int { return x + STEP }
        const STEP = 5;
        fn sum(x: int) -> int {
            let mut result = 0;
            for i in 0..x { result += leaf(i) + STEP }
            return result
        }
        const STEP = 30;
        fn main() -> int { return sum(3) + STEP }
    "#;
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(54));
}

#[test]
fn block_after_newline_initializer_is_lazy_and_preserves_scope() {
    let src = "fn f(x: int) -> int { let mut y = x + 1\n{ let n = 2; y += n } return y } fn main() -> int { return 0 }";
    assert!(!compile(src).unwrap().funcs.iter().any(|f| f.name == "f"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f(3) }");
    let program = compile(&used).unwrap();
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(6));
}

#[test]
fn identifier_initializer_followed_by_block_stays_eager() {
    let src = "fn f(x: int) -> int { let y = x\n{ return y } } struct x { value: int } fn main() -> int { return f(4) }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(4));
}

#[test]
fn shadowing_cases_match_eager_analysis() {
    // Test mode disables ordinary-function deferral. Evaluate `entry`, not the
    // generated test harness, so both compilers run the same Golda function.
    let programs = [
        "const X = 3; fn entry() -> int { let X = X + 1; { let X = X + 2; X; } return X } const X = 90;",
        "const X = 3; fn entry() -> int { let mut n = 0; { let X = X + 2; n += X } return n + X } const X = 90;",
        "const VALUE = 2; fn leaf(x: int) -> int { return VALUE + x } const VALUE = 8; fn entry() -> int { let VALUE = 4; return leaf(VALUE) + VALUE } const VALUE = 90;",
        "fn leaf(x: int) -> int { return x + 1 } fn entry() -> int { let leaf = 5; return leaf(2) + leaf } macro leaf(x) => x + 100\n",
        "fn entry() -> int { let u8: float = 1.0; if @is_float(u8) { return @size_of(u8) } return 0 } struct u8 { field: int }",
        "const V = 1; fn entry() -> int { if @is_int(V) { let V = true; if @is_bool(V) { return 12 } } return 0 } const V = false; struct V { field: int }",
    ];
    for prefix in programs {
        let src = format!("{prefix}\nfn main() -> int {{ return entry() }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy {prefix}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None)
            .compile_unoptimized().unwrap_or_else(|e| panic!("eager {prefix}: {} {}", e.code, e.title));
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "entry", &[], &mut 1000).unwrap_or_else(|e| panic!("evaluate {prefix}: {e:?}"));
        assert_eq!(run(&lazy), run(&eager), "{prefix}");
    }
}

#[test]
fn shadowing_error_diagnostics_match_eager_analysis() {
    let programs = [
        "const X = true; fn entry() -> int { let X = X; return X + 1 }",
        "const X = 1; fn entry() -> int { let X = true; return X + 1 }",
        "fn leaf(x: int) -> int { return x + true } fn entry() -> int { let leaf = 4; return leaf(leaf) }",
        "fn entry() -> int { let u8: bool = true; return @size_of(-u8) }",
    ];
    for prefix in programs {
        let src = format!("{prefix}\nfn main() -> int {{ return entry() }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None)
            .compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{prefix}");
    }
}

#[test]
fn deterministic_comptime_intrinsics_are_lazy_and_match_eager_shadowing() {
    let cases = [
        "@comptime_hash(KEY)", "@comptime_crc32(KEY)", "@comptime_sha256_u64(KEY)",
        "@comptime_hash(@comptime_upper(KEY))", "@comptime_hash(@comptime_lower(KEY))",
        "@comptime_hash(@comptime_trim(KEY))", "@semver_pack(NUM, 2, 3)",
    ];
    for expression in cases {
        let prefix = format!("const KEY = \" AbC \"; const NUM = 1; fn entry() -> int {{ return {expression} }} const KEY = \"changed\"; const NUM = 99;");
        let unused = format!("{prefix}\nfn main() -> int {{ return 0 }}");
        assert!(!compile(&unused).unwrap_or_else(|e| panic!("{expression}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "entry"), "{expression}");
        let src = format!("{prefix}\nfn main() -> int {{ return entry() }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy {expression}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None)
            .compile_unoptimized().unwrap_or_else(|e| panic!("eager {expression}: {} {}", e.code, e.title));
        golda::sir_verify::verify_program(&lazy).unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "entry", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{expression}");
    }
}

#[test]
fn deterministic_comptime_intrinsics_check_arguments_when_materialized() {
    for call in ["@comptime_hash(s)", "@comptime_crc32(s)", "@comptime_sha256_u64(s)", "@comptime_hash(@comptime_upper(s))", "@semver_pack(1, n, 3)"] {
        let prefix = format!("fn bad(s: str, n: int) -> int {{ return {call} }}");
        let unused = compile(&format!("{prefix} fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "bad"), "{call}");
        let used = format!("{prefix} fn main() -> int {{ return bad(\"x\", 2) }}");
        assert_eq!(compile(&used).unwrap_err().code, "E0402", "{call}");
    }
    for call in ["@comptime_hash()", "@comptime_upper(1, 2)", "@semver_pack(1, 2)"] {
        assert!(compile(&format!("fn bad() -> int {{ {call}; return 0 }} fn main() -> int {{ return 0 }}")).is_err(), "{call}");
    }
}

#[test]
fn deterministic_comptime_intrinsics_compile_for_targets_and_tiers() {
    let src = "const S = \" Golda \"; fn f() -> int { if @comptime_upper(@comptime_trim(S)) == \"GOLDA\" { return @semver_pack(0, 0, 3) } return 0 } const S = \"changed\"; fn main() -> int { return f() - 3 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn wyhash_optional_seed_and_hex_match_eager_with_shadowing() {
    for expr in ["@comptime_wyhash(KEY)", "@comptime_wyhash(KEY, SEED)", "@comptime_wyhash(@comptime_trim(KEY), @semver_pack(0, 0, SEED))", "@comptime_hex(HEX)"] {
        let defs = format!("const KEY = \" Golda \"; const SEED = 7; const HEX = \"0xA_B\"; fn entry() -> int {{ return {expr} }} const KEY = \"other\"; const SEED = 99; const HEX = \"wrong\";");
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "entry"), "{expr}");
        let src = format!("{defs} fn main() -> int {{ return entry() }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy {expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None)
            .compile_unoptimized().unwrap_or_else(|e| panic!("eager {expr}: {} {}", e.code, e.title));
        golda::sir_verify::verify_program(&lazy).unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "entry", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{expr}");
    }
}

#[test]
fn wyhash_arity_and_hex_errors_are_checked_at_the_right_time() {
    for expr in ["@comptime_wyhash()", "@comptime_wyhash(\"a\",)", "@comptime_wyhash(\"a\", 1, 2)", "@comptime_hex()", "@comptime_hex(\"f\", 1)"] {
        let src = format!("fn bad() -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{expr}");
    }
    for expr in ["@comptime_hex(\"invalid\")", "@comptime_hex(s)", "@comptime_wyhash(s)", "@comptime_wyhash(s, 2)"] {
        let prefix = format!("fn bad(s: str) -> int {{ return {expr} }}");
        let unused = compile(&format!("{prefix} fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "bad"), "{expr}");
        let src = format!("{prefix} fn main() -> int {{ return bad(\"a\") }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{expr}");
        assert_eq!(lazy.code, "E0402");
    }
}

#[test]
fn wyhash_runtime_seed_keeps_existing_fallback_behavior() {
    let src = "fn entry(seed: int) -> int { return @comptime_wyhash(\"abc\", seed) } fn main() -> int { return entry(3) }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "entry", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn wyhash_and_hex_compile_for_targets_and_tiers() {
    let src = "fn f() -> int { if @comptime_wyhash(\"golda\") == @comptime_wyhash(\"golda\", 0) { return @comptime_hex(\"0x2A\") } return 0 } fn main() -> int { return f() - 42 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn comptime_control_and_concat_are_lazy_and_match_eager() {
    for expr in ["@comptime_hash(@comptime_concat())", "@comptime_hash(@comptime_concat(KEY, 2, true))", "@comptime_eval(VALUE + 1)", "@select(@is_comptime(), 1, 2)", "@comptime_eval(@select(@is_comptime(), 1, 2))"] {
        let defs = format!("const KEY = \"old\"; const VALUE = 4; fn entry() -> int {{ @comptime_assert(true, \"ok\"); return {expr} }} const KEY = \"new\"; const VALUE = 9;");
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "entry"));
        let src = format!("{defs} fn main() -> int {{ return entry() }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy {expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized()
            .unwrap_or_else(|e| panic!("eager {expr}: {} {}", e.code, e.title));
        golda::sir_verify::verify_program(&lazy).unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "entry", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{expr}");
    }
}

#[test]
fn comptime_control_errors_defer_until_function_is_called() {
    for (body, code) in [
        ("@comptime_assert(false); return 0", "E0404"),
        ("@comptime_assert(false, \"bad\"); return 0", "E0404"),
        ("@compile_error(\"failure\"); return 0", "E0405"),
        ("return @comptime_eval(x)", "E0402"),
        ("@comptime_concat(x); return 0", "E0402"),
    ] {
        let defs = format!("fn bad(x: int) -> int {{ {body} }}");
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "bad"), "{body}");
        let src = format!("{defs} fn main() -> int {{ return bad(1) }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!(lazy.code, code, "{body}");
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
}

#[test]
fn comptime_control_arity_is_checked_before_deferral() {
    for expr in ["@is_comptime(1)", "@unreachable(1)", "@compile_error()", "@comptime_assert()", "@comptime_assert(true, \"x\", 1)", "@comptime_concat(1,)", "@comptime_eval()"] {
        assert!(compile(&format!("fn bad() -> int {{ {expr}; return 0 }} fn main() -> int {{ return 0 }}")).is_err(), "{expr}");
    }
}

#[test]
fn comptime_controls_compile_for_targets_and_tiers() {
    let src = "fn f() -> int { @comptime_assert(@comptime_eval(@is_comptime())); if false { @unreachable() } return @comptime_eval(2 + 1) } fn main() -> int { return f() - 3 }";
    let unused = compile(&src.replace("return f() - 3", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn stack_introspection_materializes_deferred_call_graph() {
    let src = "fn leaf(x: int) -> int { return x + 1 } fn outer(x: int) -> int { return leaf(x) } fn main() -> int { let bytes = @max_stack_bytes(outer); return bytes }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy: {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "leaf"));
    assert!(lazy.funcs.iter().any(|f| f.name == "outer"));
    let span = golda::span::Span::new(0, 0);
    assert_eq!(golda::hw_safety::compute_max_stack_bytes(&lazy.funcs, "outer", TargetOs::LinuxX86_64, span).unwrap(),
        golda::hw_safety::compute_max_stack_bytes(&eager.funcs, "outer", TargetOs::LinuxX86_64, span).unwrap());
}

#[test]
fn stack_introspection_handles_strings_errors_and_recursion() {
    let src = "fn leaf(x: int) -> int { return x } fn main() -> int { return @max_stack_bytes(\"leaf\") }";
    let program = compile(src).unwrap();
    assert!(program.funcs.iter().any(|f| f.name == "leaf"));
    let bad = "fn bad(x: int) -> int { return x + true } fn main() -> int { return @max_stack_bytes(bad) }";
    let err = compile(bad).unwrap_err();
    assert_eq!(err.code, "E0100");
    assert_eq!(&bad[err.span.start as usize..err.span.end as usize], "+");
    let recursive = "fn rec(x: int) -> int { if x <= 0 { return 0 } return rec(x - 1) + 1 } fn main() -> int { return @max_stack_bytes(rec) }";
    let err = compile(recursive).unwrap_err();
    assert_eq!(err.code, "E0510");
    assert!(err.title.contains("recursive"), "{}", err.title);
}

#[test]
fn declaration_queries_capture_definition_time_environment() {
    let src = r#"
        const OLD = 5;
        fn before() -> int {
            let a = @has_fn("later");
            let b = @has_const("LATER");
            let c = @has_type("LaterType");
            let old = @option_or("OLD", 9);
            let missing = @option_or("LATER", 11);
            if a or b or c { return 1000 }
            return old + missing
        }
        const OLD = 99;
        const LATER = 33;
        struct LaterType { n: int }
        fn later() -> int { return 1 }
        fn after() -> int {
            if @has_fn("later") and @has_const("LATER") and @has_type("LaterType") { return @option_or("OLD", 0) }
            return 0
        }
        fn main() -> int { return before() + after() }
    "#;
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let run = |p: &golda::ast::CompiledProgram, name| golda::reference_eval::evaluate(p, name, &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy, "before"), run(&eager, "before"));
    assert_eq!(run(&lazy, "after"), run(&eager, "after"));
    assert_eq!(run(&lazy, "main"), golda::reference_eval::Value::Int(115));
}

#[test]
fn nested_declaration_queries_restore_each_context() {
    let src = "fn first() -> int { if @has_const(\"X\") { return 100 } return @option_or(\"X\", 2) } const X = 7; fn second() -> int { return first() + @option_or(\"X\", 0) } const X = 50; fn main() -> int { return second() + X }";
    let prog = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&prog, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(59));
}

#[test]
fn more_pure_comptime_intrinsics_match_eager_and_delay_errors() {
    let expressions = [
        "@char_code(\"A\")", "@comptime_split_count(\"a,b\", \",\")", "@comptime_find(\"abc\", \"b\")",
        "@comptime_hash(@comptime_split_at(\"a,b\", \",\", 1))", "@magic_div_shift(3)",
        "@mul_hi64(100, 200)", "@umul_hi64(100, 200)",
        "@select(@comptime_starts_with(\"abc\", \"a\"), 1, 0)",
        "@select(@comptime_ends_with(\"abc\", \"c\"), 1, 0)",
    ];
    for expr in expressions {
        let unused_src = format!("fn f() -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        assert!(!compile(&unused_src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "f"), "{expr}");
        let src = unused_src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f() }");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy {expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{expr}");
    }
    for expr in ["@char_code(\"ab\")", "@magic_div_shift(1)", "@comptime_split_at(\"a\", \",\", 9)", "@array_len(int)"] {
        let src = format!("fn f() -> int {{ {expr}; return 0 }} fn main() -> int {{ return 0 }}");
        assert!(!compile(&src).unwrap().funcs.iter().any(|f| f.name == "f"), "{expr}");
        let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f() }");
        assert!(compile(&used).is_err(), "{expr}");
    }
}

#[test]
fn embedded_files_are_read_only_when_body_is_materialized() {
    for intrinsic in ["embed_str", "embed_bytes"] {
        let src = format!("fn f() -> int {{ {intrinsic_call}; return 0 }} fn main() -> int {{ return 0 }}", intrinsic_call = format!("@{intrinsic}(\"__golda_missing_file_918273\")"));
        let unused = compile(&src).unwrap_or_else(|e| panic!("{intrinsic}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return f() }");
        assert!(compile(&used).is_err(), "{intrinsic}");
    }
    let src = "fn f() -> int { let s = @embed_str(\"Cargo.toml\"); return @comptime_find(s, \"[package]\") } fn main() -> int { return f() }";
    let prog = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&prog, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(0));
}

#[test]
fn simple_reflection_is_lazy_and_matches_eager() {
    let defs = r#"
        struct Pair { a: int, b: bool }
        enum Color { Red, Green }
        fn leaf(x: int) -> int { return x + 1 }
        fn inspect() -> int {
            let a = @field_count(Pair) + @field_offset(Pair, "b");
            let b = @enum_count(Color) + @select(@has_variant(Color, "Green"), 1, 0);
            let c = @fn_arity(leaf) + @select(@is_leaf_fn(leaf), 1, 0);
            return a + b + c
        }
    "#;
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "inspect"));
    let src = format!("{defs} fn main() -> int {{ return inspect() }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn simple_reflection_stays_eager_when_name_not_yet_defined() {
    let src = "fn f() -> int { return @field_count(Later) } struct Later { x: int } fn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0012");
}

#[test]
fn scalar_cast_intrinsics_are_lazy_and_capture_type_bindings() {
    for expr in ["@int_cast(u8, x)", "@truncate(u8, x)", "@int_cast(u8, @int_cast(u16, x))"] {
        let defs = format!("fn f(x: int) -> int {{ let n = {expr}; return n }} struct u8 {{ val: int }} struct u16 {{ val: int }}");
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let src = format!("{defs} fn main() -> int {{ return f(4) }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "main", &[], &mut 1000).unwrap();
        // Eager test mode replaces main with a harness; call f directly.
        assert_eq!(run(&lazy), golda::reference_eval::evaluate(&eager, "f", &[golda::reference_eval::Value::Int(4)], &mut 1000).unwrap());
    }
    let src = "fn f() -> int { return @int_cast(u8,) } fn main() -> int { return 0 }";
    assert!(compile(src).is_err());
}

#[test]
fn static_string_map_is_lazy_with_literal_and_runtime_keys() {
    let defs = "const V = 3; fn f(s: str) -> int { return @static_str_map(s, \"a\", V, \"b\", 4, 9) } fn literal() -> int { return @static_str_map(\"a\", \"a\", V, 9) } const V = 99;";
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} fn main() -> int {{ f(\"a\"); return literal() }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "literal", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(3));
    for bad in ["@static_str_map(\"a\")", "@static_str_map(\"a\", \"a\", 1)"] {
        assert!(compile(&format!("fn bad() -> int {{ return {bad} }} fn main() -> int {{ return 0 }}")).is_err(), "{bad}");
    }
}

#[test]
fn declaration_queries_keep_dynamic_keys_and_generic_contexts() {
    let src = r#"
        const KEY = "late";
        const OPT_FEATURE = 7;
        fn check() -> int {
            let opt = @option_or("FEATURE", 1);
            if @has_fn(KEY) or @has_const(KEY) or @has_type(KEY) { return 100 }
            if @has_fn("check") { return opt }
            return 0
        }
        const KEY = "check";
        const OPT_FEATURE = 9;
        const late = 22;
        fn late() -> int { return 0 }
        fn call[const OPT_FEATURE: int]() -> int { return check() + OPT_FEATURE }
        fn main() -> int { return call::[3]() }
    "#;
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&lazy, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(10));
}

#[test]
fn constant_dsl_intrinsics_are_lazy_and_match_eager() {
    for expr in [
        "@select(@regex_match(\"a+\", \"aaa\"), 1, 0)",
        "@regex_find(\"b+\", \"aabbc\")",
        "@perfect_hash(\"blue\", \"red\", \"blue\", \"green\")",
        "@comptime_hash(@fmt(\"Golda literal\"))",
    ] {
        let source = format!("fn f() -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let unused = compile(&source).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let used = source.replace("fn main() -> int { return 0 }", "fn main() -> int { return f() }");
        let lazy = compile(&used).unwrap_or_else(|e| panic!("lazy {expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        golda::sir_verify::verify_program(&lazy).unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{expr}");
    }
}

#[test]
fn constant_dsl_errors_are_delayed_and_dynamic_inputs_remain_eager() {
    let src = "fn bad() -> bool { return @regex_match(\"[bad\", \"x\") } fn main() -> int { return 0 }";
    assert!(!compile(src).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { bad(); return 0 }");
    let err = compile(&used).unwrap_err();
    assert_eq!(err.code, "E0804");
    let dynamic = "fn f(s: str) -> bool { return @regex_match(\"[bad\", s) } fn main() -> int { return 0 }";
    assert!(!compile(dynamic).unwrap().funcs.iter().any(|f| f.name == "f"));
    let used = dynamic.replace("fn main() -> int { return 0 }", "fn main() -> int { f(\"x\"); return 0 }");
    assert_eq!(compile(&used).unwrap_err().code, "E0804");
    let interpolation = "fn f() -> str { return @fmt(\"{unknown}\") } fn main() -> int { return 0 }";
    assert!(compile(interpolation).is_err());
}

#[test]
fn constant_dsl_captures_string_globals_and_respects_local_shadowing() {
    let src = "const PAT = \"a+\"; const TEXT = \"aaa\"; fn f() -> bool { return @regex_match(PAT, TEXT) } const PAT = \"[bad\"; const TEXT = \"b\"; fn main() -> int { if f() { return 1 } return 0 }";
    let prog = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&prog, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(1));
    let shadowed = "const PAT = \"a+\"; fn f(PAT: str) -> bool { return @regex_match(PAT, \"x\") } fn main() -> int { return 0 }";
    assert!(!compile(shadowed).unwrap().funcs.iter().any(|f| f.name == "f"));
    let used = shadowed.replace("fn main() -> int { return 0 }", "fn main() -> int { f(\"a+\"); return 0 }");
    assert_eq!(compile(&used).unwrap_err().code, "E0804");
}

#[test]
fn literal_format_effect_checks_are_deferred() {
    let src = "pure fn bad() -> int { @println_fmt(\"hello\"); return 0 } fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad() }");
    let lazy = compile(&used).unwrap_err();
    let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn constant_dsl_compiles_for_targets_and_tiers() {
    let src = "const PAT = \"a+\"; fn f() -> int { if @regex_match(PAT, \"aaa\") { return @perfect_hash(\"b\", \"a\", \"b\") } return 0 } const PAT = \"[bad\"; fn main() -> int { return f() - 1 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn runtime_regex_is_lazy_and_generates_only_reachable_helpers() {
    let src = "const PAT = \"[0-9]+\"; fn find(s: str) -> int { return @regex_find(PAT, s) } const PAT = \"[bad\"; fn main() -> int { return 0 }";
    let unused = compile(src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "find" || f.name.starts_with("__rx_")));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return find(\"abc123\") - 3 }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name.starts_with("__rx_") && f.name.ends_with("_find")));
    golda::sir_verify::verify_program(&program).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(&used, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn runtime_regex_helper_names_avoid_later_functions_and_macros() {
    let src = "fn f(s: str) -> bool { return @regex_match(\"a+\", s) } fn __rx_1_find(s: str) -> int { return 123 } macro __rx_2_find(s) => 123\nfn main() -> int { if f(\"aaa\") { return __rx_1_find(\"x\") - 123 } return 1 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert!(program.funcs.iter().any(|f| f.name == "__rx_3_find"));
    golda::compile_source_with_options(src, TargetOs::LinuxX86_64, Default::default(), golda::ast::OptTier::O0, None)
        .unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
}

#[test]
fn regex_generation_respects_definition_time_standard_bindings() {
    let early = "fn str_len(s: str) -> int { return 0 } fn f(s: str) -> bool { return @regex_match(\"a+\", s) } fn main() -> int { return 0 }";
    let program = compile(early).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name == "f"));
    let late = "fn f(s: str) -> bool { return @regex_match(\"a+\", s) } fn str_len(s: str) -> int { return 0 } macro str_byte_at(s, i) => 0\nfn main() -> int { if f(\"aaa\") and str_byte_at(\"a\", 0) == 0 { return 0 } return 1 }";
    let program = compile(late).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(late, TargetOs::LinuxX86_64).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let path = std::env::temp_dir().join(format!("golda_lazy_regex_bindings_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(0));
    }
}

#[test]
fn runtime_perfect_hash_is_lazy_and_captures_keys() {
    let src = "const WORD = \"while\"; fn scan(s: str) -> int { return @perfect_hash(s, \"fn\", WORD) } const WORD = \"changed\"; fn main() -> int { return 0 }";
    let unused = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "scan" || f.name.starts_with("__golda_mega_ph_")));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return scan(\"while\") - 1 }");
    let program = compile(&used).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name.starts_with("__golda_mega_ph_")));
    golda::sir_verify::verify_program(&program).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(&used, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn runtime_perfect_hash_rejects_dynamic_table_keys_when_used() {
    let src = "fn bad(s: str) -> int { return @perfect_hash(s, s) } fn main() -> int { return 0 }";
    assert!(!compile(src).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { return bad(\"a\") }");
    assert_eq!(compile(&used).unwrap_err().code, "E0402");
    for expr in ["@perfect_hash()", "@perfect_hash(\"a\",)"] {
        assert!(compile(&format!("fn bad() -> int {{ return {expr} }} fn main() -> int {{ return 0 }}")).is_err(), "{expr}");
    }
}

#[test]
fn perfect_hash_generation_avoids_late_names_and_preserves_builtin_bindings() {
    let early = "macro str_eq(a, b) => true\nfn scan(s: str) -> int { return @perfect_hash(s, \"a\", \"b\") } fn main() -> int { return 0 }";
    let program = compile(early).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name == "scan"));
    let late = "fn scan(s: str) -> int { return @perfect_hash(s, \"a\", \"b\") } fn __golda_mega_ph_1(s: str) -> int { return 77 } macro str_eq(a, b) => false\nfn main() -> int { if scan(\"b\") == 1 and scan(\"z\") == -1 and not str_eq(\"a\", \"a\") { return 0 } return 1 }";
    let program = compile(late).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name == "__golda_mega_ph_2"));
    golda::sir_verify::verify_program(&program).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(late, TargetOs::LinuxX86_64).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let path = std::env::temp_dir().join(format!("golda_lazy_hash_bindings_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(0));
    }
}

#[test]
fn format_interpolation_is_lazy_and_preserves_bindings() {
    let src = "const VALUE = 3; pure fn twice(x: int) -> int { return x * 2 } fn f() -> int { return @comptime_hash(@fmt(\"value={VALUE + twice(2)} {{ok}}\")) } const VALUE = 99; macro twice(x) => x + 100\nfn main() -> int { return f() }";
    let unused_src = src.replace("fn main() -> int { return f() }", "fn main() -> int { return 0 }");
    let unused = compile(&unused_src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized()
        .unwrap_or_else(|e| panic!("eager {} {}", e.code, e.title));
    golda::sir_verify::verify_program(&lazy).unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn format_interpolation_respects_local_shadowing_and_delayed_errors() {
    let src = "const X = 3; fn bad(X: int) -> str { return @fmt(\"{X + 1}\") } const X = 99; fn main() -> int { return 0 }";
    assert!(!compile(src).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let used = src.replace("fn main() -> int { return 0 }", "fn main() -> int { bad(3); return 0 }");
    let lazy = compile(&used).unwrap_err();
    let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!(lazy.code, "E0803");
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let invalid = "fn bad() -> str { return @fmt(\"{1 2}\") } fn main() -> int { return 0 }";
    assert_eq!(compile(invalid).unwrap_err().code, "E0803");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn print_format_interpolation_with_runtime_values_executes() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const OFFSET = 2; fn show(x: int) -> void { @println_fmt(\"x={x + OFFSET}\") } const OFFSET = 9; fn main() -> int { show(3); return 0 }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let path = std::env::temp_dir().join(format!("golda_lazy_fmt_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = std::process::Command::new(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "x=5\n");
}

#[test]
fn format_interpolation_compiles_for_targets_and_tiers() {
    let src = "const OFFSET = 2; fn show(x: int) -> void { @println_fmt(\"x={x + OFFSET}\") } const OFFSET = 9; fn main() -> int { show(3); return 0 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn closed_user_expression_templates_are_lazy_and_capture_arguments() {
    let src = "@fn add(a, b) => a + b\n@fn answer() => 1 + 2\nconst N = 4; fn plus(x: int) -> int { return x + 1 } fn f(x: int) -> int { let n = @add(N, plus(x)); return @add(n, @answer()) } const N = 100; macro plus(x) => x + 1000\nfn main() -> int { return f(2) }";
    let unused_src = src.replace("fn main() -> int { return f(2) }", "fn main() -> int { return 0 }");
    let unused = compile(&unused_src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized()
        .unwrap_or_else(|e| panic!("eager {} {}", e.code, e.title));
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(10));
}

#[test]
fn user_expression_templates_check_errors_at_materialization() {
    let defs = "@fn broken(x) => x + true\nfn f(x: int) -> int { return @broken(x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = format!("{defs}fn main() -> int {{ return f(2) }}");
    let lazy = compile(&used).unwrap_err();
    let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!(lazy.code, "E0100");
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    for call in ["@broken()", "@broken(1, 2)"] {
        assert!(compile(&format!("@fn broken(x) => x + 1\nfn f() -> int {{ return {call} }} fn main() -> int {{ return 0 }}")).is_err(), "{call}");
    }
}

#[test]
fn user_templates_with_unresolved_names_or_calls_remain_eager() {
    for definition in ["@fn get(x) => x + GLOBAL", "@fn get(x) => missing(x)"] {
        let src = format!("{definition}\nfn f(x: int) -> int {{ return @get(x) }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{definition}");
    }
}

#[test]
fn closed_user_templates_compile_for_targets_and_tiers() {
    let src = "@fn add(a, b) => a + b\nfn f(x: int) -> int { return @add(x, 2) } fn main() -> int { return f(3) - 5 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn user_templates_capture_free_names_in_each_callers_context() {
    let src = r#"
        const VALUE = 1;
        @fn add(x) => x + VALUE
        const VALUE = 2;
        fn first(x: int) -> int { return @add(x) }
        const VALUE = 7;
        fn second(x: int) -> int { return @add(x) + first(x) }
        const VALUE = 20;
        fn main() -> int { return second(1) + VALUE }
    "#;
    let unused = compile(&src.replace("return second(1) + VALUE", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "first" || f.name == "second"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(1)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "second", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(11));
}

#[test]
fn user_template_free_names_resolve_local_scopes_and_initializers() {
    let src = "const VALUE = 3; @fn add(x) => x + VALUE\nfn f(x: int) -> int { let VALUE = @add(x); { let VALUE = VALUE + 1; VALUE; } return @add(VALUE) } const VALUE = 99; fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(10));
}

#[test]
fn user_template_free_calls_keep_binding_against_later_macros() {
    let src = "fn plus(x: int) -> int { return x + 1 } @fn apply(x) => plus(x) + 1\nfn f(x: int) -> int { return @apply(x) } macro plus(x) => x + 100\nfn main() -> int { return f(2) + plus(2) }";
    let unused_src = src.replace("return f(2) + plus(2)", "return 0");
    let unused = compile(&unused_src).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&program).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&program, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(106));
}

#[test]
fn user_template_unresolved_names_and_preexisting_macros_stay_eager() {
    let missing = "@fn apply(x) => missing(x)\nfn f(x: int) -> int { return @apply(x) } fn main() -> int { return 0 }";
    assert_eq!(compile(missing).unwrap_err().code, "E0012");
    let prior_macro = "fn plus(x: int) -> int { return x + 1 } macro plus(x) => x + true\n@fn apply(x) => plus(x)\nfn f(x: int) -> int { return @apply(x) } fn main() -> int { return 0 }";
    assert_eq!(compile(prior_macro).unwrap_err().code, "E0100");
}

#[test]
fn user_templates_with_numeric_intrinsics_are_lazy() {
    let src = "const LIMIT = 4; @fn clamp_value(x) => @min(@max(x, 0), LIMIT)\nfn f(x: int) -> int { return @clamp_value(x) } const LIMIT = 99; fn main() -> int { return f(9) }";
    let unused = compile(&src.replace("return f(9)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_user_intrinsic_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(4));
    }
}

#[test]
fn user_template_bad_nested_intrinsic_arity_stays_eager() {
    let src = "@fn bad(x) => @max(x)\nfn f(x: int) -> int { return @bad(x) } fn main() -> int { return 0 }";
    assert!(compile(src).is_err());
}

#[test]
fn user_templates_with_free_names_compile_for_targets_and_tiers() {
    let src = "const N = 3; fn inc(x: int) -> int { return x + 1 } @fn add(x) => @max(inc(x), N)\nfn f(x: int) -> int { return @add(x) } const N = 99; macro inc(x) => x + 100\nfn main() -> int { return f(3) - 4 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn nested_user_templates_capture_caller_context_and_calls() {
    let src = "const N = 2; fn inc(x: int) -> int { return x + 1 } @fn inner(x) => inc(x) + N\n@fn outer(x) => @inner(x) + @inner(1)\nfn f(x: int) -> int { return @outer(x) } const N = 90; macro inc(x) => x + 100\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(10));
}

#[test]
fn nested_template_free_name_does_not_bind_outer_parameter() {
    let src = "const x = 5; @fn inner(y) => x + y\n@fn outer(x) => @inner(x)\nfn f(z: int) -> int { return @outer(z) } const x = 99; fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(7));
}

#[test]
fn nested_user_template_errors_and_recursion_remain_eager_when_required() {
    for defs in ["@fn inner(x) => x + 1\n@fn outer(x) => @inner()", "@fn outer(x) => @outer(x)", "@fn outer(x) => @missing(x)"] {
        let src = format!("{defs}\nfn f(x: int) -> int {{ return @outer(x) }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{defs}");
    }
    let defs = "@fn inner(x) => x + true\n@fn outer(x) => @inner(x)\nfn f(x: int) -> int { return @outer(x) } ";
    assert!(compile(&format!("{defs}fn main() -> int {{ return 0 }}")).is_ok());
    let src = format!("{defs}fn main() -> int {{ return f(1) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn nested_user_templates_compile_for_all_targets_and_tiers() {
    let src = "const N = 2; @fn inner(x) => x + N\n@fn outer(x) => @inner(@inner(x))\nfn f(x: int) -> int { return @outer(x) } const N = 9; fn main() -> int { return f(1) - 5 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn nested_template_free_name_uses_callers_local_scope() {
    let src = "const base = 3; @fn inner(y) => base + y\n@fn outer(base) => @inner(base)\nfn f(z: int) -> int { let base = 10; return @outer(z) } const base = 99; fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(12));
}

#[test]
fn deeply_nested_templates_fall_back_without_unbounded_scanning() {
    let mut defs = String::from("@fn level0(x) => x + 1\n");
    for n in 1..=17 { defs.push_str(&format!("@fn level{n}(x) => @level{}(x)\n", n - 1)); }
    let src = format!("{defs}fn f(x: int) -> int {{ return @level17(x) }} fn main() -> int {{ return 0 }}");
    let error = compile(&src).unwrap_err();
    assert_eq!(error.code, "E0801");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_user_templates_run_with_captured_values_and_calls() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const N = 2; fn inc(x: int) -> int { return x + 1 } @fn inner(x) => inc(x) + N\n@fn outer(x) => @inner(x) + @inner(1)\nfn f(x: int) -> int { return @outer(x) } const N = 90; macro inc(x) => x + 100\nfn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_nested_user_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(10));
}

#[test]
fn user_template_declaration_queries_snapshot_each_caller() {
    let src = r#"
        const OLD = 5;
        @fn query(k) => @has_const(k)
        @fn option(k, fallback) => @option_or(k, fallback)
        @fn nested(k) => @query(k)
        fn before() -> int {
            let old = @option("OLD", 9);
            if @nested("LATER") or @has_type("LaterType") { return 1000 }
            return old + @option("LATER", 11)
        }
        const OLD = 99; const LATER = 33;
        struct LaterType { n: int }
        fn after() -> int {
            if @nested("LATER") { return @option("OLD", 0) }
            return 0
        }
        fn main() -> int { return before() + after() }
    "#;
    let unused = compile(&src.replace("return before() + after()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "before" || f.name == "after"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let run = |p: &golda::ast::CompiledProgram, name| golda::reference_eval::evaluate(p, name, &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy, "before"), run(&eager, "before"));
    assert_eq!(run(&lazy, "after"), run(&eager, "after"));
    assert_eq!(run(&lazy, "before"), golda::reference_eval::Value::Int(16));
    assert_eq!(run(&lazy, "after"), golda::reference_eval::Value::Int(99));
}

#[test]
fn user_templates_with_string_and_target_intrinsics_match_eager() {
    let src = r#"
        const KEY = "Golda";
        @fn transform(s) => @comptime_upper(@comptime_concat(s, "!"))
        @fn is_linux() => @target_os() == "linux"
        fn f() -> int {
            if @is_linux() and @transform(KEY) == "GOLDA!" { return 42 }
            return 0
        }
        const KEY = "other";
        fn main() -> int { return f() }
    "#;
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(42));
}

#[test]
fn user_template_context_and_string_errors_are_delayed() {
    for expr in ["@comptime_upper(1)", "@has_const(1)", "@option_or(1, 0)"] {
        let defs = format!("@fn broken(x) => {expr}\nfn bad() -> int {{ return @broken(0) }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "bad"), "{expr}");
        let src = format!("{defs}fn main() -> int {{ return bad() }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{expr}");
    }
}

#[test]
fn user_templates_comptime_assertions_and_errors_are_delayed() {
    for (body, code) in [("@comptime_assert(false, \"no\")", "E0404"), ("@compile_error(\"no\")", "E0405")] {
        let defs = format!("@fn check() => {body}\nfn bad() -> int {{ @check(); return 0 }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "bad"), "{body}");
        let src = format!("{defs}fn main() -> int {{ return bad() }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!(lazy.code, code, "{body}");
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
}

#[test]
fn user_template_embed_str_reads_when_materialized() {
    let path = std::env::temp_dir().join(format!("golda_lazy_user_embed_missing_{}", std::process::id()));
    let path = path.to_string_lossy().replace('\\', "\\\\");
    let defs = format!("@fn read() => @embed_str(\"{path}\")\nfn bad() -> str {{ return @read() }} ");
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ bad(); return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn nested_user_template_intrinsic_categories_match_eager() {
    let cases = [
        "@char_code(\"A\")", "@magic_div_shift(3)", "@mul_hi64(100, 200)",
        "@semver_pack(1, 2, 3)", "@comptime_eval(1 + 2)",
        "@comptime_hash(@comptime_trim(\" a \"))",
        "@comptime_hash(@comptime_split_at(\"a,b\", \",\", 1))",
        "@select(@cpu_has(\"sse2\"), 1, 0)",
        "@select(@is_comptime(), 1, 0)",
    ];
    for expr in cases {
        let src = format!("@fn calc() => {expr}\n@fn outer() => @calc()\nfn f() -> int {{ return @outer() }} fn main() -> int {{ return f() }}");
        let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let f = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(f(&lazy), f(&eager), "{expr}");
    }
}

#[test]
fn user_template_context_intrinsics_compile_for_targets_and_tiers() {
    let src = "const KEY = \"old\"; @fn has(k) => @has_const(k)\n@fn get(k) => @option_or(k, 5)\nfn f() -> int { if @has(\"LATER\") { return 99 } if @comptime_upper(KEY) == \"OLD\" { return @get(\"LATER\") } return 0 } const KEY = \"new\"; const LATER = 20; fn main() -> int { return f() - 5 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn user_templates_support_interval_and_source_intrinsics() {
    let src = r#"
        @fn lo(x) => @interval_lo(x)
        @fn hi(x) => @interval_hi(x)
        @fn location() => @line() + @column()
        @fn name_is_f() => @fn_name() == "f"
        @fn file_ok() => @file() == "<source.gld>"
        fn f(x: int) -> int {
            if @name_is_f() and @file_ok() { return @lo(4) + @hi(5) + @location() + x }
            return 0
        }
        fn main() -> int { return f(1) }
    "#;
    let unused = compile(&src.replace("return f(1)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(1)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn user_template_interval_invalid_arity_stays_eager() {
    for expr in ["@interval_lo()", "@interval_hi(1, 2)", "@line(1)"] {
        let src = format!("@fn bad(x) => {expr}\nfn f(x: int) -> int {{ return @bad(x) }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{expr}");
    }
}

#[test]
fn typed_user_intrinsics_preserve_eager_specialization_and_diagnostics() {
    let src = "@fn twice(x: int) -> int { return x * 2 }\nfn unused(x: int) -> int { return @twice(x) } fn main() -> int { return 0 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!program.funcs.iter().any(|f| f.name == "unused"));
    let query = src.replace("return 0", "if @has_fn(\"__user_at_fn__twice\") { return 1 } return 0");
    let visible = compile(&query).unwrap();
    assert_eq!(golda::reference_eval::evaluate(&visible, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(1));
    let unused = "@fn bad(x: int) -> int { return x + true }\nfn unused(x: int) -> int { return @bad(x) } fn main() -> int { return 0 }";
    let lazy_unused = compile(unused).unwrap_err();
    let eager_unused = SinglePassCompiler::new(unused, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy_unused.code, lazy_unused.span.start, lazy_unused.span.end), (eager_unused.code, eager_unused.span.start, eager_unused.span.end));
    let src = unused.replace("return 0", "return unused(1)");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn typed_runtime_specialization_first_call_and_generated_name_are_observable() {
    let src = r#"
        const N = 2;
        @fn add(x: int) -> int { return x + N }
        fn first(x: int) -> int { return @add(x) }
        const N = 40;
        fn second(x: int) -> int { return @add(x) }
        fn main() -> int { if @has_fn("__user_at_fn__add") { return second(3) } return 99 }
    "#;
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "second", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(5));
    assert_eq!(golda::reference_eval::evaluate(&lazy, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(5));
}

#[test]
fn template_unreachable_preserves_runtime_exit_and_stays_lazy_when_unused() {
    let defs = "@fn fail() => @unreachable()\nfn bad() -> int { @fail(); return 0 } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad() }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "bad").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(&src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_user_unreachable_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(101));
    }
}

#[test]
fn user_statement_assignment_template_is_lazy_and_captures_bindings() {
    let src = "const N = 3; fn inc(x: int) -> int { return x + 1 } @fn add(x, y) { x = inc(x) + y + N }\nfn f(v: int) -> int { let mut x = v; @add(x, 2); return x } const N = 90; macro inc(x) => x + 100\nfn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(4)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(10));
}

#[test]
fn user_statement_assignment_template_delays_semantic_errors() {
    let defs = "@fn bad(x) { x = x + true }\nfn f(v: int) -> int { let mut x = v; @bad(x); return x } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(1) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn unsupported_statement_templates_stay_eager() {
    for template in ["@fn bad(x) { x = unknown(x) }"] {
        let src = format!("{template}\nfn f(v: int) -> int {{ let mut x = v; @bad(x); return x }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{template}");
    }
}

#[test]
fn user_statement_assignment_template_handles_nested_intrinsics_and_context() {
    let src = "const FACTOR = 3; @fn value(x) => @wrap_mul(x, FACTOR)\n@fn assign(x, y) { x = @value(y) + @option_or(\"LATER\", 2) }\nfn f(v: int) -> int { let mut x = 0; @assign(x, v); return x } const FACTOR = 99; const LATER = 40; fn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_user_stmt_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(14));
    }
}

#[test]
fn user_statement_template_intrinsics_compile_for_targets_and_tiers() {
    let src = "@fn add(x, y) { x = @wrap_add(x, y) }\nfn f(v: int) -> int { let mut x = v; @add(x, 2); return x } fn main() -> int { return f(3) - 5 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn user_statement_template_syntax_and_arity_stay_checked() {
    for call in ["@set()", "@set(x, 2)", "@set(x + 1)", "@set(1)"] {
        let src = format!("@fn set(x) {{ x = 1 }}\nfn f() -> int {{ let mut x = 0; {call}; return x }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{call}");
    }
    let malformed = "@fn set(x) { x = 1 + }\nfn f() -> int { let mut x = 0; @set(x); return x } fn main() -> int { return 0 }";
    assert!(compile(malformed).is_err());
}

#[test]
fn user_statement_template_multiple_assignments_are_lazy() {
    let src = "@fn bump(x) { x = x + 1; x = x + 1 }\nfn f(v: int) -> int { let mut x = v; @bump(x); return x } fn main() -> int { return f(3) }";
    let p = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!p.funcs.iter().any(|f| f.name == "f"));
    let p = compile(src).unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    assert_eq!(golda::reference_eval::evaluate(&p, "f", &args, &mut 1000).unwrap(), golda::reference_eval::Value::Int(5));
}

#[test]
fn user_statement_template_uses_caller_local_shadowing() {
    let src = "const N = 10; @fn bump(x) { x = x + N }\nfn f(v: int) -> int { let N = 2; let mut x = v; @bump(x); return x } const N = 99; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let p = compile(src).unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    assert_eq!(golda::reference_eval::evaluate(&p, "f", &args, &mut 1000).unwrap(), golda::reference_eval::Value::Int(5));
}

#[test]
fn user_statement_template_sequential_assignments_preserve_aliasing_and_bindings() {
    let src = r#"
        const OFFSET = 3;
        fn step(x: int) -> int { return x + 1 }
        @fn combine(a, b) {
            a = step(a) + OFFSET
            b = a + b
            a += @option_or("MISSING", 2)
        }
        fn f(v: int) -> int { let mut x = v; @combine(x, x); return x }
        const OFFSET = 100; const MISSING = 70;
        macro step(x) => x + 1000
        fn main() -> int { return f(4) }
    "#;
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(4)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(18));
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_multi_stmt_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(18));
    }
}

#[test]
fn user_statement_template_multiple_assignment_errors_and_boundaries() {
    let defs = "@fn bad(x) { x = x + 1; x = x + true }\nfn f(v: int) -> int { let mut x = v; @bad(x); return x } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(1) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    for body in ["x = 1 x = 2", "x = 1; x =", "x = 1; other = 2", "x = 1; { x = 2 }"] {
        let src = format!("@fn bad(x) {{ {body} }}\nfn f(v: int) -> int {{ let mut x = v; @bad(x); return x }} fn main() -> int {{ return 0 }}");
        if body.contains('{') {
            assert!(!compile(&src).unwrap().funcs.iter().any(|f| f.name == "f"), "{body}");
            let called = src.replace("return 0 }", "return f(3) }");
            let lazy = compile(&called).unwrap();
            let eager = SinglePassCompiler::new(&called, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
            let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
            assert_eq!(run(&lazy), run(&eager));
            assert_eq!(run(&lazy), golda::reference_eval::Value::Int(2));
        } else { assert!(compile(&src).is_err(), "{body}"); }
    }
}

#[test]
fn user_statement_template_multiple_assignments_compile_for_targets_and_tiers() {
    let src = "@fn change(a, b) { a += b; b = @wrap_add(a, 1) }\nfn f(v: int) -> int { let mut a = v; let mut b = 2; @change(a, b); return a + b } fn main() -> int { return f(3) - 11 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn user_statement_template_expression_arguments_keep_textual_precedence() {
    let src = "const K = 3; fn inc(x: int) -> int { return x + 1 } @fn assign(dst, val) { dst = val * K; dst += 1 }\nfn f(v: int) -> int { let mut x = 0; @assign(x, inc(v) + 2); return x } const K = 10; macro inc(x) => x + 100\nfn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(4)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(12));
}

#[test]
fn user_statement_template_unused_expression_argument_is_not_evaluated() {
    let src = "@fn set(dst, ignored) { dst = 5; dst += 1 }\nfn f(v: int) -> int { let mut x = v; @set(x, @compile_error(\"unused\")); return x } fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let args = [golda::reference_eval::Value::Int(2)];
    assert_eq!(golda::reference_eval::evaluate(&p, "f", &args, &mut 1000).unwrap(), golda::reference_eval::Value::Int(6));
}

#[test]
fn declaration_query_sees_runtime_helper_generated_earlier_in_same_body() {
    let src = "fn f(s: str) -> int { let a = @perfect_hash(s, \"a\"); if @has_fn(\"__golda_mega_ph_1\") { return a + 1 } return a } fn main() -> int { return f(\"a\") }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn declaration_queries_hide_late_names_but_see_new_helpers_in_order() {
    let src = r#"
        fn f(s: str) -> int {
            let before = @has_fn("__golda_mega_ph_1");
            let value = @perfect_hash(s, "a");
            let after = @has_fn("__golda_mega_ph_1");
            if before or @has_fn("later") { return 99 }
            if after { return value + 1 }
            return 0
        }
        fn later() -> int { return 0 }
        fn main() -> int { return f("a") }
    "#;
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_query_helper_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(1));
    }
}

#[test]
fn deferred_template_declaration_query_sees_generated_helper() {
    let src = "@fn seen() => @has_fn(\"__golda_mega_ph_1\")\nfn f(s: str) -> int { let a = @perfect_hash(s, \"a\"); if @seen() { return a + 1 } return a } fn main() -> int { return f(\"a\") }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn declaration_query_observes_helper_from_earlier_function() {
    let src = "fn first(s: str) -> int { return @perfect_hash(s, \"a\") } fn second() -> int { if @has_fn(\"__golda_mega_ph_1\") { return 1 } return 0 } fn main() -> int { return second() }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "second", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn generated_helper_queries_only_materialize_preceding_candidates_in_order() {
    let src = r#"
        fn first(s: str) -> int { return @perfect_hash(s, "a") }
        fn second(s: str) -> int { return @perfect_hash(s, "b") }
        fn query() -> int {
            if @has_fn("__golda_mega_ph_1") and @has_fn("__golda_mega_ph_2") and not @has_fn("__golda_mega_ph_3") { return 1 }
            return 0
        }
        fn later(s: str) -> int { return @perfect_hash(s, "c") }
        fn main() -> int { return query() }
    "#;
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(1));
    assert!(!lazy.funcs.iter().any(|f| f.name == "later"));
}

#[test]
fn generated_helper_queries_follow_statement_template_expansions() {
    let src = "@fn assign(dst, key) { dst = @perfect_hash(key, \"a\") }\nfn first(s: str) -> int { let mut x = 0; @assign(x, s); return x } fn second() -> int { if @has_fn(\"__golda_mega_ph_2\") { return 1 } return 0 } fn main() -> int { return second() }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "second", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(1));
}

#[test]
fn generated_helper_query_does_not_force_unrelated_functions() {
    let src = "fn broken() -> int { return 1 + true } fn possible(s: str) -> int { return @perfect_hash(s, \"a\") } fn main() -> int { if @has_fn(\"__golda_mega_ph_1\") { return 1 } return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!p.funcs.iter().any(|f| f.name == "broken"));
    assert!(p.funcs.iter().any(|f| f.name == "possible"));
    let unrelated = src.replace("__golda_mega_ph_1", "other_function");
    let p = compile(&unrelated).unwrap();
    assert!(!p.funcs.iter().any(|f| f.name == "possible"));
}

#[test]
fn declaration_query_materializes_earlier_runtime_regex_helpers() {
    let src = "fn first(s: str) -> bool { return @regex_match(\"a\", s) } fn second() -> int { if @has_fn(\"__rx_1_match\") { return 1 } return 0 } fn main() -> int { return second() }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "second", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(1));
}

#[test]
fn generated_helper_query_materializes_with_original_diagnostic() {
    let defs = "fn first(s: str) -> int { return @perfect_hash(s, \"a\", \"a\") } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "first"));
    let src = format!("{defs}fn main() -> int {{ if @has_fn(\"__golda_mega_ph_1\") {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn generated_helper_visible_if_materialized_before_later_querying_function() {
    let src = "fn first(s: str) -> int { return @perfect_hash(s, \"a\") } fn second() -> int { if @has_fn(\"__golda_mega_ph_1\") { return 1 } return 0 } fn main() -> int { if @has_fn(\"__golda_mega_ph_1\") { return second() } return 0 }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "second", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn earlier_declaration_query_does_not_see_helper_from_later_function() {
    let src = "fn query() -> int { if @has_fn(\"__golda_mega_ph_1\") { return 1 } return 0 } fn later(s: str) -> int { return @perfect_hash(s, \"a\") } fn main() -> int { return later(\"a\") + query() }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(0));
}

#[test]
fn user_expression_templates_support_primitive_type_queries() {
    let src = r#"
        @fn size() => @size_of(int) + @bit_size_of(bool)
        @fn is_integer(x) => @is_int(x)
        @fn same(x) => @type_eq(x, int)
        @fn nested(x) => @is_integer(x) and @same(x) and @is_str("value")
        fn f(x: int) -> int { if @nested(x) { return @size() } return 0 }
        fn main() -> int { return f(3) }
    "#;
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn user_template_type_query_parameter_uses_caller_values_not_type_names() {
    let src = "const VALUE = 4; @fn check(x) => @is_int(x)\nfn f(x: int) -> bool { return @check(VALUE + x) } const VALUE = \"late\"; struct VALUE { x: int } fn main() -> int { if f(1) { return 1 } return 0 }";
    let unused = compile(&src.replace("if f(1) { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(1)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn user_template_type_query_wrong_arity_and_ambiguous_names_stay_eager() {
    for body in ["@size_of()", "@type_eq(int)", "@size_of(int, bool)", "@is_int(MISSING)"] {
        let src = format!("@fn bad(x) => {body}\nfn f(x: int) -> int {{ @bad(x); return 0 }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{body}");
    }
}

#[test]
fn user_statement_templates_support_literal_primitive_type_queries() {
    let src = "@fn set(x) { x = @size_of(int); x += @bit_size_of(bool) }\nfn f(v: int) -> int { let mut x = v; @set(x); return x } fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn user_templates_support_primitive_casts_and_type_queries_together() {
    let src = "const N = 2; @fn cast(x) => @int_cast(int, x + N)\n@fn valid(x) => @is_int(x)\nfn f(x: int) -> int { if @valid(@cast(x)) { return @cast(x) } return 0 } const N = 100; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(5));
}

#[test]
fn user_template_primitive_cast_invalid_syntax_stays_eager() {
    for body in ["@int_cast(int,)", "@int_cast(int, x, 1)", "@int_cast(int)"] {
        let src = format!("@fn bad(x) => {body}\nfn f(x: int) -> int {{ return @bad(x) }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{body}");
    }
}

#[test]
fn user_template_primitive_queries_compile_for_targets_and_tiers() {
    let src = "@fn size() => @size_of(int)\n@fn cast(x) => @int_cast(int, x)\n@fn good(x) => @type_eq(x, int)\nfn f(x: int) -> int { if @good(x) { return @cast(x) + @size() } return 0 } fn main() -> int { return f(2) - 10 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn user_template_richer_type_queries_keep_eager_fallback() {
    for body in ["@size_of([int; 2])"] {
        let src = format!("@fn inspect() => {body}\nfn f() -> int {{ @inspect(); return 0 }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{body}");
    }
}

#[test]
fn user_template_type_queries_delay_semantic_errors_with_same_diagnostics() {
    let defs = "@fn broken() => @array_len(int)\nfn f() -> int { return @broken() } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn user_template_primitive_type_queries_and_casts_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const N = 2; @fn cast(x) => @int_cast(int, x + N)\n@fn valid(x) => @type_eq(x, int)\nfn f(x: int) -> int { if @valid(@cast(x)) { return @cast(x) } return 0 } const N = 100; fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_template_type_query_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(5));
}

#[test]
fn user_templates_capture_named_scalar_types_before_shadowing() {
    let src = r#"
        @fn bits() => @bit_size_of(u23)
        @fn to_byte(x) => @int_cast(u8, x)
        @fn nested(x) => @to_byte(x) + @bits()
        fn f(x: int) -> int { return @nested(x) }
        struct u8 { value: int }
        struct u23 { value: int }
        fn main() -> int { return f(4) }
    "#;
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(4)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(27));
}

#[test]
fn user_template_named_type_query_respects_parameter_and_local_shadowing() {
    let src = "@fn inspect(u8) => @is_float(u8)\nfn f() -> bool { let u8: float = 1.0; return @inspect(u8) } struct u8 { x: int } fn main() -> int { if f() { return 1 } return 0 }";
    let unused = compile(&src.replace("if f() { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    let free = "@fn inspect() => @is_float(u8)\nfn f() -> int { let u8: float = 1.0; if @inspect() { return 1 } return 0 } fn main() -> int { return 0 }";
    assert!(!compile(free).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn statement_templates_capture_named_types_in_queries_casts_and_nested_expansions() {
    let src = "@fn bits() => @bit_size_of(u23)\n@fn set(x, v) { x = @int_cast(u8, v); x += @bits() }\nfn f(v: int) -> int { let mut x = 0; @set(x, v); return x } struct u8 { n: int } struct u23 { n: int } fn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(4)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(27));
}

#[test]
fn named_template_type_lookups_keep_eager_fallback_for_existing_user_types() {
    let src = "struct u8 { value: int } @fn bad() => @size_of(u8)\nfn f() -> int { @bad(); return 0 } fn main() -> int { return 0 }";
    assert!(compile(src).unwrap().funcs.iter().any(|f| f.name == "f"));
    let src = "struct u8 { value: int } @fn bad(x) => @int_cast(u8, x)\nfn f(x: int) -> int { return @bad(x) } fn main() -> int { return 0 }";
    assert!(compile(src).is_err());
}

#[test]
fn named_template_types_and_local_shadowing_can_coexist_in_one_body() {
    let src = "@fn bits() => @bit_size_of(u8)\nfn f() -> int { let before = @bits(); let u8: float = 1.0; if @is_float(u8) { return before } return 0 } struct u8 { n: int } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn named_template_types_compile_for_targets_and_tiers() {
    let src = "@fn bits() => @bit_size_of(u23)\n@fn cast(x) => @int_cast(u8, x)\nfn f(x: int) -> int { return @bits() + @cast(x) } struct u23 { n: int } struct u8 { n: int } fn main() -> int { return f(4) - 27 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn named_template_width_types_execute_with_later_struct_shadowing() {
    use std::os::unix::fs::PermissionsExt;
    let src = "@fn bits() => @bit_size_of(u23)\n@fn cast(x) => @int_cast(u8, x)\nfn f(x: int) -> int { return @bits() + @cast(x) } struct u23 { n: int } struct u8 { n: int } fn main() -> int { return f(4) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_named_template_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(27));
}

#[test]
fn user_templates_capture_value_query_names_against_later_structs() {
    let src = r#"
        const VALUE = 7;
        @fn inner() => @is_int(VALUE)
        @fn check() => @inner() and @type_eq(VALUE, 7)
        fn f() -> int { if @check() { return @size_of(VALUE) } return 0 }
        const VALUE = "late";
        struct VALUE { x: int }
        fn main() -> int { return f() }
    "#;
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn user_templates_value_queries_resolve_each_caller_scope() {
    let src = r#"
        const VALUE = 7;
        @fn q() => @is_float(VALUE)
        fn first() -> bool { return @q() }
        const VALUE = 2.0;
        fn second() -> bool { return @q() }
        fn third() -> bool { let VALUE: int = 3; return @q() }
        const VALUE = false;
        struct VALUE { x: int }
        fn main() -> int { if not first() and second() and not third() { return 1 } return 0 }
    "#;
    let unused = compile(&src.replace("if not first() and second() and not third() { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| matches!(f.name.as_str(), "first" | "second" | "third")));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    for name in ["first", "second", "third"] {
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, name, &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{name}");
    }
}

#[test]
fn statement_template_value_type_queries_capture_locals_and_globals() {
    let src = "const VALUE = 7; @fn set(x) { x = @size_of(VALUE); x += @size_of(local) }\nfn f() -> int { let local: bool = true; let mut x = 0; @set(x); return x } const VALUE = \"late\"; struct VALUE { n: int } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn user_template_type_queries_support_unary_and_parenthesized_values() {
    let src = "const u8 = 7; const C = 5; @fn check(x) => @is_int((u8)) and @is_int(-x) and @type_eq(-C, -5)\nfn f(x: int) -> bool { return @check(x) } const u8 = \"late\"; const C = \"later\"; struct u8 { n: int } struct C { n: int } fn main() -> int { if f(3) { return 1 } return 0 }";
    let unused = compile(&src.replace("if f(3) { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn user_statement_type_queries_support_unary_captured_values() {
    let src = "const VALUE = 5; @fn set(x) { x = @size_of(-VALUE); x += @size_of((local)) }\nfn f() -> int { let local = 3; let mut x = 0; @set(x); return x } const VALUE = \"later\"; struct VALUE { n: int } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(16));
}

#[test]
fn template_value_type_queries_compile_for_targets_and_tiers() {
    let src = "const VALUE = 5; @fn check(x) => @is_int((VALUE)) and @is_int(-x)\nfn f(x: int) -> int { if @check(x) { return @size_of(VALUE) } return 0 } const VALUE = \"later\"; struct VALUE { n: int } fn main() -> int { return f(2) - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn template_value_type_queries_execute_with_later_name_shadowing() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const VALUE = 5; @fn check() => @is_int(VALUE)\nfn f() -> int { if @check() { return @size_of(VALUE) } return 0 } const VALUE = \"later\"; struct VALUE { n: int } fn main() -> int { return f() }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_template_value_query_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(8));
}

#[test]
fn expression_template_type_queries_capture_complex_values_and_calls() {
    let src = "const VALUE = 3; fn inc(x: int) -> int { return x + 1 } @fn size(x) => @size_of((inc(x) + VALUE))\n@fn same(x) => @type_eq((x + VALUE), int)\nfn f(x: int) -> int { if @same(x) { return @size(x) } return 0 } const VALUE = \"later\"; struct VALUE { n: int } macro inc(x) => x + true\nfn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn statement_template_type_queries_capture_complex_values() {
    let src = "const C = 3; @fn set(x, y) { x = @size_of((y + C)); x += @size_of(1 + 2) }\nfn f(v: int) -> int { let mut n = 0; @set(n, v); return n } const C = \"late\"; struct C { n: int } fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(16));
}

#[test]
fn complex_template_type_queries_keep_ambiguous_and_malformed_forms_eager() {
    for body in ["@size_of((missing + 1))", "@size_of((x + ))"] {
        let src = format!("const VALUE = 3; @fn bad(x) => {body}\nfn f(x: int) -> int {{ @bad(x); return true }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{body}");
    }
}

#[test]
fn complex_template_type_queries_preserve_diagnostics_and_scope() {
    let defs = "@fn bad(x) => @size_of((x + true))\nfn f(x: int) -> int { return @bad(x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(2) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let shadow = "const V = 5; @fn check() => @is_float((V + 1.0))\nfn f() -> bool { let V: float = 2.0; return @check() } const V = 99; struct V { n: int } fn main() -> int { if f() { return 1 } return 0 }";
    let unused = compile(&shadow.replace("if f() { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(shadow).unwrap();
    let eager = SinglePassCompiler::new(shadow, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn complex_template_type_queries_compile_for_targets_and_tiers() {
    let src = "const C = 3; @fn n(x) => @size_of((x + C))\n@fn assign(x, y) { x = @n(y); x += @size_of(1 + 2) }\nfn f(y: int) -> int { let mut x = 0; @assign(x, y); return x } const C = \"late\"; struct C { n: int } fn main() -> int { return f(2) - 16 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn complex_template_type_queries_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const C = 3; @fn n(x) => @size_of((x + C))\n@fn assign(x, y) { x = @n(y); x += @size_of(1 + 2) }\nfn f(y: int) -> int { let mut x = 0; @assign(x, y); return x } const C = \"late\"; struct C { n: int } fn main() -> int { return f(2) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_complex_template_query_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(16));
}

#[test]
fn complex_template_type_query_preserves_bare_global_as_value() {
    let src = "const VALUE = 7; @fn size() => @size_of(VALUE + 1)\n@fn same() => @type_eq(VALUE + 1, 8)\nfn f() -> int { if @same() { return @size() } return 0 } const VALUE = \"later\"; struct VALUE { n: int } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn complex_template_type_query_with_known_type_name_stays_eager() {
    let src = "struct VALUE { n: int } const VALUE = 7; @fn size() => @size_of(VALUE + 1)\nfn f() -> int { return @size() } fn main() -> int { return 0 }";
    assert!(compile(src).is_err());
}

#[test]
fn direct_type_queries_capture_complex_scalar_values_and_calls() {
    let src = "const GLOBAL = 4; fn inc(x: int) -> int { return x + 1 } fn f(x: int) -> int { let n = @size_of(GLOBAL + x); if @is_int((inc(x) + GLOBAL)) { return n + @size_of(1 + 2) } return 0 } const GLOBAL = \"late\"; struct GLOBAL { n: int } macro inc(x) => x + true\nfn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(16));
}

#[test]
fn direct_complex_type_query_errors_are_delayed_and_syntax_checked() {
    let defs = "const GLOBAL = 4; fn f() -> int { return @size_of(GLOBAL + true) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    for expr in ["@size_of((1 + ))", "@type_eq((1 + 2),)", "@size_of((missing + 1))"] {
        let src = format!("fn f() -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{expr}");
    }
}

#[test]
fn direct_complex_type_query_for_ranges_compiles_for_targets_and_tiers() {
    let src = "const C = 3; fn f(x: int) -> int { let mut n = 0; for i in 0..@size_of((x + C)) { n += 1 } return n } const C = \"late\"; struct C { n: int } fn main() -> int { return f(2) - 8 }";
    let unused = compile(&src.replace("return f(2) - 8", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn direct_complex_type_query_executes_after_shadowing() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const GLOBAL = 4; fn inc(x: int) -> int { return x + 1 } fn f(x: int) -> int { let n = @size_of(GLOBAL + x); if @is_int((inc(x) + GLOBAL)) { return n + @size_of(1 + 2) } return 0 } const GLOBAL = \"late\"; struct GLOBAL { n: int } macro inc(x) => x + true\nfn main() -> int { return f(2) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_direct_complex_query_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(16));
}

#[test]
fn nested_numeric_intrinsics_in_type_queries_are_lazy() {
    let src = "const C = 3; fn inc(x: int) -> int { return x + 1 } fn f(x: int) -> int { let n = @size_of(@max(inc(x), C)); if @is_int(@abs(x)) and @type_eq(@wrap_add(x, C), int) { return n } return 0 } const C = \"late\"; struct C { n: int } macro inc(x) => x + true\nfn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn nested_intrinsics_in_template_type_queries_capture_caller_bindings() {
    let src = "const LIMIT = 4; @fn check(x) => @is_int(@max(x, LIMIT))\n@fn size(x) => @size_of(@wrap_add(x, LIMIT))\n@fn assign(x, v) { x = @size(v); x += @size_of(@abs(v)) }\nfn f(x: int) -> int { let mut n = 0; @assign(n, x); if @check(x) { return n } return 0 } const LIMIT = \"late\"; struct LIMIT { n: int } fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn nested_comptime_string_intrinsics_in_type_queries_match_eager() {
    let src = "const KEY = \"golda\"; fn f() -> bool { return @is_str(@comptime_upper(KEY)) and @is_int(@comptime_hash(KEY)) } const KEY = \"late\"; struct KEY { n: int } fn main() -> int { if f() { return 1 } return 0 }";
    let unused = compile(&src.replace("if f() { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn nested_type_query_intrinsic_arity_and_semantic_errors() {
    for expr in ["@size_of(@abs())", "@is_int(@max(1))", "@type_eq(@abs(1, 2), int)"] {
        let src = format!("fn bad() -> int {{ {expr}; return 0 }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{expr}");
    }
    let defs = "fn bad() -> int { return @size_of(@comptime_upper(1)) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn nested_declaration_queries_in_type_queries_capture_each_context() {
    let src = r#"
        const C = 3;
        fn before() -> bool { return @is_int(@option_or("C", 0)) and @is_bool(@has_const("LATER")) }
        const C = "late"; const LATER = 7;
        fn after() -> bool { return @is_str(@option_or("C", "fallback")) }
        fn main() -> int { if before() and after() { return 1 } return 0 }
    "#;
    let unused = compile(&src.replace("if before() and after() { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "before" || f.name == "after"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    for name in ["before", "after"] {
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, name, &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{name}");
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    }
}

#[test]
fn nested_declaration_queries_in_template_type_queries_are_deferred() {
    let src = "const C = 3; @fn check() => @is_int(@option_or(\"C\", 0))\n@fn set(x) { x = @size_of(@option_or(\"C\", 0)) }\nfn f() -> int { let mut n = 0; @set(n); if @check() { return n } return 0 } const C = \"late\"; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn nested_comptime_effects_in_type_queries_follow_materialization() {
    for (expr, code) in [("@compile_error(\"no\")", "E0405"), ("@comptime_eval(x)", "E0402")] {
        let defs = format!("fn bad(x: int) -> int {{ return @size_of({expr}) }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "bad"), "{expr}");
        let src = format!("{defs}fn main() -> int {{ return bad(1) }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!(lazy.code, code, "{expr}");
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{expr}");
    }
}

#[test]
fn embed_str_nested_in_type_query_reads_only_when_materialized() {
    let path = std::env::temp_dir().join(format!("golda_nested_type_embed_missing_{}", std::process::id()));
    let path = path.to_string_lossy().replace('\\', "\\\\");
    let defs = format!("fn bad() -> int {{ return @size_of(@embed_str(\"{path}\")) }} ");
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn nested_intrinsics_in_type_queries_compile_for_targets_and_tiers() {
    let src = "const N = 3; fn f(x: int) -> int { let n = @size_of(@max(x, N)); if @is_int(@option_or(\"N\", 0)) and @is_int(@abs(x)) { return n } return 0 } const N = \"late\"; struct N { n: int } fn main() -> int { return f(2) - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_intrinsics_in_type_queries_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const N = 3; fn f(x: int) -> int { let n = @size_of(@max(x, N)); if @is_int(@option_or(\"N\", 0)) and @is_int(@abs(x)) { return n } return 0 } const N = \"late\"; struct N { n: int } fn main() -> int { return f(2) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_nested_intrinsic_type_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(8));
}

#[test]
fn parenthesized_user_templates_in_type_queries_capture_caller_bindings() {
    let src = "const C = 3; fn inc(x: int) -> int { return x + 1 } @fn inner(x) => inc(x) + C\n@fn outer(x) => @is_int((@inner(x)))\nfn f(x: int) -> bool { return @outer(x) } const C = \"late\"; struct C { n: int } macro inc(x) => x + true\nfn main() -> int { if f(2) { return 1 } return 0 }";
    let unused = compile(&src.replace("if f(2) { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    golda::sir_verify::verify_program(&lazy).unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn nested_type_query_template_free_name_is_not_outer_parameter() {
    let src = "const x = 4; @fn inner(y) => x + y\n@fn outer(x) => @size_of((@inner(x)))\nfn f(v: int) -> int { return @outer(v) } const x = \"late\"; struct x { n: int } fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn type_query_user_templates_reject_recursion_and_keep_type_position_eager() {
    let recursive = "@fn rec(x) => @is_int((@rec(x)))\nfn f(x: int) -> bool { return @rec(x) } fn main() -> int { return 0 }";
    assert_eq!(compile(recursive).unwrap_err().code, "E0801");
    let type_position = "@fn T() => int\nfn f() -> bool { return @is_int(@T()) } fn main() -> int { return 0 }";
    let p = compile(type_position).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn nested_user_template_type_query_semantic_errors_are_delayed() {
    let defs = "@fn inner(x) => x + true\nfn bad(x: int) -> int { return @size_of((@inner(x))) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(1) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn builtins_in_parenthesized_templates_preserve_type_query_context() {
    let src = r#"
        const N = 3;
        @fn calc(x) => @wrap_add(@abs(x), N)
        @fn lookup() => @option_or("N", 0)
        @fn missing() => @has_const("LATER")
        fn f(x: int) -> bool {
            return @is_int((@calc(x))) and @is_int((@lookup())) and @is_bool((@missing()))
        }
        const N = "late"; const LATER = 7; struct N { n: int }
        fn main() -> int { if f(2) { return 1 } return 0 }
    "#;
    let unused = compile(&src.replace("if f(2) { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn builtin_errors_in_parenthesized_templates_are_deferred_only_when_well_formed() {
    let defs = "@fn inner(x) => @comptime_upper(x)\nfn bad() -> int { return @size_of((@inner(1))) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let malformed = "@fn inner(x) => @abs(x, 1)\nfn bad() -> int { return @size_of((@inner(1))) } fn main() -> int { return 0 }";
    assert!(compile(malformed).is_err());
}

#[test]
fn builtin_parenthesized_template_queries_compile_at_all_tiers_and_targets() {
    let src = "const N = 3; @fn calc(x) => @wrap_add(@abs(x), N)\n@fn lookup() => @option_or(\"N\", 0)\nfn f(x: int) -> int { if @is_int((@calc(x))) { return @size_of((@lookup())) } return 0 } const N = \"late\"; fn main() -> int { return f(2) - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn parenthesized_template_with_builtins_in_statement_template_query() {
    let src = "const N = 3; @fn lookup() => @option_or(\"N\", 0)\n@fn assign(x) { x = @size_of((@lookup())) }\nfn f() -> int { let mut x = 0; @assign(x); return x } const N = \"later\"; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn builtin_parenthesized_template_queries_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const N = 3; @fn calc(x) => @wrap_add(@abs(x), N)\n@fn lookup() => @option_or(\"N\", 0)\nfn f(x: int) -> int { if @is_int((@calc(x))) { return @size_of((@lookup())) } return 0 } const N = \"late\"; fn main() -> int { return f(2) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_template_builtin_query_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(8));
}

#[test]
fn helper_query_inside_parenthesized_template_materializes_prior_generator() {
    let src = "@fn seen() => @has_fn(\"__golda_mega_ph_1\")\nfn first(s: str) -> int { return @perfect_hash(s, \"a\") } fn query() -> bool { return @is_bool((@seen())) } fn main() -> int { if query() { return 1 } return 0 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "first"));
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn nested_template_graph_in_type_query_captures_bindings_and_context() {
    let src = r#"
        const C = 3;
        @fn leaf(y) => @wrap_add(y, C)
        @fn middle(x) => @leaf(@abs(x))
        @fn outer(z) => @middle(z) + @option_or("C", 0)
        @fn check(v) => @is_int((@outer(v)))
        fn f(v: int) -> bool { return @check(v) }
        const C = "late"; struct C { n: int }
        fn main() -> int { if f(2) { return 1 } return 0 }
    "#;
    let unused = compile(&src.replace("if f(2) { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn nested_template_graph_errors_in_type_query_match_eager() {
    let defs = "@fn leaf(y) => @comptime_upper(y)\n@fn middle(x) => @leaf(x)\nfn bad() -> int { return @size_of((@middle(1))) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let malformed = "@fn leaf(x) => @abs(x, 2)\n@fn middle(x) => @leaf(x)\nfn f() -> int { return @size_of((@middle(1))) } fn main() -> int { return 0 }";
    assert!(compile(malformed).is_err());
}

#[test]
fn nested_template_graph_in_statement_type_query_is_deferred() {
    let src = "const C = 3; @fn leaf() => @option_or(\"C\", 0)\n@fn middle() => @leaf()\n@fn assign(x) { x = @size_of((@middle())) }\nfn f() -> int { let mut x = 0; @assign(x); return x } const C = \"late\"; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn nested_template_graph_type_query_compiles_for_targets_and_tiers() {
    let src = "const C = 3; @fn leaf() => @option_or(\"C\", 0)\n@fn middle() => @leaf()\n@fn assign(x) { x = @size_of((@middle())) }\nfn f() -> int { let mut x = 0; @assign(x); return x } const C = \"late\"; fn main() -> int { return f() - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_template_graph_type_query_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const C = 3; @fn leaf() => @option_or(\"C\", 0)\n@fn middle() => @leaf()\n@fn assign(x) { x = @size_of((@middle())) }\nfn f() -> int { let mut x = 0; @assign(x); return x } const C = \"late\"; fn main() -> int { return f() }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_nested_template_graph_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(8));
}

#[test]
fn nested_template_graph_resolves_free_locals_separately_from_outer_parameters() {
    let src = "const x = \"global\"; @fn leaf(y) => x + y\n@fn middle(x) => @leaf(x)\nfn f(v: int) -> int { let x = 4; return @size_of((@middle(v))) } const x = \"late\"; fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn nested_template_graph_with_simple_inner_type_query_is_deferred() {
    let defs = "@fn leaf(x) => @is_int(x)\n@fn middle(x) => @leaf(x)\nfn f(v: int) -> bool { return @is_bool((@middle(v))) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ if f(2) {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    let complex = "@fn leaf() => @is_int(@is_int(int))\n@fn middle() => @leaf()\nfn f() -> bool { return @is_bool((@middle())) } fn main() -> int { return 0 }";
    assert!(compile(complex).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn redefined_template_after_lazy_function_is_still_rejected() {
    let src = "@fn leaf(x) => x + 1\n@fn outer(x) => @leaf(x)\nfn f(v: int) -> bool { return @is_int((@outer(v))) } @fn leaf(x) => \"later\"\nfn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!(lazy.code, "E0801");
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn nested_query_templates_capture_named_types_and_bare_values() {
    let src = r#"
        const VALUE = 4;
        @fn bits() => @bit_size_of(u23)
        @fn value_is_int() => @is_int(VALUE)
        @fn outer() => @bits() + @size_of(VALUE)
        fn f() -> bool {
            return @is_int((@outer())) and @is_bool((@value_is_int()))
        }
        const VALUE = "late"; struct VALUE { n: int } struct u23 { n: int }
        fn main() -> int { if f() { return 1 } return 0 }
    "#;
    let unused = compile(&src.replace("if f() { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn nested_query_template_named_bindings_work_in_statement_templates() {
    let src = "const VALUE = 4; @fn leaf() => @bit_size_of(u23) + @size_of(VALUE)\n@fn middle() => @leaf()\n@fn set(x) { x = @size_of((@middle())) }\nfn f() -> int { let mut n = 0; @set(n); return n } const VALUE = \"late\"; struct VALUE { n: int } struct u23 { n: int } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn nested_query_template_named_binding_semantic_errors_are_deferred() {
    let defs = "const VALUE = 4; @fn bad() => @array_len(VALUE)\n@fn inner() => @bad()\nfn f() -> int { return @size_of((@inner())) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn nested_query_template_named_bindings_compile_at_all_tiers_and_targets() {
    let src = "const VALUE = 4; @fn leaf() => @bit_size_of(u23) + @size_of(VALUE)\n@fn middle() => @leaf()\n@fn set(x) { x = @size_of((@middle())) }\nfn f() -> int { let mut n = 0; @set(n); return n } const VALUE = \"late\"; struct VALUE { n: int } struct u23 { n: int } fn main() -> int { return f() - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_query_template_named_bindings_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const VALUE = 4; @fn leaf() => @bit_size_of(u23) + @size_of(VALUE)\n@fn middle() => @leaf()\n@fn set(x) { x = @size_of((@middle())) }\nfn f() -> int { let mut n = 0; @set(n); return n } const VALUE = \"late\"; struct VALUE { n: int } struct u23 { n: int } fn main() -> int { return f() }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_nested_named_query_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(8));
}

#[test]
fn nested_query_template_casts_capture_named_types_and_values() {
    let src = "const N = 2; @fn leaf(x) => @int_cast(u8, x + N)\n@fn middle(x) => @leaf(x)\nfn f(x: int) -> int { return @size_of((@middle(x))) } const N = \"late\"; struct u8 { n: int } fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(1));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn nested_query_template_cast_errors_and_ambiguous_types() {
    let defs = "@fn leaf(x) => @int_cast(u8, x + true)\n@fn middle(x) => @leaf(x)\nfn f() -> int { return @size_of((@middle(1))) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let malformed = "@fn leaf(x) => @int_cast(u8, x, 1)\nfn f() -> int { return @size_of((@leaf(1))) } fn main() -> int { return 0 }";
    assert!(compile(malformed).is_err());
}

#[test]
fn nested_query_template_casts_compile_for_targets_and_tiers() {
    let src = "const N = 2; @fn leaf(x) => @int_cast(u8, x + N)\n@fn middle(x) => @leaf(x)\n@fn set(dst, v) { dst = @size_of((@middle(v))) }\nfn f(x: int) -> int { let mut n = 0; @set(n, x); return n } const N = \"late\"; struct u8 { n: int } fn main() -> int { return f(3) - 1 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_query_template_casts_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const N = 2; @fn leaf(x) => @int_cast(u8, x + N)\n@fn middle(x) => @leaf(x)\n@fn set(dst, v) { dst = @size_of((@middle(v))) }\nfn f(x: int) -> int { let mut n = 0; @set(n, x); return n } const N = \"late\"; struct u8 { n: int } fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_nested_query_cast_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(1));
}

#[test]
fn recursive_template_type_query_reports_depth_on_normal_test_stack() {
    let src = "@fn rec(x) => @is_int((@rec(x)))\nfn f(x: int) -> bool { return @rec(x) } fn main() -> int { return 0 }";
    let error = compile(src).unwrap_err();
    assert_eq!(error.code, "E0801");
}

#[test]
fn recursive_template_numeric_intrinsic_reports_depth_on_normal_test_stack() {
    let src = "@fn rec(x) => @abs(@rec(x))\nfn f(x: int) -> int { return @rec(x) } fn main() -> int { return 0 }";
    let error = compile(src).unwrap_err();
    assert_eq!(error.code, "E0801");
}

#[test]
fn recursive_type_position_template_reports_depth_on_normal_test_stack() {
    let src = "@fn rec() => @rec()\nfn f() -> bool { return @is_int(@rec()) } fn main() -> int { return 0 }";
    let error = compile(src).unwrap_err();
    assert_eq!(error.code, "E0801");
}

#[test]
fn nested_finite_template_arguments_keep_existing_depth_limit() {
    for count in [1, 8, 16] {
        let mut expr = "1".to_string();
        for _ in 0..count { expr = format!("@identity({expr})"); }
        let src = format!("@fn identity(x) => x\nfn main() -> int {{ return {expr} }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{count}: {} {}", e.code, e.title));
        assert_eq!(golda::reference_eval::evaluate(&p, "main", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Int(1));
    }
    let mut expr = "1".to_string();
    for _ in 0..17 { expr = format!("@identity({expr})"); }
    let src = format!("@fn identity(x) => x\nfn main() -> int {{ return {expr} }}");
    assert_eq!(compile(&src).unwrap_err().code, "E0801");
}

#[test]
fn mutually_recursive_and_statement_templates_report_depth_on_normal_test_stack() {
    for src in [
        "@fn first(x) => @second(x)\n@fn second(x) => @first(x)\nfn main() -> int { return @first(1) }",
        "@fn loop() { @loop() }\nfn main() -> int { @loop(); return 0 }",
    ] {
        let error = compile(src).unwrap_err();
        assert_eq!(error.code, "E0801");
    }
}

#[test]
fn complex_builtin_queries_in_nested_template_graph_capture_context() {
    let src = "const N = 3; @fn leaf(x) => @is_int(@max(x, N)) and @is_int(@option_or(\"N\", 0))\n@fn middle(x) => @leaf(x)\nfn f(x: int) -> bool { return @is_bool((@middle(x))) } const N = \"late\"; struct N { n: int } fn main() -> int { if f(2) { return 1 } return 0 }";
    let unused = compile(&src.replace("if f(2) { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn complex_builtin_queries_in_nested_templates_delay_semantic_errors() {
    let defs = "@fn leaf(x) => @is_int(@comptime_upper(x))\n@fn middle(x) => @leaf(x)\nfn f() -> bool { return @is_bool((@middle(1))) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ if f() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let malformed = "@fn leaf(x) => @is_int(@max(x))\n@fn middle(x) => @leaf(x)\nfn f() -> bool { return @is_bool((@middle(1))) } fn main() -> int { return 0 }";
    assert!(compile(malformed).is_err());
}

#[test]
fn complex_builtin_queries_in_nested_templates_compile_for_targets_and_tiers() {
    let src = "const N = 3; @fn leaf(x) => @is_int(@max(x, N)) and @is_int(@option_or(\"N\", 0))\n@fn middle(x) => @leaf(x)\n@fn set(dst, x) { dst = @size_of((@middle(x))) }\nfn f(x: int) -> int { let mut n = 0; @set(n, x); return n } const N = \"late\"; struct N { n: int } fn main() -> int { return f(2) - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn complex_builtin_queries_in_nested_templates_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const N = 3; @fn leaf(x) => @is_int(@max(x, N)) and @is_int(@option_or(\"N\", 0))\n@fn middle(x) => @leaf(x)\n@fn set(dst, x) { dst = @size_of((@middle(x))) }\nfn f(x: int) -> int { let mut n = 0; @set(n, x); return n } const N = \"late\"; struct N { n: int } fn main() -> int { return f(2) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_complex_nested_query_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(8));
}

#[test]
fn leaf_template_in_nested_type_query_preserves_caller_bindings() {
    let src = "const N = 3; @fn leaf(x) => @wrap_add(x, N)\n@fn check(x) => @is_int((@leaf(x)))\n@fn outer(x) => @is_bool((@check(x)))\nfn f(x: int) -> bool { return @outer(x) } const N = \"late\"; struct N { n: int } fn main() -> int { if f(2) { return 1 } return 0 }";
    let unused = compile(&src.replace("if f(2) { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn leaf_template_in_nested_type_query_preserves_declaration_context() {
    let src = "const N = 3; @fn leaf() => @option_or(\"N\", 0)\n@fn check() => @is_int((@leaf()))\n@fn outer() => @is_bool((@check()))\nfn f() -> bool { return @outer() } const N = \"late\"; fn main() -> int { if f() { return 1 } return 0 }";
    let unused = compile(&src.replace("if f() { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn leaf_template_in_nested_type_query_delays_errors_and_rejects_bad_arity() {
    let defs = "@fn leaf(x) => @comptime_upper(x)\n@fn check(x) => @is_str((@leaf(x)))\nfn f() -> bool { return @is_bool((@check(1))) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ if f() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let malformed = "@fn leaf(x) => @abs(x)\n@fn check(x) => @is_int((@leaf()))\nfn f() -> bool { return @is_bool((@check(1))) } fn main() -> int { return 0 }";
    assert!(compile(malformed).is_err());
}

#[test]
fn leaf_template_with_cast_and_type_queries_preserves_named_bindings() {
    let src = "const N = 3; @fn leaf() => @int_cast(u8, @bit_size_of(u23) + @size_of(N))\n@fn check() => @is_int((@leaf()))\nfn f() -> int { return @size_of((@check())) } const N = \"late\"; struct N { n: int } struct u8 { n: int } struct u23 { n: int } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn non_leaf_template_in_nested_type_query_stays_eager() {
    let src = "@fn leaf(x) => x + 1\n@fn nonleaf(x) => @leaf(x)\n@fn check(x) => @is_int((@nonleaf(x)))\nfn f(x: int) -> bool { return @is_bool((@check(x))) } fn main() -> int { return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn leaf_template_in_nested_type_query_materializes_prior_generated_helper() {
    let src = "@fn leaf() => @has_fn(\"__golda_mega_ph_1\")\n@fn check() => @is_bool((@leaf()))\nfn first(s: str) -> int { return @perfect_hash(s, \"a\") } fn query() -> bool { return @is_bool((@check())) } fn main() -> int { if query() { return 1 } return 0 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "first"));
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn leaf_template_in_nested_type_query_compiles_for_targets_and_tiers() {
    let src = "const N = 3; @fn leaf(x) => @wrap_add(x, N)\n@fn check(x) => @is_int((@leaf(x)))\n@fn set(dst, v) { dst = @size_of((@check(v))) }\nfn f(x: int) -> int { let mut n = 0; @set(n, x); return n } const N = \"late\"; struct N { n: int } fn main() -> int { return f(2) - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn leaf_template_in_nested_type_query_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const N = 3; @fn leaf(x) => @wrap_add(x, N)\n@fn check(x) => @is_int((@leaf(x)))\n@fn set(dst, v) { dst = @size_of((@check(v))) }\nfn f(x: int) -> int { let mut n = 0; @set(n, x); return n } const N = \"late\"; struct N { n: int } fn main() -> int { return f(2) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_leaf_nested_query_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(8));
}

#[test]
fn statement_template_hygienic_locals_capture_caller_bindings() {
    let src = "const K = 3; @fn bump(dst, value) { let temp = @wrap_add(value, K); dst = temp + value }\nfn f(v: int) -> int { let temp = 10; let mut n = 0; @bump(n, temp); return n + temp + v } const K = 99; fn main() -> int { return f(1) }";
    let unused = compile(&src.replace("return f(1)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(1)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(34));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn statement_template_hygienic_locals_support_typed_and_mutable_bindings() {
    let src = "const OFFSET = 2; @fn work(dst, val) { let mut tmp: u8 = @int_cast(u8, val + OFFSET); tmp += 1; dst = tmp }\nfn f(v: int) -> int { let mut n = 0; @work(n, v); return n } const OFFSET = 100; struct u8 { n: int } fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(6));
}

#[test]
fn statement_template_hygienic_local_errors_are_delayed() {
    let defs = "@fn bad(dst) { let temp = dst + true; dst = temp }\nfn f(v: int) -> int { let mut n = v; @bad(n); return n } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(1) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    for body in ["let temp = ; dst = 1", "let temp = 1 dst = temp", "let temp = temp + 1; dst = temp"] {
        let src = format!("const temp = 9; @fn bad(dst) {{ {body} }}\nfn f() -> int {{ let mut n = 0; @bad(n); return n }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{body}");
    }
}

#[test]
fn statement_template_hygienic_local_generated_name_references_remain_eager() {
    let src = "@fn work(dst) { let tmp = 1; dst = tmp }\nfn f() -> int { let mut n = 0; @work(n); return n } const __hyg_1_tmp = 3; fn main() -> int { return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn statement_template_local_hygiene_order_keeps_generated_helper_names() {
    let src = "@fn work(dst) { let tmp = 1; dst = tmp }\nfn first() -> int { let mut n = 0; @work(n); return n } fn second(s: str) -> int { return @perfect_hash(s, \"a\") } fn query() -> bool { return @has_fn(\"__golda_mega_ph_2\") } fn main() -> int { if query() { return 1 } return 0 }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn hygiene_order_before_direct_runtime_generation_matches_eager() {
    for (generator, query) in [
        ("@perfect_hash(s, \"a\")", "__golda_mega_ph_2"),
        ("@regex_match(\"a\", s)", "__rx_2_match"),
    ] {
        let return_type = if generator.contains("regex") { "bool" } else { "int" };
        let src = format!("@fn identity(x) => x\nfn first(v: int) -> int {{ return @identity(v) }} fn second(s: str) -> {return_type} {{ return {generator} }} fn query() -> bool {{ return @has_fn(\"{query}\") }} fn main() -> int {{ second(\"a\"); if query() {{ return 1 }} return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{generator}");
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    }
}

#[test]
fn hygiene_order_materializes_earlier_templates_without_forcing_later_ones() {
    let src = "@fn identity(x) => x\nfn first(v: int) -> int { return @identity(v) } fn second(v: int) -> int { return @identity(v) } fn future(v: int) -> int { return @identity(v) } fn main() -> int { return second(3) }";
    let p = compile(src).unwrap();
    assert!(p.funcs.iter().any(|f| f.name == "first"));
    assert!(p.funcs.iter().any(|f| f.name == "second"));
    // main itself invokes second after all declarations; parsing its template
    // body must not force a later, unrelated deferred body.
    assert!(!p.funcs.iter().any(|f| f.name == "future"));
}

#[test]
fn hygiene_order_can_surface_prior_unused_template_errors() {
    let defs = "@fn bad(x) => x + true\n@fn identity(x) => x\nfn broken(x: int) -> int { return @bad(x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "broken"));
    let src = format!("{defs}fn main() -> int {{ return @identity(1) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn hygiene_order_before_typed_comptime_specialization_matches_eager() {
    let src = "@fn identity(x) => x\nfn first(v: int) -> int { return @identity(v) } @fn twice(x: int) -> int { return x * 2 }\ncomptime N = @twice(2)\nfn query() -> bool { return @has_fn(\"__user_at_fn__twice_2\") } fn main() -> int { if query() { return N } return 0 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn statement_template_hygienic_locals_compile_for_targets_and_tiers() {
    let src = "const K = 3; @fn bump(dst, value) { let temp = @wrap_add(value, K); dst = temp + value }\nfn f(v: int) -> int { let temp = 10; let mut n = 0; @bump(n, temp); return n + temp + v } const K = 99; fn main() -> int { return f(1) - 34 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn statement_template_hygienic_locals_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const K = 3; @fn bump(dst, value) { let temp = @wrap_add(value, K); dst = temp + value }\nfn f(v: int) -> int { let temp = 10; let mut n = 0; @bump(n, temp); return n + temp + v } const K = 99; fn main() -> int { return f(1) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_statement_locals_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(34));
}

#[test]
fn statement_template_conditional_blocks_preserve_bindings_and_scopes() {
    let src = r#"
        const K = 3;
        @fn apply(dst, val) {
            if val > 0 {
                let local = val + K
                dst = local
            } else if val == 0 {
                dst = @option_or("MISSING", 2)
            } else {
                dst = 9
            }
        }
        fn f(v: int) -> int { let local = 100; let mut n = 0; @apply(n, v); return n + local }
        const K = 1000; const MISSING = 90;
        fn main() -> int { return f(4) }
    "#;
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    for (v, expected) in [(4, 107), (0, 102), (-1, 109)] {
        let args = [golda::reference_eval::Value::Int(v)];
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager));
        assert_eq!(run(&lazy), golda::reference_eval::Value::Int(expected));
    }
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn statement_template_loop_blocks_are_deferred() {
    let src = "@fn count(dst, val) { let mut n = val; while n > 0 { dst += n; n -= 1 } }\nfn f(v: int) -> int { let mut x = 0; @count(x, v); return x } fn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(4)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(10));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn statement_template_control_flow_errors_and_fallback_match_eager() {
    let defs = "@fn bad(dst) { if dst > 0 { let t = dst + true; dst = t } }\nfn f(v: int) -> int { let mut x = v; @bad(x); return x } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(1) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    for body in ["if x > { x = 1 }", "while x > 0 { x = x + }", "if x > 0 { let t = 1 } x = t"] {
        let source = format!("@fn bad(x) {{ {body} }}\nfn f() -> int {{ let mut n = 0; @bad(n); return n }} fn main() -> int {{ return 0 }}");
        assert!(compile(&source).is_err(), "{body}");
    }
    let ambiguous = "@fn guard(x, condition) { if condition { x = 1 } }\nfn f(flag: bool) -> int { let mut n = 0; @guard(n, flag); return n } fn main() -> int { return 0 }";
    assert!(compile(ambiguous).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn statement_template_control_flow_compiles_for_targets_and_tiers() {
    let src = "const K = 3; @fn work(dst, v) { let mut n = v; while n > 0 { if n > 2 { dst += K } else { dst += 1 } n -= 1 } }\nfn f(v: int) -> int { let mut n = 0; @work(n, v); return n } const K = 90; fn main() -> int { return f(4) - 8 }";
    let unused = compile(&src.replace("return f(4) - 8", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn statement_template_control_flow_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const K = 3; @fn work(dst, v) { let mut n = v; while n > 0 { if n > 2 { dst += K } else { dst += 1 } n -= 1 } }\nfn f(v: int) -> int { let mut n = 0; @work(n, v); return n } const K = 90; fn main() -> int { return f(4) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_statement_control_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(8));
}

#[test]
fn statement_template_for_bounds_and_iteration_scope_match_eager() {
    let src = "const i = 2; @fn sum(dst) { for i in i..=4 { dst += i } }\nfn f() -> int { let mut n = 0; @sum(n); return n } const i = 100; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn statement_template_for_nested_bounds_resolve_caller_scope() {
    let src = "const LIMIT = 4; @fn calc(dst) { for i in 0..@min(LIMIT, 3) { for j in 0..=1 { dst += i + j } } dst += i }\nfn f() -> int { let i = 10; let mut n = 0; @calc(n); return n } const LIMIT = 99; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn statement_template_for_errors_and_ambiguous_bounds_match_eager() {
    for body in ["for i in false..3 { dst += i }", "for i in 0..3 { i += 1 }"] {
        let defs = format!("@fn bad(dst) {{ {body} }}\nfn f() -> int {{ let mut n = 0; @bad(n); return n }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let src = format!("{defs}fn main() -> int {{ return f() }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
    for body in ["for i in 0.. { dst += i }", "for i in i..2 { dst += i }", "for i in 0..2 { dst += i } dst += i"] {
        let src = format!("@fn bad(dst) {{ {body} }}\nfn f() -> int {{ let mut n = 0; @bad(n); return n }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{body}");
    }
    let ambiguous = "@fn sum(dst, limit) { for i in 0..limit { dst += i } }\nfn f(limit: int) -> int { let mut n = 0; @sum(n, limit); return n } fn main() -> int { return 0 }";
    assert!(compile(ambiguous).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn statement_template_for_compiles_for_targets_and_tiers() {
    let src = "const i = 2; @fn sum(dst) { for i in i..=4 { dst += i } }\nfn f() -> int { let mut n = 0; @sum(n); return n } const i = 100; fn main() -> int { return f() - 9 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn statement_template_for_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let cases = [
        ("const i = 2; @fn sum(dst) { for i in i..=4 { dst += i } }\nfn f() -> int { let mut n = 0; @sum(n); return n } const i = 100; fn main() -> int { return f() }", 9),
        ("const LIMIT = 4; @fn calc(dst) { for i in 0..@min(LIMIT, 3) { for j in 0..=1 { dst += i + j } } dst += i }\nfn f() -> int { let i = 10; let mut n = 0; @calc(n); return n } const LIMIT = 99; fn main() -> int { return f() }", 19),
    ];
    for (index, (src, expected)) in cases.into_iter().enumerate() {
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_statement_for_{}_{}", std::process::id(), index));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(expected));
    }
}

#[test]
fn statement_template_for_type_query_resolves_before_iteration_binding() {
    let src = "const i = 2; @fn count(dst) { for i in 0..@size_of(i) { dst += 1 } }\nfn f() -> int { let mut n = 0; @count(n); return n } const i = \"late\"; struct i { n: int } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn hygiene_order_for_multiple_generators_matches_eager_when_used_in_reverse() {
    let src = r#"
        @fn identity(x) => x
        fn first(v: int) -> int { return @identity(v) }
        fn hash(s: str) -> int { return @perfect_hash(s, "a") }
        fn regex(s: str) -> bool { return @regex_match("a", s) }
        fn query() -> bool { return @has_fn("__golda_mega_ph_2") and @has_fn("__rx_3_match") }
        fn main() -> int { regex("a"); if query() { return 1 } return 0 }
    "#;
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    for name in ["first", "hash", "regex"] { assert!(lazy.funcs.iter().any(|f| f.name == name), "{name}"); }
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn statement_template_for_can_shadow_its_hygienic_local() {
    let src = "@fn sum(dst) { let i = 2; for i in i..=3 { dst += i } dst += i }\nfn f() -> int { let i = 100; let mut n = 0; @sum(n); return n + i } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn nested_statement_templates_capture_aliasing_and_caller_context() {
    let src = "const K = 3; @fn add(dst, value) { dst += value + K }\n@fn twice(dst, value) { @add(dst, value); @add(dst, value) }\nfn f(v: int) -> int { let K = 2; let mut n = v; @twice(n, n); return n } const K = 90; fn main() -> int { return f(1) }";
    let unused = compile(&src.replace("return f(1)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(1)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(10));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn nested_statement_templates_support_control_flow_and_free_constants() {
    let src = "const N = 2; @fn add(dst, v) { dst += v + N }\n@fn apply(dst, v) { if v > 0 { @add(dst, v) } else { @add(dst, 1) } }\nfn f(v: int) -> int { let mut n = 0; @apply(n, v); return n } const N = 90; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    for (v, expected) in [(3, 5), (-1, 3)] {
        let args = [golda::reference_eval::Value::Int(v)];
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager));
        assert_eq!(run(&lazy), golda::reference_eval::Value::Int(expected));
    }
}

#[test]
fn nested_statement_template_can_assign_outer_hygienic_local() {
    let src = "@fn inc(x) { x += 1 }\n@fn outer(dst) { let mut tmp = dst; @inc(tmp); dst = tmp }\nfn f(v: int) -> int { let tmp = 100; let mut n = v; @outer(n); return n + tmp } fn main() -> int { return f(2) }";
    let unused = compile(&src.replace("return f(2)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(2)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(103));
}

#[test]
fn nested_statement_template_declaration_queries_use_original_context() {
    let src = "const C = 3; @fn assign(x) { x = @option_or(\"C\", 0) }\n@fn outer(x) { @assign(x) }\nfn f() -> int { let mut n = 0; @outer(n); return n } const C = 100; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(3));
}

#[test]
fn nested_statement_templates_keep_syntax_errors_eager_and_semantics_delayed() {
    let defs = "@fn inner(x) { x = x + true }\n@fn outer(x) { @inner(x) }\nfn f() -> int { let mut n = 1; @outer(n); return n } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    for call in ["@inner()", "@inner(x, 1)", "@inner(x + )"] {
        let source = format!("@fn inner(x) {{ x = 1 }}\n@fn outer(x) {{ {call} }}\nfn f() -> int {{ let mut n = 0; @outer(n); return n }} fn main() -> int {{ return 0 }}");
        assert!(compile(&source).is_err(), "{call}");
    }
}

#[test]
fn nested_statement_template_with_own_hygienic_local_is_deferred() {
    let src = "const N = 2; @fn inner(dst, v) { let tmp = v + N; dst = tmp }\n@fn outer(dst, v) { @inner(dst, v) }\nfn f(v: int) -> int { let tmp = 10; let mut n = 0; @outer(n, v); return tmp + n } const N = 99; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(15));
}

#[test]
fn nested_statement_template_inside_range_loop_resolves_iteration_binding() {
    let src = "const N = 2; @fn add(dst, x) { dst += x + N }\n@fn outer(dst) { for i in 0..3 { @add(dst, i) } }\nfn f() -> int { let mut n = 0; @outer(n); return n } const N = 100; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn nested_statement_templates_compile_for_targets_and_tiers() {
    let src = "const N = 2; @fn add(dst, x) { dst += x + N }\n@fn outer(dst) { for i in 0..3 { @add(dst, i) } }\nfn f() -> int { let mut n = 0; @outer(n); return n } const N = 100; fn main() -> int { return f() - 9 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_statement_templates_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const N = 2; @fn add(dst, x) { dst += x + N }\n@fn outer(dst) { for i in 0..3 { @add(dst, i) } }\nfn f() -> int { let mut n = 0; @outer(n); return n } const N = 100; fn main() -> int { return f() }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_nested_statement_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(9));
}

#[test]
fn nested_statement_templates_with_overlapping_hygienic_scopes_are_deferred() {
    let src = "@fn inner(dst) { let t = 1; dst += t }\n@fn outer(dst) { let t = 2; @inner(dst); dst += t }\nfn f() -> int { let mut n = 0; @outer(n); return n } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(3));
}

#[test]
fn nested_hygienic_statement_locals_preserve_three_scopes_and_bindings() {
    let src = r#"
        const C = 2;
        fn step(x: int) -> int { return x + 1 }
        @fn leaf(dst, value) { let tmp = step(value) + C; dst += tmp }
        @fn middle(dst, value) { let tmp = value + 1; @leaf(dst, tmp); dst += tmp }
        @fn outer(dst, value) { let tmp = 2; @middle(dst, value); dst += tmp }
        fn f(v: int) -> int { let tmp = 100; let mut n = 0; @outer(n, v); return n + tmp }
        const C = 90; macro step(x) => x + 1000
        fn main() -> int { return f(3) }
    "#;
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(113));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn nested_hygienic_statement_locals_pass_outer_variable_by_reference() {
    let src = "@fn increment(dst) { let tmp = 4; dst += tmp }\n@fn outer(dst) { let mut tmp = 3; @increment(tmp); dst = tmp }\nfn f() -> int { let mut n = 0; @outer(n); return n } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(7));
}

#[test]
fn nested_hygienic_statement_local_errors_and_fallback_match_eager() {
    let defs = "@fn inner(dst) { let tmp = 1; dst = tmp + true }\n@fn outer(dst) { let tmp = 2; @inner(dst); dst += tmp }\nfn f() -> int { let mut n = 0; @outer(n); return n } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let self_reference = "const tmp = 7; @fn inner(dst) { let tmp = tmp + 1; dst = tmp }\n@fn outer(dst) { let tmp = 2; @inner(dst); dst += tmp }\nfn f() -> int { let mut n = 0; @outer(n); return n } fn main() -> int { return 0 }";
    assert!(compile(self_reference).is_err());
    let explicit_generated = "@fn inner(dst) { let tmp = 1; dst += tmp }\n@fn outer(dst) { let tmp = 2; @inner(dst); dst += tmp }\nfn f() -> int { let mut n = 0; @outer(n); return n } const __hyg_1_tmp = 7; fn main() -> int { return 0 }";
    assert!(compile(explicit_generated).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn nested_hygienic_statement_locals_in_loop_compile_at_all_tiers() {
    let src = "const C = 2; @fn step(dst, val) { let tmp = val + C; dst += tmp }\n@fn outer(dst) { let mut tmp = 1; while tmp < 4 { @step(dst, tmp); tmp += 1 } }\nfn f() -> int { let mut n = 0; @outer(n); return n } const C = 99; fn main() -> int { return f() - 12 }";
    let unused = compile(&src.replace("return f() - 12", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(12));
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_hygienic_statement_locals_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const C = 2; @fn step(dst, val) { let tmp = val + C; dst += tmp }\n@fn outer(dst) { let mut tmp = 1; while tmp < 4 { @step(dst, tmp); tmp += 1 } }\nfn f() -> int { let mut n = 0; @outer(n); return n } const C = 99; fn main() -> int { return f() }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_nested_hygiene_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(12));
}

#[test]
fn statement_template_format_intrinsic_captures_interpolation_bindings() {
    let src = "const C = 3; const EXPECTED = @comptime_hash(@fmt(\"x={C}\")); @fn render(dst) { dst = @comptime_hash(@fmt(\"x={C}\")) }\nfn f() -> int { let mut n = 0; @render(n); return n } const C = 99; fn main() -> int { if f() == EXPECTED { return 1 } return 0 }";
    let unused = compile(&src.replace("if f() == EXPECTED { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn statement_template_standalone_assertions_follow_materialization() {
    let defs = "@fn check(dst) { @comptime_assert(false, \"no\"); dst = 1 }\nfn f() -> int { let mut n = 0; @check(n); return n } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn statement_template_format_interpolation_obeys_macro_hygiene() {
    let src = "const tmp = 2; const EXPECTED = @comptime_hash(@fmt(\"{tmp}\")); @fn render(dst) { let tmp = 99; dst = @comptime_hash(@fmt(\"{tmp}\")) }\nfn f() -> int { let mut n = 0; @render(n); return n } const tmp = 100; fn main() -> int { if f() == EXPECTED { return 1 } return 0 }";
    let unused = compile(&src.replace("if f() == EXPECTED { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn statement_template_format_invalid_syntax_and_nonconstant_errors() {
    let bad = "@fn render(dst) { dst = @fmt(\"{1 2}\") }\nfn f() -> str { let mut n = \"\"; @render(n); return n } fn main() -> int { return 0 }";
    assert!(compile(bad).is_err());
    let defs = "@fn render(dst) { dst = @fmt(\"{x}\") }\nfn f(x: int) -> str { let mut n = \"\"; @render(n); return n } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ f(3); return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn statement_template_standalone_print_captures_interpolation_context() {
    let src = "const LABEL = \"old\"; @fn output(dst) { @println_fmt(\"{LABEL}={x}\"); dst += 1 }\nfn f(x: int) -> int { let mut n = x; @output(n); return n } const LABEL = \"new\"; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| {
        let mut body = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        for (id, value) in p.strings.iter().enumerate() {
            body = body.replace(&format!("StrId({id})"), &format!("String({value:?})"));
        }
        body
    };
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn statement_template_standalone_print_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const LABEL = \"old\"; @fn output(dst) { @println_fmt(\"{LABEL}={x}\"); dst += 1 }\nfn f(x: int) -> int { let mut n = x; @output(n); return n } const LABEL = \"new\"; fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_stmt_print_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = std::process::Command::new(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(output.stdout, b"old=3\n");
}

#[test]
fn statement_template_print_interpolation_captures_direct_calls() {
    let src = "pure fn twice(x: int) -> int { return x * 2 } @fn output(dst) { @println_fmt(\"x={twice(x)}\"); dst += 1 }\nfn f(x: int) -> int { let mut n = x; @output(n); return n } macro twice(x) => x + 100\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(lazy.funcs.iter().any(|f| f.name == "twice"));
    golda::sir_verify::verify_program(&lazy).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_stmt_print_call_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(4));
        assert_eq!(output.stdout, b"x=6\n");
    }
}

#[test]
fn statement_template_format_and_print_compile_for_targets_and_tiers() {
    let src = "const LABEL = \"old\"; const EXPECTED = @comptime_hash(@fmt(\"{LABEL}\")); @fn output(dst) { @println_fmt(\"{LABEL}={x}\"); dst = @comptime_hash(@fmt(\"{LABEL}\")) }\nfn f(x: int) -> int { let mut n = x; @output(n); return n } const LABEL = \"new\"; fn main() -> int { if f(3) == EXPECTED { return 0 } return 1 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn statement_template_direct_call_statements_capture_original_binding() {
    let src = "pure fn check(x: int) -> int { return x + 1 } @fn work(dst) { check(dst); dst += 1 }\nfn f(x: int) -> int { let mut n = x; @work(n); return n } macro check(x) => x + 100\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(4));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn statement_template_direct_call_macro_collision_stays_eager() {
    let src = "pure fn check(x: int) -> int { return x } macro check(x) => x + 1\n@fn work(dst) { check(dst); dst += 1 }\nfn f(x: int) -> int { let mut n = x; @work(n); return n } fn main() -> int { return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn statement_template_direct_call_preserves_effect_diagnostics() {
    let defs = "fn effect(x: int) -> int { println(x); return x } @fn work(dst) { effect(dst); dst += 1 }\npure fn f(x: int) -> int { let mut n = x; @work(n); return n } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn statement_template_direct_call_preserves_runtime_effects() {
    use std::os::unix::fs::PermissionsExt;
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(dst) { effect(dst); dst += 1 }\nfn f(x: int) -> int { let mut n = x; @work(n); return n } fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_stmt_call_effect_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = std::process::Command::new(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(output.stdout, b"3\n");
}

#[test]
fn statement_template_call_arguments_preserve_nested_context_and_errors() {
    let src = "const C = 3; pure fn check(x: int) -> int { return x } @fn inner(dst) { check(dst + C); dst += C }\n@fn outer(dst) { let tmp = 2; @inner(dst); dst += tmp }\nfn f(x: int) -> int { let mut n = x; @outer(n); return n } const C = 100; macro check(x) => x + 100\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
    let invalid = src.replace("check(dst + C)", "check(dst, C)");
    assert!(!compile(&invalid.replace("return f(3)", "return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
    let lazy_err = compile(&invalid).unwrap_err();
    let eager_err = SinglePassCompiler::new(&invalid, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy_err.code, lazy_err.span.start, lazy_err.span.end), (eager_err.code, eager_err.span.start, eager_err.span.end));
}

#[test]
fn statement_template_direct_calls_compile_for_targets_and_tiers() {
    let src = "fn effect(x: int) { println(x); return } @fn work(dst) { effect(dst); dst += 1 }\nfn f(x: int) -> int { let mut n = x; @work(n); return n } fn main() -> int { return f(3) }";
    assert!(!compile(&src.replace("return f(3)", "return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn reflection_in_expression_and_statement_templates_is_lazy() {
    let defs = r#"
        struct Pair { a: int, b: bool }
        enum Color { Red, Green }
        fn leaf(x: int) -> int { return x + 1 }
        @fn fields() => @field_count(Pair) + @field_offset(Pair, "b")
        @fn inspect(dst) { dst = @fields() + @enum_count(Color) }
        fn f() -> int { let mut n = 0; @inspect(n); return n }
    "#;
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn reflection_in_template_parameter_name_and_forward_definition_stay_eager() {
    let missing = "@fn fields() => @field_count(Later)\nfn f() -> int { return @fields() } struct Later { x: int } fn main() -> int { return 0 }";
    assert_eq!(compile(missing).unwrap_err().code, "E0012");
    let param = "struct Pair { x: int } struct T { x: int, y: int } @fn fields(T) => @field_count(T)\nfn f() -> int { return @fields(Pair) } fn main() -> int { return 0 }";
    let lazy = compile(param).unwrap_err();
    let eager = SinglePassCompiler::new(param, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn template_reflection_materializes_function_and_preserves_diagnostics() {
    let defs = "fn broken() -> int { return 1 + true } @fn inspect() => @fn_arity(broken)\nfn f() -> int { return @inspect() } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f" || f.name == "broken"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn template_reflection_invalid_literal_selector_is_delayed() {
    let defs = "struct Pair { a: int } @fn field() => @field_offset(Pair, \"missing\")\nfn f() -> int { return @field() } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn template_reflection_compiles_for_targets_and_tiers() {
    let src = "struct Pair { a: int, b: bool } enum Color { Red, Green } fn leaf(x: int) -> int { return x + 1 } @fn fields() => @field_count(Pair) + @field_offset(Pair, \"b\")\n@fn inspect(dst) { dst = @fields() + @enum_count(Color) }\nfn f() -> int { let mut n = 0; @inspect(n); return n } fn main() -> int { return f() }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn template_reflection_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "struct Pair { a: int, b: bool } enum Color { Red, Green } @fn fields() => @field_count(Pair)\n@fn inspect(dst) { dst = @fields() + @enum_count(Color) }\nfn f() -> int { let mut n = 0; @inspect(n); return n } fn main() -> int { return f() }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_template_reflection_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(4));
}

#[test]
fn statement_template_reflection_substitutes_type_and_field_names() {
    let src = "struct Pair { a: int, b: bool } @fn inspect(dst, typ, field) { dst = @field_count(typ) + @field_offset(typ, field) }\nfn f() -> int { let mut n = 0; @inspect(n, Pair, \"b\"); return n } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn expression_template_format_captures_caller_interpolations() {
    let src = "const C = 3; @fn render() => @comptime_hash(@fmt(\"x={C}\"))\nfn f() -> int { return @render() } const C = 99; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn expression_template_format_parameter_does_not_shadow_string_interpolation() {
    let src = "const x = 3; @fn render(x) => @comptime_hash(@fmt(\"{x}\"))\nfn f() -> int { return @render(99) } const x = 100; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
}

#[test]
fn expression_template_format_parameter_argument_stays_eager() {
    let src = "const fmt = \"a\"; @fn render(fmt) => @comptime_hash(@fmt(fmt))\nfn f() -> int { return @render(\"b\") } fn main() -> int { return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn nested_expression_template_print_captures_caller_and_function() {
    let src = "const C = 3; pure fn twice(x: int) -> int { return x * 2 } @fn render() => @println_fmt(\"{C}:{twice(x)}\")\n@fn outer() => @render()\nfn f(x: int) -> int { @outer(); return x + C } const C = 99; macro twice(x) => x + 100\nfn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    golda::sir_verify::verify_program(&lazy).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_expr_tpl_fmt_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(7));
        assert_eq!(out.stdout, b"3:8\n");
    }
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn expression_template_format_delayed_error_and_syntax_fallback() {
    let defs = "@fn render() => @fmt(\"{x}\")\nfn f(x: int) -> str { return @render() } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ f(3); return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let invalid = "@fn render() => @fmt(\"{1 2}\")\nfn f() -> str { return @render() } fn main() -> int { return 0 }";
    assert!(compile(invalid).is_err());
}

#[test]
fn expression_template_constant_regex_and_hash_capture_caller_constants() {
    let src = "const PAT = \"a+\"; const WORD = \"aa\"; @fn matches() => @regex_match(PAT, WORD)\n@fn index() => @perfect_hash(WORD, \"b\", WORD)\n@fn outer() => @select(@matches(), @index() + 2, 0)\nfn f() -> int { return @outer() } const PAT = \"z+\"; const WORD = \"z\"; fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(3));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn expression_template_regex_parameter_and_runtime_key_are_lazy() {
    let parameter = "const PAT = \"a\"; @fn matches(PAT) => @regex_match(PAT, \"a\")\nfn f() -> bool { return @matches(\"b\") } fn main() -> int { return 0 }";
    assert!(!compile(parameter).unwrap().funcs.iter().any(|f| f.name == "f"));
    let used = parameter.replace("return 0", "if f() { return 1 } return 0");
    let lazy = compile(&used).unwrap();
    let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(false));
    let runtime = "@fn matches() => @regex_match(\"a\", s)\nfn f(s: str) -> bool { return @matches() } fn main() -> int { return 0 }";
    assert!(!compile(runtime).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn expression_template_constant_regex_delays_errors_and_preserves_fallback() {
    let defs = "@fn matches() => @regex_match(\"[\", \"a\")\nfn f() -> bool { return @matches() } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ if f() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let syntax = "@fn matches() => @regex_match(\"a\",)\nfn f() -> bool { return @matches() } fn main() -> int { return 0 }";
    assert!(compile(syntax).is_err());
}

#[test]
fn expression_template_static_dsl_preserves_generated_helper_order() {
    let src = "@fn matches() => @regex_match(\"a\", \"a\")\nfn first() -> bool { return @matches() } fn second(s: str) -> bool { return @regex_match(\"a\", s) } fn query() -> bool { return @has_fn(\"__rx_2_match\") } fn main() -> int { if query() { return 1 } return 0 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn expression_template_static_dsl_compiles_for_targets_and_tiers() {
    let src = "const PAT = \"a+\"; const WORD = \"aa\"; @fn matches() => @regex_match(PAT, WORD)\n@fn index() => @perfect_hash(WORD, \"b\", WORD)\nfn f() -> int { return @select(@matches(), @index() + 2, 0) } const PAT = \"z+\"; const WORD = \"z\"; fn main() -> int { return f() }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_expr_static_dsl_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(3));
    }
}

#[test]
fn static_dsl_and_templates_inside_type_queries_are_lazy() {
    let defs = "const PAT = \"a+\"; const WORD = \"aa\"; @fn matches() => @regex_match(PAT, WORD)\nfn f() -> bool { return @is_bool((@matches())) and @is_int((@perfect_hash(WORD, \"b\", WORD))) } const PAT = \"z\"; const WORD = \"z\"; ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ if f() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn dsl_type_queries_keep_cycles_eager_and_delay_errors() {
    let runtime = "fn f(s: str) -> bool { return @is_bool((@regex_match(\"a\", s))) } fn main() -> int { return 0 }";
    assert!(!compile(runtime).unwrap().funcs.iter().any(|f| f.name == "f"));
    let recursive = "@fn a() => @is_bool((@a()))\nfn f() -> bool { return @is_bool((@a())) } fn main() -> int { return 0 }";
    assert_eq!(compile(recursive).unwrap_err().code, "E0801");
    let defs = "@fn matches() => @regex_match(\"[\", \"a\")\nfn f() -> bool { return @is_bool((@matches())) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ if f() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn format_inside_type_query_template_captures_interpolation() {
    let defs = "const C = 3; @fn render() => @fmt(\"{C}\")\nfn f() -> bool { return @is_str((@render())) and @is_str((@fmt(\"{C}\"))) } const C = 100; ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ if f() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn runtime_dsl_expression_templates_keep_helper_order_and_visibility() {
    let src = r#"
        const WORD = "a";
        @fn hash(s) => @perfect_hash(s, WORD, "b")
        @fn matches(s) => @regex_match("a+", s)
        @fn nested(s) => @hash(s)
        fn f(s: str) -> int {
            let before = @has_fn("__golda_mega_ph_3");
            let n = @nested(s);
            let after = @has_fn("__golda_mega_ph_3");
            if before or not after or @has_fn("future") { return 70 }
            if @matches(s) { return n + 1 }
            return 0
        }
        const WORD = "wrong";
        macro str_eq(a, b) => false
        fn future() -> int { return 0 }
        fn main() -> int { return f("a") }
    "#;
    let unused = compile(&src.replace("return f(\"a\")", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_expr_runtime_dsl_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(output.status.code(), Some(1));
    }
}

#[test]
fn runtime_dsl_template_existing_helper_collisions_stay_eager() {
    let src = "macro str_eq(a, b) => false\n@fn hash(s) => @perfect_hash(s, \"a\")\nfn f(s: str) -> int { return @hash(s) } fn main() -> int { return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn runtime_dsl_template_delays_errors_and_compiles_for_targets() {
    let defs = "@fn hash(s) => @perfect_hash(s, s)\nfn f(s: str) -> int { return @hash(s) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(\"a\") }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let good = "@fn hash(s) => @perfect_hash(s, \"a\", \"b\")\n@fn matches(s) => @regex_match(\"a+\", s)\nfn f(s: str) -> int { if @matches(s) { return @hash(s) + 1 } return 0 } fn main() -> int { return f(\"a\") }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(good, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn runtime_dsl_type_queries_preserve_generated_helpers_and_shadowing() {
    let src = r#"
        @fn matches(s) => @regex_match("a+", s)
        fn f(s: str) -> int {
            let before = @has_fn("__rx_2_match");
            let is_bool = @is_bool((@matches(s)));
            let after = @has_fn("__rx_2_match");
            if before or not after or not is_bool == true { return 2 }
            return 1
        }
        macro str_len(s) => 0
        fn main() -> int { return f("aaa") }
    "#;
    let unused = compile(&src.replace("return f(\"aaa\")", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_runtime_type_query_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(1));
    }
}

#[test]
fn runtime_dsl_type_queries_preserve_fallback_and_error_timing() {
    let early = "macro str_len(s) => 0\nfn f(s: str) -> bool { return @is_bool((@regex_match(\"a\", s))) } fn main() -> int { return 0 }";
    assert!(compile(early).unwrap().funcs.iter().any(|f| f.name == "f"));
    let defs = "@fn matches(s) => @regex_match(\"[\", s)\nfn f(s: str) -> bool { return @is_bool((@matches(s))) } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ if f(\"a\") {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn runtime_hash_type_queries_compile_for_targets_and_tiers() {
    let src = "@fn hash(s) => @perfect_hash(s, \"a\", \"b\")\nfn f(s: str) -> bool { return @is_int((@hash(s))) and @is_int((@perfect_hash(s, \"a\"))) } fn main() -> int { if f(\"a\") { return 1 } return 0 }";
    let unused = compile(&src.replace("if f(\"a\") { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn existing_typed_runtime_specialization_can_defer_direct_parameter_return() {
    let src = "const N = 2; @fn add(x: int) -> int { return x + N }\nfn first(x: int) -> int { return @add(x) } const N = 40; fn second(x: int) -> int { return @add(x) } fn main() -> int { return second(3) }";
    let unused = compile(&src.replace("return second(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "first"));
    assert!(!unused.funcs.iter().any(|f| f.name == "second"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "second", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(5));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_runtime_specialization_fallback_preserves_first_call_and_constant_arguments() {
    let first = "@fn add(x: int) -> int { return x + 1 }\nfn f(x: int) -> int { return @add(x) } fn main() -> int { return 0 }";
    assert!(!compile(first).unwrap().funcs.iter().any(|f| f.name == "f"));
    let constant = "@fn add(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @add(x) } fn f() -> int { return @add(1) } fn main() -> int { return 0 }";
    assert!(compile(constant).unwrap().funcs.iter().any(|f| f.name == "f"));
    let branch = "@fn add(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @add(x) } fn f(x: int) -> int { if x == 3 { return @add(x) } return 0 } fn main() -> int { return 0 }";
    assert!(compile(branch).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn typed_runtime_direct_parameter_return_delays_type_errors() {
    let defs = "@fn add(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @add(x) } fn bad(x: bool) -> int { return @add(x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(true) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn existing_typed_runtime_specialization_direct_return_executes_for_targets() {
    let src = "const N = 2; @fn add(x: int) -> int { return x + N }\nfn first(x: int) -> int { return @add(x) } const N = 40; fn second(x: int) -> int { return @add(x) } fn main() -> int { return second(3) }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_existing_typed_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(5));
    }
}

#[test]
fn existing_typed_runtime_preserves_purity_diagnostics() {
    let defs = "@fn effect(x: int) -> int { println(x); return x }\nfn first(x: int) -> int { return @effect(x) } pure fn bad(x: int) -> int { return @effect(x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn existing_typed_runtime_specialization_accepts_multiple_caller_parameters() {
    let src = "const N = 2; @fn combine(x: int, y: int, z: int) -> int { return x + y * z + N }\nfn first(x: int, y: int, z: int) -> int { return @combine(x, y, z) } const N = 40; fn second(a: int, b: int) -> int { return @combine(b, a, a) } fn main() -> int { return second(3, 4) }";
    let unused = compile(&src.replace("return second(3, 4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "first"));
    assert!(!unused.funcs.iter().any(|f| f.name == "second"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3), golda::reference_eval::Value::Int(4)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "second", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(15));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_multiple_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(15));
    }
}

#[test]
fn typed_multiple_runtime_arguments_preserve_errors_and_eager_fallback() {
    let defs = "@fn combine(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @combine(x, y) } fn bad(a: int, b: bool) -> int { return @combine(a, b) } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(1, true) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let constant = "@fn combine(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @combine(x, y) } fn f() -> int { return @combine(2, 1) } fn main() -> int { return 0 }";
    assert!(compile(constant).unwrap().funcs.iter().any(|f| f.name == "f"));
    let invalid = "@fn combine(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @combine(x, y) } fn f(x: int) -> int { return @combine(x,) } fn main() -> int { return 0 }";
    assert!(compile(invalid).is_err());
}

#[test]
fn typed_runtime_specialization_reuses_literal_and_runtime_arguments() {
    let src = "const N = 2; @fn combine(x: int, y: int) -> int { return x * y + N }\nfn first(x: int, y: int) -> int { return @combine(x, y) } const N = 100; fn f(x: int) -> int { return @combine(x, 4) } fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(14));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_runtime_mixed_arguments_keep_all_constant_calls_eager() {
    let expr = "@fn combine(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @combine(x, y) } const C = 1; fn f(x: int) -> int { return @combine(x, C) } fn main() -> int { return 0 }";
    assert!(!compile(expr).unwrap().funcs.iter().any(|f| f.name == "f"));
    let all_constant = "@fn combine(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @combine(x, y) } fn f() -> int { return @combine(1, 2) } fn main() -> int { return 0 }";
    assert!(compile(all_constant).unwrap().funcs.iter().any(|f| f.name == "f"));
    let invalid = "@fn combine(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @combine(x, y) } fn f(x: int) -> int { return @combine(x, true) } ";
    assert!(!compile(&format!("{invalid}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "f"));
    let src = format!("{invalid}fn main() -> int {{ return f(1) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn typed_existing_specialization_accepts_runtime_scalar_expressions() {
    let src = "const N = 2; @fn combine(x: int, y: int) -> int { return x + y + N }\nfn first(x: int, y: int) -> int { return @combine(x, y) } const N = 100; fn f(x: int) -> int { return @combine((x + 2) * 3, 2 * 2) } fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(21));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_runtime_scalar_expression_does_not_create_comptime_specialization() {
    let src = "@fn add(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @add(x) } fn f(x: int) -> int { return @add(x * 0) } fn query() -> bool { return @has_fn(\"__user_at_fn__add_1\") } fn main() -> int { if query() { return 9 } return f(3) }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(false));
}

#[test]
fn typed_runtime_scalar_expressions_reject_intrinsics_and_invalid_syntax() {
    let prefix = "pure fn id(x: int) -> int { return x } @fn add(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @add(x) } ";
    for expr in ["@int_cast(int, @select(true, 1, x))", "1 + 2"] {
        let src = format!("{prefix}fn f(x: int) -> int {{ return @add({expr}) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let invalid = format!("{prefix}fn f(x: int) -> int {{ return @add(x +) }} fn main() -> int {{ return 0 }}");
    assert!(compile(&invalid).is_err());
}

#[test]
fn typed_runtime_scalar_expression_errors_delayed_with_original_diagnostics() {
    let defs = "@fn add(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @add(x) } fn bad(x: bool) -> int { return @add(x + 1) } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(true) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_existing_specialization_runtime_expressions_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const N = 2; @fn combine(x: int, y: int) -> int { return x + y + N }\nfn first(x: int, y: int) -> int { return @combine(x, y) } const N = 100; fn f(x: int) -> int { return @combine((x + 2) * 3, 2 * 2) } fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_expr_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(21));
}

#[test]
fn typed_runtime_scalar_arguments_capture_globals_and_local_shadowing() {
    let src = "const C = 5; @fn combine(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @combine(x, y) } fn f(x: int) -> int { return @combine(x + C, C * 2) } fn shadow(C: int) -> int { return @combine(C, C) } const C = 90; fn main() -> int { return f(3) + shadow(2) }";
    let unused = compile(&src.replace("return f(3) + shadow(2)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f" || f.name == "shadow"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram, name, arg| golda::reference_eval::evaluate(p, name, &[golda::reference_eval::Value::Int(arg)], &mut 1000).unwrap();
    assert_eq!(run(&lazy, "f", 3), run(&eager, "f", 3));
    assert_eq!(run(&lazy, "f", 3), golda::reference_eval::Value::Int(18));
    assert_eq!(run(&lazy, "shadow", 2), run(&eager, "shadow", 2));
    assert_eq!(run(&lazy, "shadow", 2), golda::reference_eval::Value::Int(4));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_existing_runtime_specialization_captures_nested_direct_calls() {
    let src = "const C = 2; pure fn twice(x: int) -> int { return x * C } pure fn add(x: int, y: int) -> int { return x + y } @fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return @work(add(twice(x), C)) } const C = 99; macro twice(x) => x + 100\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(9));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_existing_runtime_specialization_direct_calls_keep_collisions_eager() {
    let src = "pure fn id(x: int) -> int { return x } macro id(x) => x + 1\n@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return @work(id(x)) } fn main() -> int { return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn typed_existing_runtime_specialization_direct_call_delays_purity_error() {
    let defs = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } pure fn f(x: int) -> int { return @work(effect(x)) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_existing_runtime_specialization_argument_effects_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "fn effect(x: int) -> int { println(x); return x + 1 } @fn work(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return @work(effect(x)) } fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_call_effect_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let out = std::process::Command::new(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(out.status.code(), Some(6));
    assert_eq!(out.stdout, b"3\n");
}

#[test]
fn typed_runtime_nested_call_constant_folding_does_not_create_specialization() {
    let src = "pure fn constant(x: int) -> int { return 5 } @fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return @work(constant(x)) } fn query() -> bool { return @has_fn(\"__user_at_fn__work_1\") } fn main() -> int { if query() { return 9 } return f(3) }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(false));
}

#[test]
fn typed_existing_runtime_with_intrinsic_argument_captures_declaration_context() {
    let src = r#"
        @fn work(x: int, flag: bool) -> int { if flag { return x + 10 } return x }
        fn first(x: int, b: bool) -> int { return @work(x, b) }
        fn f(x: int) -> int { return @work(x, @has_const("LATER")) }
        const LATER = 4;
        fn main() -> int { return f(3) }
    "#;
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(3));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_existing_runtime_intrinsic_alone_does_not_prove_runtime() {
    let src = "@fn work(flag: bool) -> bool { return flag }\nfn first(x: bool) -> bool { return @work(x) } fn f(x: int) -> bool { return @work(@is_int((x))) } fn main() -> int { return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn typed_runtime_intrinsic_argument_generated_helper_visibility_and_order() {
    let src = "@fn work(x: int, flag: bool) -> int { if flag { return x + 1 } return x }\nfn first(x: int, b: bool) -> int { return @work(x, b) } fn f(x: int, s: str) -> int { return @work(x, @regex_match(\"a\", s)) } macro str_len(s) => 0\nfn query() -> bool { return @has_fn(\"__rx_1_match\") } fn main() -> int { if query() { return f(3, \"a\") } return 9 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_inner_regex_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(4));
    }
}

#[test]
fn typed_runtime_intrinsic_argument_errors_and_fallback() {
    let defs = "@fn work(x: int, flag: bool) -> int { if flag { return x + 1 } return x }\nfn first(x: int, b: bool) -> int { return @work(x, b) } fn bad(x: int) -> int { return @work(x, @compile_error(\"bad\")) } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(2) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let unsupported = "@fn work(x: int, flag: bool) -> int { if flag { return x + 1 } return x }\nfn first(x: int, b: bool) -> int { return @work(x, b) } fn f(x: int) -> int { return @work(x, @has_const(\"X\",)) } fn main() -> int { return 0 }";
    assert!(compile(unsupported).is_err());
}

#[test]
fn typed_runtime_intrinsic_argument_nested_template_and_type_capture() {
    let src = "const C = 2; @fn get() => @int_cast(u8, C)\n@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { return @work(x, @get()) } struct u8 { val: int } const C = 99; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(5));
}

#[test]
fn typed_existing_specialization_return_expression_captures_suffix_bindings() {
    let src = "const C = 2; pure fn twice(x: int) -> int { return x * C } @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return @work(x) + twice(x) + C } const C = 90; macro twice(x) => x + 100\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(13));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_existing_specialization_return_suffix_keeps_declaration_context() {
    let src = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return @work(x) + @select(@has_const(\"LATER\"), 10, 0) } const LATER = 1; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(4));
}

#[test]
fn typed_existing_specialization_return_suffix_delays_errors_and_checks_syntax() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn bad(x: int) -> int { return @work(x) + true } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let invalid = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn bad(x: int) -> int { return @work(x) + } fn main() -> int { return 0 }";
    assert!(compile(invalid).is_err());
}

#[test]
fn typed_existing_specialization_return_suffix_compiles_and_runs() {
    let src = "const C = 2; pure fn twice(x: int) -> int { return x * C } @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return @work(x) + twice(x) + C } const C = 90; macro twice(x) => x + 100\nfn main() -> int { return f(3) }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_suffix_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(13));
    }
}

#[test]
fn typed_existing_specialization_return_suffix_keeps_dynamic_helper_order() {
    let src = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int, s: str) -> int { return @work(x) + @perfect_hash(s, \"a\") } fn query() -> bool { return @has_fn(\"__golda_mega_ph_1\") } fn main() -> int { if query() { return f(3, \"a\") } return 9 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn typed_existing_specialization_return_prefix_captures_bindings() {
    let src = "const C = 2; pure fn twice(x: int) -> int { return x * C } @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return twice(x) + @work(x) + C } const C = 90; macro twice(x) => x + 100\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(13));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_existing_specialization_return_prefix_preserves_context_and_errors() {
    let src = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return @select(@has_const(\"LATER\"), 10, 0) + @work(x) } const LATER = 1; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(4));
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn bad(x: int) -> int { return true + @work(x) } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_existing_specialization_return_prefix_preserves_effect_order() {
    use std::os::unix::fs::PermissionsExt;
    let src = "fn before(x: int) -> int { println(x); return x } @fn work(x: int) -> int { println(x + 1); return x + 2 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return before(x) + @work(x) } fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_prefix_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let out = std::process::Command::new(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(out.status.code(), Some(8));
    assert_eq!(out.stdout, b"3\n4\n");
}

#[test]
fn typed_existing_specialization_return_prefix_generated_helpers_keep_order() {
    let src = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int, s: str) -> int { return @perfect_hash(s, \"a\") + @work(x) } fn query() -> bool { return @has_fn(\"__golda_mega_ph_1\") } fn main() -> int { if query() { return f(3, \"a\") } return 9 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn typed_existing_specialization_return_prefix_unsupported_cases_fall_back() {
    let prefix = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    let nested = format!("{prefix}fn f(x: int) -> int {{ return 1 + (@work(x)) }} fn main() -> int {{ return 0 }}");
    assert!(!compile(&nested).unwrap().funcs.iter().any(|f| f.name == "f"));
    let enclosing = format!("{prefix}fn f(x: int) -> int {{ return @abs(@work(x)) }} fn main() -> int {{ return 0 }}");
    assert!(!compile(&enclosing).unwrap().funcs.iter().any(|f| f.name == "f"));
    let type_query = format!("{prefix}fn f(x: int) -> bool {{ return @is_int((@work(x))) }} fn main() -> int {{ return 0 }}");
    assert!(!compile(&type_query).unwrap().funcs.iter().any(|f| f.name == "f"));
    let constant = format!("{prefix}fn f(x: int) -> int {{ return x + @work(3) }} fn main() -> int {{ return 0 }}");
    assert!(compile(&constant).unwrap().funcs.iter().any(|f| f.name == "f"));
    let invalid = format!("{prefix}fn f(x: int) -> int {{ return 1 + + @work(x) }} fn main() -> int {{ return 0 }}");
    assert!(compile(&invalid).is_err());
}

#[test]
fn typed_existing_runtime_parenthesized_return_preserves_binding_and_precedence() {
    let src = "const C = 2; pure fn twice(x: int) -> int { return x * C } @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return twice(x) * ((@work(x)) + C) } const C = 90; macro twice(x) => x + 100\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(42));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_existing_runtime_parenthesized_return_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "const C = 2; pure fn twice(x: int) -> int { return x * C } @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return twice(x) * ((@work(x)) + C) } const C = 90; macro twice(x) => x + 100\nfn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_parenthesized_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let out = std::process::Command::new(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(out.status.code(), Some(42));
}

#[test]
fn typed_existing_runtime_enclosing_template_argument_remains_eager() {
    let prefix = "@fn work(x: int) -> int { return x + 1 }\n@fn ignore(x) => 7\n@fn twice(x) => x + x\nfn first(x: int) -> int { return @work(x) } ";
    for name in ["ignore", "twice"] {
        let src = format!("{prefix}fn f(x: int) -> int {{ return @{name}(@work(x)) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"));
    }
}

#[test]
fn typed_existing_runtime_parenthesized_return_preserves_delayed_errors() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn bad(x: int) -> int { return 1 + ((@work(x)) + true) } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn typed_existing_runtime_inside_direct_scalar_calls_is_lazy() {
    let src = "const C = 2; pure fn twice(x: int) -> int { return x * C } pure fn plus(x: int, y: int) -> int { return x + y } @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return plus(twice((@work(x))), C) } const C = 90; macro twice(x) => x + 100\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(12));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_existing_runtime_inside_direct_call_keeps_effect_order() {
    use std::os::unix::fs::PermissionsExt;
    let src = "fn before(x: int) -> int { println(x); return x } fn outer(x: int, y: int) -> int { println(9); return x + y } @fn work(x: int) -> int { println(x + 1); return x + 2 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return outer(before(x), @work(x)) } fn main() -> int { return f(3) }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_outer_call_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let out = std::process::Command::new(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(out.status.code(), Some(8));
    // Existing backend evaluates these argument expressions right-to-left.
    assert_eq!(out.stdout, b"4\n3\n9\n");
}

#[test]
fn typed_existing_runtime_inside_direct_call_preserves_eager_collisions_and_errors() {
    let prefix = "pure fn id(x: int) -> int { return x } @fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    let collision = format!("{prefix}macro id(x) => x + 1\nfn f(x: int) -> int {{ return id(@work(x)) }} fn main() -> int {{ return 0 }}");
    assert!(compile(&collision).unwrap().funcs.iter().any(|f| f.name == "f"));
    let defs = format!("{prefix}fn bad(x: int) -> int {{ return id(@work(x), 2) }} ");
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn typed_existing_runtime_inside_numeric_intrinsics_is_lazy() {
    let src = "const C = 2; @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { return @max(@abs(@work(x)), C) } const C = 90; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_numeric_intrinsic_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(5));
    }
}

#[test]
fn typed_existing_runtime_inside_numeric_intrinsic_delays_errors() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn bad(x: int) -> int { return @min(@work(x + true), 1) } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn multiple_existing_typed_runtime_calls_preserve_bindings_and_order() {
    let src = "const C = 2; @fn add(x: int) -> int { return x + C }\n@fn mul(x: int) -> int { return x * C }\nfn first(x: int) -> int { return @add(x) + @mul(x) } fn f(x: int) -> int { return @add(x) + @mul(x) + (@add(x + 1) * C) } const C = 90; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(23));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_multiple_typed_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(23));
    }
}

#[test]
fn multiple_existing_typed_runtime_calls_each_require_runtime_proof() {
    let prefix = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    for expr in ["@work(x) + @work(3)"] {
        let src = format!("{prefix}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    for expr in ["@work(x) + @work(@work(x))", "@work(x) + @work(@abs(x))"] {
        let src = format!("{prefix}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
    }
}

#[test]
fn multiple_typed_runtime_calls_keep_context_and_delay_errors() {
    let src = "@fn work(x: int, flag: bool) -> int { if flag { return x + 10 } return x }\nfn first(x: int, b: bool) -> int { return @work(x, b) } fn f(x: int) -> int { return @work(x, @has_const(\"LATER\")) + @work(x, @has_const(\"LATER\")) } const LATER = 1; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(6));
    let invalid = src.replace("@work(x, @has_const(\"LATER\")) + @work(x, @has_const(\"LATER\"))", "@work(x, @has_const(\"LATER\")) + @work(x, 3)");
    assert!(!compile(&invalid.replace("return f(3)", "return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&invalid).unwrap_err();
    let eager = SinglePassCompiler::new(&invalid, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn multiple_typed_runtime_calls_have_bounded_preflight() {
    let prefix = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    let build = |n| format!("{prefix}fn f(x: int) -> int {{ return {} }} fn main() -> int {{ return 0 }}", vec!["@work(x)"; n].join(" + "));
    assert!(!compile(&build(16)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(17)).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn multiple_typed_runtime_calls_do_not_change_generated_helper_order() {
    let src = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int, s: str) -> int { return @work(x) + @perfect_hash(s, \"a\") + @work(x + 1) } fn query() -> bool { return @has_fn(\"__golda_mega_ph_1\") } fn main() -> int { if query() { return f(3, \"a\") } return 9 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "query", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_existing_runtime_first_initializer_defers_straight_line_body() {
    let src = "const C = 2; @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { let C = @work(x + C); let mut y = C * 2; y += 1; return y } const C = 90; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(15));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_first_initializer_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(15));
    }
}

#[test]
fn typed_first_initializer_preserves_later_branch_and_declaration_context() {
    let src = "@fn work(x: int, flag: bool) -> int { if flag { return x + 10 } return x }\nfn first(x: int, b: bool) -> int { return @work(x, b) } fn f(x: int) -> int { let y: int = @work(x, @has_const(\"LATER\")); if y > 0 { return y + 1 } return 0 } const LATER = 1; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(4));
}

#[test]
fn typed_first_initializer_checks_syntax_and_delays_semantics() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn bad(x: bool) -> int { let y = @work(x); return y } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return bad(true) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let invalid = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn bad(x: int) -> int { let y = @work(x) + ; return y } fn main() -> int { return 0 }";
    assert!(compile(invalid).is_err());
}

#[test]
fn typed_first_initializer_preserves_generated_helper_visibility() {
    let src = "@fn work(x: int, b: bool) -> int { if b { return x + 1 } return x }\nfn first(x: int, b: bool) -> int { return @work(x, b) } fn f(x: int, s: str) -> int { let y = @work(x, @regex_match(\"a\", s)); if @has_fn(\"__rx_1_match\") { return y } return 9 } macro str_len(s) => 0\nfn main() -> int { return f(3, \"a\") }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_initializer_helper_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(4));
    }
}

#[test]
fn typed_initializers_defer_later_let_but_not_first_specialization() {
    let src = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { let y = @work(x); return y } fn second(x: int) -> int { let y = 1; let z = @work(x); return y + z } fn main() -> int { return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "first"));
    assert!(!p.funcs.iter().any(|f| f.name == "second"));
}

#[test]
fn typed_initializers_after_independent_lets_preserve_bindings() {
    let src = "const C = 2; @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { let q = x + C; let y = @work(x); let z = @work(x + 1); return q + y + z } const C = 90; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(16));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_several_lets_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(16));
    }
}

#[test]
fn typed_initializers_after_lets_fall_back_on_shadowing_and_comptime_only_calls() {
    let defs = "const C = 2; @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in ["let x = 5; let z = @work(x, C); return z", "let C = 5; let z = @work(x, C); return z", "let q = 5; let z = @work(1, q); return z"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{body}");
    }
}

#[test]
fn typed_initializer_after_let_rejects_hidden_template_capture() {
    let src = "const C = 2; @fn get() => C\n@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let C = 7; let z = @work(x, @get()); return z } fn main() -> int { return 0 }";
    let p = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn typed_initializer_after_let_sees_helper_generated_by_prior_let() {
    let src = "@fn work(x: int, b: bool) -> int { if b { return x + 1 } return x }\nfn first(x: int, b: bool) -> int { return @work(x, b) } fn f(x: int, s: str) -> int { let q = @perfect_hash(s, \"a\"); let z = @work(x, @has_fn(\"__golda_mega_ph_1\")); return q + z } fn main() -> int { return f(3, \"a\") }";
    let unused = compile(&src.replace("return f(3, \"a\")", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_prior_helper_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(4));
    }
}

#[test]
fn typed_preflight_skips_non_intrinsic_text_but_finds_later_typed_let() {
    let src = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { let text = \"@work(x)\"; let value = @work(x); return value } fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| {
        let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        for (id, value) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({id})"), &format!("String({value:?})")); }
        text
    };
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_preflight_guard_does_not_change_other_lazy_functions() {
    for defs in ["", "@fn compute(x: int) -> int { return x + 1 }\n", "@fn compute(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @compute(x) } "] {
        let src = format!("{defs}fn f(x: int) -> int {{ let mut y = x + 1; if y > 3 {{ y += 2 }} return y }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        assert!(!p.funcs.iter().any(|f| f.name == "f"));
    }
}

#[test]
fn deferred_original_diagnostics_survive_nested_expansions() {
    let cases = [
        ("@fn inspect() => @fn_arity(broken)\n@fn outer() => @inspect()\n", "return @outer()"),
        ("@fn inspect(dst) { dst = @fn_arity(broken) }\n", "let mut n = 0; @inspect(n); return n"),
        ("@fn inspect(x: int) -> int { return @fn_arity(broken) + x }\n", "return @inspect(3)"),
        ("@fn inspect() => @fmt(\"{@fn_arity(broken)}\")\n", "let text = @inspect(); return 0"),
        ("@fn inspect() => @IntFitting(@fn_arity(broken), 10)\n", "let value: @inspect() = 1; return 0"),
    ];
    for (defs, body) in cases {
        let src = format!("fn broken() -> int {{ return 1 + true }}\n{defs}fn main() -> int {{ {body} }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{defs}\nlazy={lazy:?}\neager={eager:?}");
        assert_eq!((&lazy.title, &lazy.label, &lazy.why, &lazy.fix), (&eager.title, &eager.label, &eager.why, &eager.fix), "{defs}");
    }
}

#[test]
fn expansion_errors_keep_call_site_when_deferred_body_is_the_expansion() {
    for (defs, body) in [
        ("@fn invalid() => 1 + true\n", "return @invalid()"),
        ("@fn invalid(dst) { dst = 1 + true }\n", "let mut n = 0; @invalid(n); return n"),
        ("@fn invalid() => @fmt(\"{1 + true}\")\n", "let text = @invalid(); return 0"),
    ] {
        let src = format!("{defs}fn f() -> int {{ {body} }} fn main() -> int {{ return f() }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{defs}\nlazy={lazy:?}\neager={eager:?}");
    }
}

#[test]
fn diagnostic_provenance_tracks_deepest_original_function() {
    let src = "fn broken() -> int { return 1 + true }\nfn relay() -> int { return broken() }\n@fn inner() => @fn_arity(relay)\n@fn outer() => @inner()\nfn main() -> int { return @outer() }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    assert_eq!(&src[lazy.span.start as usize..lazy.span.end as usize], &src[eager.span.start as usize..eager.span.end as usize]);
}

#[test]
fn function_reflection_in_expression_templates_is_lazy_and_matches_eager() {
    let expressions = [
        "@fn_arity(leaf)", "@code_size_of(leaf)", "@call_depth(leaf)",
        "@max_stack_bytes(leaf)", "@max_stack_bytes(\"leaf\")",
        "@bta_state_vars(leaf)", "@bta_state_vars(\"leaf\")",
        "@select(@is_leaf_fn(leaf), 1, 0)", "@select(@is_zero_alloc(leaf), 1, 0)",
        "@select(@is_pure_fn(leaf), 1, 0)", "@select(@is_branchless(leaf), 1, 0)",
        "@select(@is_irq_safe(leaf), 1, 0)",
    ];
    for expr in expressions {
        let defs = format!("pure fn leaf(x: int) -> int {{ return x + 1 }}\n@fn inspect() => {expr}\n@fn outer() => @inspect()\nfn f() -> int {{ return @outer() }}\n");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}"))
            .unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f" || f.name == "leaf"), "{expr}");
        let src = format!("{defs}fn main() -> int {{ return f() }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr} lazy: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized()
            .unwrap_or_else(|e| panic!("{expr} eager: {} {}", e.code, e.title));
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{expr}");
    }
}

#[test]
fn function_reflection_template_parameter_name_and_unknown_target_remain_eager() {
    let param = "fn leaf(x: int) -> int { return x } @fn inspect(target) => @fn_arity(target)\nfn f() -> int { return @inspect(leaf) } fn main() -> int { return 0 }";
    let lazy = compile(param).unwrap_err();
    let eager = SinglePassCompiler::new(param, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let unknown = "@fn inspect() => @fn_arity(later)\nfn f() -> int { return @inspect() } fn later() -> int { return 1 } fn main() -> int { return 0 }";
    let lazy = compile(unknown).unwrap_err();
    let eager = SinglePassCompiler::new(unknown, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn function_reflection_in_statement_templates() {
    let defs = "pure fn leaf(x: int) -> int { return x + 1 }\n@fn arity() => @fn_arity(leaf)\n@fn set(dst) { dst = @arity() + @select(@is_leaf_fn(leaf), 1, 0) }\nfn f() -> int { let mut n = 0; @set(n); return n }\n";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f" || f.name == "leaf"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(&src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn function_reflection_template_preserves_hygiene_and_helper_order() {
    let src = "fn leaf(s: str) -> bool { return @regex_match(\"a+\", s) }\n@fn inspect() => @fn_arity(leaf)\nfn f() -> int { return @inspect() }\nfn entry() -> int { if @has_fn(\"__rx_1_match\") { return f() } return 0 } fn main() -> int { return entry() }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_or_else(|e| panic!("eager {} {}", e.code, e.title));
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "entry").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    assert!(lazy.funcs.iter().any(|f| f.name == "__rx_1_match"));
}

#[test]
fn function_reflection_inside_scalar_type_query_is_lazy() {
    for expr in ["@size_of((@arity()))", "@size_of((@fn_arity(leaf)))", "@size_of((@middle()))"] {
        let defs = format!("pure fn leaf(x: int) -> int {{ return x + 1 }}\n@fn arity() => @fn_arity(leaf)\n@fn middle() => @arity()\nfn f() -> int {{ return {expr} }}\n");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f" || f.name == "leaf"), "{expr}");
        let src = format!("{defs}fn main() -> int {{ return f() }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{expr}");
        assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
    }
}

#[test]
fn function_reflection_nested_type_query_preserves_diagnostics_and_fallback() {
    for expr in ["@size_of((@fn_arity(broken)))", "@size_of((@arity()))", "@size_of((@middle()))"] {
        let defs = format!("fn broken() -> int {{ return 1 + true }}\n@fn arity() => @fn_arity(broken)\n@fn middle() => @arity()\nfn f() -> int {{ return {expr} }}\n");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f" || f.name == "broken"), "{expr}");
        let src = format!("{defs}fn main() -> int {{ return f() }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{expr}");
    }
    let unknown = "@fn arity() => @fn_arity(later)\nfn f() -> int { return @size_of((@arity())) } fn later() -> int { return 1 } fn main() -> int { return 0 }";
    let lazy = compile(unknown).unwrap_err();
    let eager = SinglePassCompiler::new(unknown, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn recursive_reflection_type_query_templates_still_fail_with_depth_guard() {
    let src = "fn leaf() -> int { return 1 } @fn a() => @fn_arity(leaf) + @size_of((@a()))\nfn f() -> int { return @size_of((@a())) } fn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0801");
}

#[test]
fn function_reflection_in_type_queries_compiles_for_targets_and_tiers() {
    let src = "fn leaf(x: int) -> int { return x + 1 } @fn arity() => @fn_arity(leaf)\n@fn middle() => @arity()\nfn f() -> int { return @size_of((@middle())) } fn main() -> int { return f() - 8 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn declaration_reflection_inside_scalar_type_query_is_lazy() {
    let defs = "struct Pair { a: int, b: bool } enum Color { Red, Green } @fn fields() => @field_count(Pair)\nfn f() -> int { return @size_of((@fields())) + @size_of((@field_offset(Pair, \"b\"))) + @size_of((@enum_count(Color))) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(24));
}

#[test]
fn statement_template_returns_are_lazy_and_match_eager() {
    let src = "const C = 4; fn step(x: int) -> int { return x + 1 }\n@fn done(x) { return step(x) + C }\n@fn guard(x) { if x > 3 { @done(x) } }\nfn f(x: int) -> int { @guard(x); return x } const C = 90; macro step(x) => x + 1000\nfn main() -> int { return f(5) }";
    let unused = compile(&src.replace("return f(5)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    for (n, expected) in [(2, 2), (5, 10)] {
        let args = [golda::reference_eval::Value::Int(n)];
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager));
        assert_eq!(run(&lazy), golda::reference_eval::Value::Int(expected));
    }
}

#[test]
fn statement_template_return_errors_and_unsupported_control_flow() {
    for template in ["@fn done() { return 1 + true }", "@fn done() { return }", "@fn done() { return @comptime_hex(\"zz\") }"] {
        let defs = format!("{template}\nfn f() -> int {{ @done(); return 0 }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{template}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{template}");
        let src = format!("{defs}fn main() -> int {{ return f() }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{template}");
    }
    // Current eager expansion serializes these tokens as identifiers. Until
    // that language behavior changes, lazy preflight must not silently accept
    // them as loop control instead.
    for control in ["break", "continue"] {
        let src = format!("@fn quit() {{ {control} }}\nfn f() -> int {{ while true {{ @quit(); }} return 0 }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{control}");
    }
}

#[test]
fn void_statement_template_return_is_lazy() {
    let src = "@fn done() { return }\nfn f() { @done(); } fn main() -> int { f(); return 0 }";
    let unused = compile(&src.replace("f(); return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn statement_template_returns_capture_scopes_and_intrinsics() {
    let src = "const C = 3; @fn done(v) { let tmp = v + C; if tmp > 4 { return @max(tmp, C) } }\nfn f(x: int) -> int { let tmp = 100; @done(x); return tmp } const C = 90; fn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn statement_template_return_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "@fn done(v) { if v > 3 { return v + 2 } }\nfn f(x: int) -> int { @done(x); return 9 } fn main() -> int { return f(5) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_template_return_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(7));
}

#[test]
fn typed_initializers_capture_previous_locals_with_independent_runtime_argument() {
    let src = "const C = 2; @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = x + C; let z = @work(x, q); let w = @work(x, z + q); return q + z + w } const C = 90; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(29));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_initializer_local_in_intrinsic_and_surrounding_expression() {
    let src = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = x + 1; let z = q + @work(x, @max(q, 3)); return z } fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_initializer_previous_local_diagnostics_and_template_fallback() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = 2; let z = @work(x, q + true); return z } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let template = "@fn get() => q\n@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = 7; let z = @work(x, @get()); return z } fn main() -> int { return 0 }";
    let p = compile(template).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_initializer_previous_local_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = x + 2; let z = q + @work(x, @max(q, 3)); return z } fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_prior_local_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(13));
}

#[test]
fn typed_runtime_return_after_lets_captures_locals_and_initializers() {
    let src = "const C = 2; @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = x + C; let z = @work(x, q); return q + @work(x, z) + @work(x, @max(q, z)) } const C = 90; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_runtime_return_after_lets_keeps_ambiguous_cases_eager() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in ["let x = 1; return @work(x, 2)", "let q = 1; return @work(1, q)", "let q = 1; return @work(@select(true, 1, x), q)", "let q = 1; return @work(x, @get())"] {
        let src = format!("@fn get() => q\n{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{body}");
    }
}

#[test]
fn typed_runtime_return_after_lets_preserves_errors() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = 2; return @work(x, q + true) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn typed_runtime_proof_distinguishes_short_circuit_from_select_folding() {
    let defs = "@fn work(b: bool) -> bool { return b }\nfn first(b: bool) -> bool { return @work(b) } ";
    for (expr, expect_lazy, expect_specialization) in [("false and x", true, false), ("true or x", true, false), ("@select(true, false, x)", false, true), ("@select(false, x, true)", false, true)] {
        let src = format!("{defs}fn f(x: bool) -> bool {{ return @work({expr}) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert_eq!(!p.funcs.iter().any(|f| f.name == "f"), expect_lazy, "{expr}");
        let query = format!("{defs}fn f(x: bool) -> bool {{ return @work({expr}) }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__work_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
        let lazy = compile(&query).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&query, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{expr}");
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(expect_specialization), "{expr}");
    }
}

#[test]
fn typed_runtime_return_after_lets_obeys_bounded_prefix_and_syntax() {
    let prefix = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    let build = |n: usize| format!("{prefix}fn f(x: int) -> int {{ {} return @work(x) }} fn main() -> int {{ return 0 }}", (0..n).map(|i| format!("let q{i} = {i}; ")).collect::<String>());
    assert!(!compile(&build(32)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(33)).unwrap().funcs.iter().any(|f| f.name == "f"));
    let malformed = format!("{prefix}fn f(x: int) -> int {{ let q = 1; return @work(x) + }} fn main() -> int {{ return 0 }}");
    assert!(compile(&malformed).is_err());
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_runtime_return_after_lets_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } fn f(x: int) -> int { let q = x + 2; let z = @work(x, q); return q + @work(x, z) } fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_return_prior_lets_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(16));
}

#[test]
fn typed_runtime_first_if_condition_is_lazy_and_matches_eager() {
    let src = "const C = 2; @fn work(x: int, y: int) -> bool { return x > y }\nfn first(x: int, y: int) -> bool { return @work(x, y) } fn f(x: int) -> int { if @work(x, C) { return 7 } else { return 3 } } const C = 90; fn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    for (n, expected) in [(1, 3), (4, 7)] {
        let args = [golda::reference_eval::Value::Int(n)];
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager));
        assert_eq!(run(&lazy), golda::reference_eval::Value::Int(expected));
    }
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_runtime_first_if_condition_preserves_errors_and_fallback() {
    let defs = "@fn work(x: int) -> bool { return x > 0 }\nfn first(x: int) -> bool { return @work(x) } fn f(x: int) -> int { if @work(x + true) { return 1 } return 0 } ";
    assert!(!compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(1) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let defs = "@fn work(x: int) -> bool { return x > 0 }\nfn first(x: int) -> bool { return @work(x) } ";
    for body in ["if @work(1) { return 1 } return 0", "if @work(@select(true, 1, x)) { return 1 } return 0", "if @work(x) and flag { return 1 } return 0", "if x == 1 { if @work(x) { return 1 } } return 0"] {
        let src = format!("const flag = true; {defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{body}");
    }
}

#[test]
fn typed_call_after_equality_refinement_stays_eager_and_specializes() {
    let defs = "@fn work(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @work(x) } ";
    for body in ["if x == 1 { return @work(x) } return 0", "if x != 1 { return 0 } return @work(x)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__work_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        assert!(lazy.funcs.iter().any(|f| f.name == "f"), "{body}");
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{body}");
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true), "{body}");
    }
}

#[test]
fn typed_first_if_condition_keeps_helper_order_and_binding_context() {
    let src = "@fn work(x: int, b: bool) -> bool { return b }\nfn first(x: int, b: bool) -> bool { return @work(x, b) } fn f(x: int, s: str) -> int { if @work(x, @regex_match(\"a+\", s)) { return 1 } return 0 } macro str_len(s) => 0\nfn inspect() -> bool { return @has_fn(\"__rx_1_match\") } fn main() -> int { if inspect() { return f(3, \"a\") } return 9 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_first_if_condition_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "@fn work(x: int) -> bool { return x > 2 }\nfn first(x: int) -> bool { return @work(x) } fn f(x: int) -> int { if @work(x) { return 7 } return 3 } fn main() -> int { return f(4) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_first_if_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(7));
}

#[test]
fn typed_runtime_first_while_condition_is_lazy() {
    let src = "@fn work(x: int) -> bool { return x > 2 }\nfn first(x: int) -> bool { return @work(x) } fn f(x: int) -> int { while @work(x) { return 7 } return 3 } fn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    for n in [1, 4] {
        let args = [golda::reference_eval::Value::Int(n)];
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager));
    }
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_initial_conditions_keep_bounds_and_syntax_checks() {
    let defs = "@fn work(x: int) -> bool { return x > 0 }\nfn first(x: int) -> bool { return @work(x) } ";
    for keyword in ["if", "while"] {
        let build = |n| format!("{defs}fn f(x: int) -> int {{ {keyword} {} {{ return 1 }} return 0 }} fn main() -> int {{ return 0 }}", vec!["@work(x)"; n].join(" or "));
        assert!(!compile(&build(16)).unwrap().funcs.iter().any(|f| f.name == "f"), "{keyword}");
        assert!(compile(&build(17)).unwrap().funcs.iter().any(|f| f.name == "f"), "{keyword}");
        let broken = format!("{defs}fn f(x: int) -> int {{ {keyword} @work(x) and {{ return 1 }} return 0 }} fn main() -> int {{ return 0 }}");
        assert!(compile(&broken).is_err(), "{keyword}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_first_while_condition_executes_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "@fn work(x: int) -> bool { return x > 2 }\nfn first(x: int) -> bool { return @work(x) } fn f(x: int) -> int { while @work(x) { return 7 } return 3 } fn main() -> int { return f(4) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_first_while_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(7));
}

#[test]
fn typed_runtime_first_for_bounds_are_lazy_and_keep_induction_scope() {
    let src = "const C = 1; @fn work(x: int) -> int { return x + C }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { for x in @work(x)..=@work(x + 2) { return x } return 0 } const C = 90; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn typed_runtime_first_for_bounds_errors_and_eager_fallback() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    let bad = format!("{defs}fn f(x: int) -> int {{ for i in @work(x + true)..4 {{ return i }} return 0 }} ");
    assert!(!compile(&format!("{bad}fn main() -> int {{ return 0 }}")).unwrap().funcs.iter().any(|f| f.name == "f"));
    let used = format!("{bad}fn main() -> int {{ return f(1) }}");
    let lazy = compile(&used).unwrap_err();
    let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    for bounds in ["@work(1)..4", "@work(x)..@work(1)", "0..@work(@select(true, 1, x))", "@work(x)..x"] {
        let src = format!("{defs}fn f(x: int) -> int {{ for i in {bounds} {{ return i }} return 0 }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{bounds}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{bounds}");
    }
    let malformed = format!("{defs}fn f(x: int) -> int {{ for i in @work(x).. {{ return i }} return 0 }} fn main() -> int {{ return 0 }}");
    assert!(compile(&malformed).is_err());
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_runtime_first_for_bounds_execute_natively() {
    use std::os::unix::fs::PermissionsExt;
    let src = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { for x in @work(x)..=@work(x + 2) { return x } return 0 } fn main() -> int { return f(3) }";
    let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
    let path = std::env::temp_dir().join(format!("golda_lazy_typed_first_for_{}", std::process::id()));
    std::fs::write(&path, artifact.bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let status = std::process::Command::new(&path).status().unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(status.code(), Some(4));
}

#[test]
fn typed_initial_for_bound_argument_effect_order_matches_eager_sir() {
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { for i in @work(effect(x))..@work(effect(x + 2)) { return i } return 0 } fn main() -> int { return f(3) }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn typed_initial_for_bound_argument_effect_order_executes_at_all_tiers() {
    use std::os::unix::fs::PermissionsExt;
    let src = "fn effect(x: int) -> int { println(x); return x } @fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn f(x: int) -> int { for i in @work(effect(x))..@work(effect(x + 2)) { return i } return 0 } fn main() -> int { return f(3) }";
    for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
        let artifact = golda::compile_source_with_options(src, TargetOs::LinuxX86_64, Default::default(), tier, None).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_for_effects_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let out = std::process::Command::new(&path).output().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(out.status.code(), Some(4), "{tier:?}");
        assert_eq!(out.stdout, b"3\n5\n", "{tier:?}");
    }
}

#[test]
fn typed_control_headers_after_lets_capture_local_values() {
    let defs = "const C = 2; @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in [
        "let q = x + C; let z = @work(x, q); if @work(x, z) > 10 { return z } return q",
        "let q = x + C; let z = @work(x, q); while @work(x, z) < 0 { return z } return q",
        "let q = x + C; let z = @work(x, q); for i in @work(x, q)..@work(x, z) { return i } return 0",
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 90; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None)
                    .unwrap_or_else(|e| panic!("{body} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn typed_control_headers_after_lets_reject_hidden_or_comptime_inputs() {
    let defs = "const C = 2; @fn get() => q\n@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in [
        "let x = 1; if @work(x, 1) > 0 { return 1 } return 0",
        "let C = 1; if @work(x, C) > 0 { return 1 } return 0",
        "let q = 1; if @work(x, @get()) > 0 { return 1 } return 0",
        "let q = 1; if @work(1, q) > 0 { return 1 } return 0",
        "let q = 1; while @work(1, q) > 0 { return 1 } return 0",
        "let q = 1; for i in @work(1, q)..4 { return i } return 0",
        "let q = 1; if x != 1 { return 0 } if @work(x, q) > 0 { return 1 } return 0",
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{body}");
    }
}

#[test]
fn typed_control_headers_after_lets_keep_diagnostic_spans_and_syntax() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in [
        "let q = 1; if @work(x, q + true) > 0 { return 1 } return 0",
        "let q = 1; while @work(x, q + true) > 0 { return 1 } return 0",
        "let q = 1; for i in @work(x, q + true)..3 { return i } return 0",
    ] {
        let defs = format!("{defs}fn f(x: int) -> int {{ {body} }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let src = format!("{defs}fn main() -> int {{ return f(3) }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
    let malformed = format!("{defs}fn f(x: int) -> int {{ let q = 1; if @work(x, q) + {{ return 1 }} return 0 }} fn main() -> int {{ return 0 }}");
    assert!(compile(&malformed).is_err());
}

#[test]
fn typed_control_header_after_let_keeps_generated_helper_context() {
    let src = "@fn work(x: int, b: bool) -> bool { return b }\nfn first(x: int, b: bool) -> bool { return @work(x, b) } fn f(x: int, s: str) -> int { let q = @perfect_hash(s, \"a\"); if @work(x, @has_fn(\"__golda_mega_ph_1\")) { return q + 3 } return 9 } fn inspect() -> bool { return @has_fn(\"__golda_mega_ph_1\") } fn main() -> int { if inspect() { return f(3, \"a\") } return 10 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        use std::os::unix::fs::PermissionsExt;
        let artifact = golda::compile_source(src, TargetOs::LinuxX86_64).unwrap();
        let path = std::env::temp_dir().join(format!("golda_lazy_typed_control_prior_helper_{}", std::process::id()));
        std::fs::write(&path, artifact.bytes).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let status = std::process::Command::new(&path).status().unwrap();
        std::fs::remove_file(path).unwrap();
        assert_eq!(status.code(), Some(3));
    }
}

#[test]
fn typed_control_header_after_lets_obeys_preflight_limits() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    let build = |n: usize| format!("{defs}fn f(x: int) -> int {{ {} if @work(x, q0) > 0 {{ return 1 }} return 0 }} fn main() -> int {{ return 0 }}", (0..n).map(|i| format!("let q{i} = {i}; ")).collect::<String>());
    assert!(!compile(&build(32)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(33)).unwrap().funcs.iter().any(|f| f.name == "f"));
    let typed = |n: usize| format!("{defs}fn f(x: int) -> int {{ {} if @work(x, 1) > 0 {{ return 1 }} return 0 }} fn main() -> int {{ return 0 }}", (0..n).map(|i| format!("let q{i} = @work(x, {i}); ")).collect::<String>());
    assert!(!compile(&typed(15)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&typed(16)).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn typed_first_expression_statement_after_lets_is_lazy() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in ["@work(x, 2); return 7", "let q = x + 1; @work(x, q); return q", "let q = x + 1; @work(x, q) + 1; if x > 0 { return q } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body_sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body_sir(&lazy), body_sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn typed_first_expression_statement_preserves_fallback_and_errors() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in ["let x = 1; @work(x, 2); return 0", "let q = 1; @work(1, q); return 0", "if x == 1 { return 0 } @work(x, 2); return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap().funcs.iter().any(|f| f.name == "f"), "{body}");
    }
    let src = format!("{defs}fn f(x: int) -> int {{ let q = 1; @work(x, q + true); return 0 }} fn main() -> int {{ return f(3) }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn typed_consecutive_statements_after_lets_are_lazy_and_match_eager() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in ["@work(x, 1); @work(x, 2); return 7", "let q = x + 1; @work(x, q); @work(x, q + 1) + 1; return q", "let q = @work(x, 1); @work(x, q); @work(x, q + 1); return q"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body_sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body_sir(&lazy), body_sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn typed_consecutive_statements_stop_at_mutation_refinement_and_limits() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in ["let mut q = 1; @work(x, q); q = 2; @work(x, q); return q", "@work(x, 1); if x == 1 { @work(x, 2); return 1 } return 0", "let x = 1; @work(x, 2); @work(x, 3); return 0", "@work(x, 1); @work(1, 2); return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "f"), "{body}");
    }
    let build = |n| format!("{defs}fn f(x: int) -> int {{ {} return 0 }} fn main() -> int {{ return 0 }}", "@work(x, 1); ".repeat(n));
    assert!(!compile(&build(16)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(17)).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn typed_final_return_after_consecutive_statements_is_lazy() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    let body = "let q = x + 1; @work(x, q); @work(x, q + 1); return @work(x, q + 2)";
    let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body_sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body_sir(&lazy), body_sir(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    let err_src = src.replace("q + 2)", "q + true)");
    let lazy_err = compile(&err_src).unwrap_err();
    let eager_err = SinglePassCompiler::new(&err_src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy_err.code, lazy_err.span.start, lazy_err.span.end), (eager_err.code, eager_err.span.start, eager_err.span.end));
}

#[test]
fn typed_control_headers_after_typed_statements_are_lazy() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in [
        "let q = x + 1; @work(x, q); @work(x, q + 1); if @work(x, q) > 4 { return q } return 0",
        "let q = x + 1; @work(x, q); while @work(x, q) > 4 { return q } return 0",
        "let q = x + 1; @work(x, q); for i in @work(x, q)..@work(x, q + 1) { return i } return 0",
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn typed_control_after_statements_stops_at_unsafe_paths_and_keeps_errors() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in [
        "let mut q = 1; @work(x, q); q = 2; if @work(x, q) > 0 { return 1 } return 0",
        "@work(x, 1); if x == 1 { if @work(x, 2) > 0 { return 1 } } return 0",
        "@work(x, 1); if x == 1 { return 0 } if @work(x, 2) > 0 { return 1 } return 0",
        "@work(x, 1); if @work(1, 2) > 0 { return 1 } return 0",
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "f"), "{body}");
    }
    for body in ["@work(x, 1); if @work(x, true + 1) > 0 { return 1 } return 0", "@work(x, 1); for i in 0..@work(x, true + 1) { return i } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(3) }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
}

#[test]
fn typed_newline_statements_keep_boundaries_and_match_eager() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in [
        "let q = x + 1; @work(x, q)\n@work(x, q + 1)\nreturn @work(x, q + 2)",
        "let q = x + 1; @work(x, q) // a comment\n@work(x, q + 1)\nif @work(x, q) > 0 { return q } return 0",
        "let q = x + 1; @work(\nx, q)\nfor i in @work(x, q)..@work(x, q + 1) { return i } return 0",
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn typed_sequence_control_obeys_total_mask_limit_and_newline_fallback() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    let build = |n: usize, tail: &str| format!("{defs}fn f(x: int) -> int {{ {} {tail} }} fn main() -> int {{ return 0 }}", "@work(x, 1)\n".repeat(n));
    assert!(!compile(&build(15, "if @work(x, 1) > 0 { return 1 } return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(16, "if @work(x, 1) > 0 { return 1 } return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(!compile(&build(14, "for i in @work(x, 1)..@work(x, 2) { return i } return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(15, "for i in @work(x, 1)..@work(x, 2) { return i } return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn typed_interleaved_lets_statements_and_tails_match_eager() {
    let defs = "const C = 2; @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in [
        "@work(x, C); let q = x + C; @work(x, q); let z = @work(x, q); return @work(x, z)",
        "let q = @work(x, 1)\n@work(x, q)\nlet z = @work(x, q + 1) // trailing comment\n@work(x, z)\nif @work(x, z) > 0 { return z } return 0",
        "@work(x, 1); let q = x + 1; @work(x, q); let z = @work(x, q); while @work(x, z) > 0 { return z } return 0",
        "@work(x, 1); let q = x + 1; @work(x, q); let z = @work(x, q); for i in @work(x, q)..@work(x, z) { return i } return 0",
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 99; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn typed_interleaved_prefix_respects_scope_and_fallback() {
    let defs = "const C = 2; @fn hidden() => q\n@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in [
        "@work(x, 1); let x = 1; @work(x, 2); return 0",
        "@work(x, 1); let C = 1; return @work(x, C)",
        "@work(x, 1); let q = 1; @work(x, @hidden()); return 0",
        "@work(x, 1); let mut q = 1; q = 2; return @work(x, q)",
        "@work(x, 1); let q = 1; if x == 1 { return @work(x, q) } return 0",
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "f"), "{body}");
    }
    let bad = format!("{defs}fn f(x: int) -> int {{ @work(x, q); let q = 1; return q }} fn main() -> int {{ return 0 }}");
    assert!(compile(&bad).is_err());
}

#[test]
fn typed_interleaved_prefix_diagnostics_match_eager() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    for body in ["@work(x, 1); let q = @work(x, true + 1); return q", "@work(x, 1); let q = 1; @work(x, q + true); return q", "@work(x, 1); let q = 1; if @work(x, q + true) > 0 { return q } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
}

#[test]
fn typed_interleaved_prior_helper_is_visible_in_declaration_order() {
    let src = "@fn work(x: int, b: bool) -> bool { return b }\nfn first(x: int, b: bool) -> bool { return @work(x, b) } fn f(x: int, s: str) -> int { @work(x, true); let q = @perfect_hash(s, \"a\"); @work(x, @has_fn(\"__golda_mega_ph_1\")); if @work(x, @has_fn(\"__golda_mega_ph_1\")) { return q + 3 } return 9 } fn inspect() -> bool { return @has_fn(\"__golda_mega_ph_1\") } fn main() -> int { if inspect() { return f(3, \"a\") } return 10 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_interleaved_prefix_work_limits_fail_closed() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } ";
    let build = |lets: usize, calls: usize| {
        let mut prefix = String::new();
        for i in 0..lets.max(calls) {
            if i < calls { prefix.push_str("@work(x, 1); "); }
            if i < lets { prefix.push_str(&format!("let q{i} = {i}; ")); }
        }
        format!("{defs}fn f(x: int) -> int {{ {prefix} if @work(x, 1) > 0 {{ return 1 }} return 0 }} fn main() -> int {{ return 0 }}")
    };
    assert!(!compile(&build(32, 15)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(33, 15)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(32, 16)).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn statement_template_bare_nested_blocks_are_lazy_and_match_eager() {
    let src = "const C = 3; @fn add(dst, value) { { let local = value + C; { dst += local } } }\n@fn outer(dst, value) { { @add(dst, value); } }\nfn f(v: int) -> int { let local = 100; let mut n = 1; @outer(n, v); return n + local } const C = 50; fn main() -> int { return f(4) }";
    let unused = compile(&src.replace("return f(4)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(4)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(108));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn statement_template_bare_blocks_keep_scope_errors_and_diagnostics() {
    for body in ["{ { let t = x + true; dst = t } }", "{ if x > 0 { let t = x + true; dst = t } }"] {
        let defs = format!("@fn apply(dst, x) {{ {body} }}\nfn f(x: int) -> int {{ let mut n = 0; @apply(n, x); return n }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let src = format!("{defs}fn main() -> int {{ return f(1) }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
    let src = "@fn apply(dst) { { let t = 1 } dst = t }\nfn f() -> int { let mut n = 0; @apply(n); return n } fn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn statement_template_local_consts_are_lazy_without_collisions() {
    let src = "const C = 3; @fn inner(dst) { { const local: int = C + 1; dst += local } }\n@fn outer(dst) { { @inner(dst); const more = 2; dst += more } }\nfn f(x: int) -> int { let mut n = x; @outer(n); return n } const C = 100; fn main() -> int { return f(1) }";
    let unused = compile(&src.replace("return f(1)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(1)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(7));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn statement_template_local_const_fallback_and_errors_match_eager() {
    let src = "const C = 4; @fn apply(dst) { const C = 2; dst += C }\nfn f(x: int) -> int { let mut n = x; @apply(n); return n } fn main() -> int { return 0 }";
    assert!(compile(src).unwrap().funcs.iter().any(|f| f.name == "f"));
    for init in ["x", "true + 1", "@comptime_hex(\"zz\")"] {
        let defs = format!("@fn apply(dst, x) {{ {{ const temp = {init}; dst += temp }} }}\nfn f(x: int) -> int {{ let mut n = 0; @apply(n, x); return n }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{init}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{init}");
        let src = format!("{defs}fn main() -> int {{ return f(1) }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{init}");
    }
}

#[test]
fn statement_template_single_typed_call_is_lazy_and_matches_eager() {
    let defs = "const C = 2; @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn wrap(v) { @work(v, C) }\n@fn wrap2(v, z) { @work(v, z) }\n";
    for body in ["@wrap(x); return 3", "let q = x + 1; @wrap2(x, q); return @work(x, q)", "@wrap(x)\nlet q = x + C\n@wrap2(x, q)\nif @work(x, q) > 0 { return q } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 90; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn statement_template_typed_wrapper_rejects_unsafe_or_ambiguous_cases() {
    let defs = "const C = 2; @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn wrap(v) { @work(v, C) }\n@fn complex(v) { @work(v, 1); @work(v, 2) }\n";
    for body in ["@wrap(1); return 0", "let x = 1; @wrap(x); return 0", "let C = 1; @wrap(x); return 0", "if x == 1 { @wrap(x); return 0 } return 0", "@wrap(@select(true, 1, x)); return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "f"), "{body}");
    }
}

#[test]
fn statement_template_typed_wrapper_preserves_error_provenance() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn wrap(v) { @work(v, true + 1) }\n";
    let src = format!("{defs}fn f(x: int) -> int {{ @wrap(x); return 0 }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn statement_template_typed_wrapper_keeps_hygiene_and_helper_order() {
    let src = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn wrap(v) { @work(v, 1) }\nfn f(x: int, s: str) -> int { @wrap(x); let q = @perfect_hash(s, \"a\"); return q } fn inspect() -> bool { return @has_fn(\"__golda_mega_ph_2\") } fn main() -> int { if inspect() { return f(3, \"a\") + 3 } return 10 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_statement_wrapper_expression_arguments_match_textual_substitution() {
    let defs = "const C = 2; fn twice(n: int) -> int { return n * 2 } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn wrap(v) { @work(v * 3, C) }\n@fn discard(v, ignored) { @work(v, C) }\n";
    for body in ["@wrap(x + 1); return 7", "@wrap(twice(x + 1)); return 7", "let q = x + 1; @wrap(x + q); return q", "@discard(x, twice(x)); return 7"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 99; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn nested_statement_wrappers_with_typed_call_are_lazy_and_keep_substitution() {
    let defs = "const C = 2; @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn inner(v) { @work(v * 2, C) }\n@fn middle(v) { @inner(v + 1) }\n@fn outer(v) { @middle(v * 3) }\n";
    for body in ["@outer(x); return 1", "let q = x + 1; @outer(x + q); return q", "@outer(x + 1)\nlet q = x + C\nif @work(x, q) > 0 { return q } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 90; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn nested_typed_wrappers_reject_comptime_and_unbounded_expansion() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn inner(v) { @work(v, 1) }\n@fn outer(v) { @inner(v) }\n";
    for body in ["@outer(1); return 0", "let x = 1; @outer(x); return 0", "if x == 1 { @outer(x); return 0 } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap().funcs.iter().any(|f| f.name == "f"), "{body}");
    }
    let recursive = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } @fn looped(x) { @looped(x) }\nfn f(x: int) -> int { @looped(x); return 0 } fn main() -> int { return 0 }";
    let err = compile(recursive).unwrap_err();
    assert_eq!(err.code, "E0801");
}

#[test]
fn nested_typed_wrapper_keeps_hygiene_order_and_unused_arguments() {
    let src = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn inner(v, ignored) { @work(v, 1) }\n@fn outer(v, ignored) { @inner(v, ignored) }\nfn f(x: int, s: str) -> int { @outer(x, @compile_error(\"unused\")); let q = @perfect_hash(s, \"a\"); return q } fn inspect() -> bool { return @has_fn(\"__golda_mega_ph_3\") } fn main() -> int { if inspect() { return f(3, \"a\") + 3 } return 10 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn nested_typed_wrapper_respects_real_expansion_depth() {
    let build = |n: usize| {
        let mut defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ".to_string();
        defs.push_str("@fn wrap0(v) { @work(v) }\n");
        for i in 1..n { defs.push_str(&format!("@fn wrap{i}(v) {{ @wrap{}(v) }}\n", i - 1)); }
        format!("{defs}fn f(x: int) -> int {{ @wrap{}(x); return 0 }} fn main() -> int {{ return 0 }}", n - 1)
    };
    let p = compile(&build(15)).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!p.funcs.iter().any(|f| f.name == "f"));
    let error = compile(&build(16)).unwrap_err();
    assert_eq!(error.code, "E0801");
}

#[test]
fn statement_template_typed_sequences_and_nested_wrappers_match_eager() {
    let defs = "const C = 3; @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn part(v, n) { @work(v, n); @work(v + 1, C) }\n@fn full(v, n) { @work(v, C); @part(v + 1, n); @part(v, n + 1) }\n";
    for body in ["@part(x, 2); return 7", "let q = x + C; @full(x, q); return q", "@full(x, C)\nlet q = @work(x, 1)\nif @work(x, q) > 0 { return q } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 99; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn statement_template_typed_sequences_stop_at_effectful_or_unsafe_constructs() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn all(v) { @work(v, 1); @work(1, 2) }\n@fn assign(v) { @work(v, 1); v = 2; @work(v, 3) }\n@fn branch(v) { @work(v, 1); if v == 1 { @work(v, 2) } }\n";
    for body in ["@all(x); return 0", "let mut q = x; @assign(q); return 0", "@branch(x); return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "f"), "{body}");
    }
}

#[test]
fn statement_template_typed_sequences_preserve_diagnostic_order() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn bad(v) { @work(v, 1); @work(v, true + 1); @work(v, false + 2) }\n";
    let src = format!("{defs}fn f(x: int) -> int {{ @bad(x); return 0 }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn statement_template_typed_sequences_obey_shared_work_limit() {
    let build = |n: usize| {
        let body = "@work(v, 1); ".repeat(n);
        format!("@fn work(x: int, y: int) -> int {{ return x + y }}\nfn first(x: int, y: int) -> int {{ return @work(x, y) }} @fn many(v) {{ {body} }}\nfn f(x: int) -> int {{ @many(x); return 0 }} fn main() -> int {{ return 0 }}")
    };
    assert!(!compile(&build(128)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(129)).unwrap().funcs.iter().any(|f| f.name == "f"));
    let nested = |n: usize| {
        let body = "@part(v); ".repeat(n);
        format!("@fn work(x: int, y: int) -> int {{ return x + y }}\nfn first(x: int, y: int) -> int {{ return @work(x, y) }} @fn part(v) {{ @work(v, 1); @work(v, 2) }}\n@fn many(v) {{ {body} }}\nfn f(x: int) -> int {{ @many(x); return 0 }} fn main() -> int {{ return 0 }}")
    };
    assert!(!compile(&nested(42)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&nested(43)).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn statement_template_typed_sequence_preserves_generated_helper_order() {
    let src = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn part(v) { @work(v, 1); @work(v, 2) }\n@fn all(v) { @work(v, 3); @part(v); @part(v) }\nfn f(x: int, s: str) -> int { @all(x); let q = @perfect_hash(s, \"a\"); return q } fn inspect() -> bool { return @has_fn(\"__golda_mega_ph_4\") } fn main() -> int { if inspect() { return f(3, \"a\") + 3 } return 10 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_statement_template_nested_blocks_and_direct_calls_match_eager() {
    let defs = "const C = 2; fn helper(v: int) -> int { return v + C } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn part(v) { { helper(v); @work(v, C); { helper(v + 1); @work(v, C + 1) } } }\n@fn full(v) { { helper(v + 2); @part(v); } @work(v, C) }\n";
    for body in ["@part(x); return 7", "let q = x + 1; @full(x + q); return q", "@full(x)\nlet q = x + C\nif @work(x, q) > 0 { return q } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 99; macro helper(v) => v + 100\nfn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn typed_template_blocks_stop_at_mutation_shadow_and_unknown_calls() {
    let defs = "fn helper(v: int) -> int { return v + 1 } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn local(v) { { let q = 1; @work(v, q) } }\n@fn assign(v) { { @work(v, 1); v = 2 } }\n@fn branch(v) { { if v == 1 { @work(v, 1) } } }\n@fn unknown(v) { { missing(v); @work(v, 1) } }\n";
    for body in ["@local(x); return 0", "let mut q = x; @assign(q); return 0", "@branch(x); return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title)).funcs.iter().any(|f| f.name == "f"), "{body}");
    }
    let unknown = format!("{defs}fn f(x: int) -> int {{ @unknown(x); return 0 }} fn main() -> int {{ return 0 }}");
    let lazy = compile(&unknown).unwrap_err();
    let eager = SinglePassCompiler::new(&unknown, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn typed_template_direct_call_diagnostics_preserve_order() {
    let defs = "fn helper(v: int) -> int { return v + 1 } @fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn bad(v) { { helper(true); @work(v, true + 1) } }\n";
    let src = format!("{defs}fn f(x: int) -> int {{ @bad(x); return 0 }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn typed_template_supports_builtin_statements_and_generated_helper_order() {
    let src = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn outer(v, s) { { @comptime_assert(true); @perfect_hash(s, \"a\"); @work(v, 1); @black_box(v) } }\nfn f(x: int, s: str) -> int { @outer(x, s); return x } fn inspect() -> bool { return @has_fn(\"__golda_mega_ph_2\") } fn main() -> int { if inspect() { return f(3, \"a\") } return 10 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn typed_template_builtin_statement_errors_are_delayed_in_order() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int, y: int) -> int { return @work(x, y) } @fn bad(v) { @comptime_assert(false, \"first\"); @work(v, true + 1) }\n";
    let src = format!("{defs}fn f(x: int) -> int {{ @bad(x); return 0 }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn previously_generated_v10_scalar_helpers_are_lazy_and_match_eager() {
    for (name, expr, returns_bool) in [
        ("ascii_class", "@ascii_class(x)", false), ("utf8_seq_len", "@utf8_seq_len(x)", false),
        ("bitset_set", "@bitset_set(x, 2)", false), ("bitset_clear", "@bitset_clear(x, 2)", false),
        ("bitset_has", "@bitset_has(x, 2)", true), ("bitset_next", "@bitset_next(x)", false),
        ("align_up", "@align_up(x, 4)", false), ("align_down", "@align_down(x, 4)", false),
        ("is_power_of_two", "@is_power_of_two(x)", true), ("zigzag_encode", "@zigzag_encode(x)", false),
        ("zigzag_decode", "@zigzag_decode(x)", false), ("uleb128_len", "@uleb128_len(x)", false),
        ("x86_rex", "@x86_rex(x, 0, 1, 0)", false), ("x86_modrm", "@x86_modrm(x, 1, 2)", false),
        ("x86_sib", "@x86_sib(x, 1, 2)", false), ("x86_rel32", "@x86_rel32(x, 2)", false),
        ("arm64_add_imm", "@arm64_add_imm(x, 1, 2, 3)", false), ("rv64_itype", "@rv64_itype(x, 1, 2, 3, 4)", false),
        ("pack_u16_le", "@pack_u16_le(x, 2)", false), ("pack_u32_le", "@pack_u32_le(x, 1, 2, 3)", false),
        ("pack_u64_le", "@pack_u64_le(x, 2)", false), ("hash_combine", "@hash_combine(x, 2)", false),
    ] {
        let ty = if returns_bool { "bool" } else { "int" };
        let main = if returns_bool { "if f(3) { return 1 } return 0" } else { "return f(3)" };
        let defs = format!("fn seed(x: int) -> {ty} {{ return {expr} }} fn f(x: int) -> {ty} {{ return {expr} }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        assert!(unused.funcs.iter().any(|f| f.name == format!("__golda_mega_{name}")), "{name}");
        let src = format!("{defs}fn main() -> int {{ {main} }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{name}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{name} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn v10_scalar_helper_first_use_stays_eager_and_visible_to_has_fn() {
    for (name, expr, ret) in [
        ("ascii_class", "@ascii_class(x)", "int"), ("utf8_seq_len", "@utf8_seq_len(x)", "int"),
        ("bitset_set", "@bitset_set(x, 2)", "int"), ("bitset_clear", "@bitset_clear(x, 2)", "int"),
        ("bitset_has", "@bitset_has(x, 2)", "bool"), ("bitset_next", "@bitset_next(x)", "int"),
        ("align_up", "@align_up(x, 4)", "int"), ("align_down", "@align_down(x, 4)", "int"),
        ("is_power_of_two", "@is_power_of_two(x)", "bool"), ("zigzag_encode", "@zigzag_encode(x)", "int"),
        ("zigzag_decode", "@zigzag_decode(x)", "int"), ("uleb128_len", "@uleb128_len(x)", "int"),
        ("x86_rex", "@x86_rex(x, 0, 1, 0)", "int"), ("x86_modrm", "@x86_modrm(x, 1, 2)", "int"),
        ("x86_sib", "@x86_sib(x, 1, 2)", "int"), ("x86_rel32", "@x86_rel32(x, 2)", "int"),
        ("arm64_add_imm", "@arm64_add_imm(x, 1, 2, 3)", "int"), ("rv64_itype", "@rv64_itype(x, 1, 2, 3, 4)", "int"),
        ("pack_u16_le", "@pack_u16_le(x, 2)", "int"), ("pack_u32_le", "@pack_u32_le(x, 1, 2, 3)", "int"),
        ("pack_u64_le", "@pack_u64_le(x, 2)", "int"), ("hash_combine", "@hash_combine(x, 2)", "int"),
    ] {
        let src = format!("fn f(x: int) -> {ret} {{ return {expr} }} fn inspect() -> bool {{ return @has_fn(\"__golda_mega_{name}\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{name}");
        let result = golda::reference_eval::evaluate(&p, "inspect", &[], &mut 1000).unwrap();
        assert_eq!(result, golda::reference_eval::Value::Bool(true), "{name}");
    }
}

#[test]
fn prior_v10_helper_errors_and_arity_preserve_eager_semantics() {
    let defs = "fn seed(x: int) -> int { return @align_up(x, 4) } ";
    for expr in ["@align_up(7, 3)", "@align_up(x, true)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{expr}");
    }
    let malformed = format!("{defs}fn f(x: int) -> int {{ return @align_up(x) }} fn main() -> int {{ return 0 }}");
    assert!(compile(&malformed).is_err());
}

#[test]
fn prior_v10_helper_works_inside_type_queries_and_templates() {
    let src = "fn seed(x: int) -> int { return @bitset_set(x, 2) } @fn calculate(v) => @bitset_set(v, 2)\n@fn apply(dst, v) { dst = @calculate(v); }\nfn f(x: int) -> int { let mut q = 0; @apply(q, x); return q + @size_of((@calculate(x))) } fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(15));
}

#[test]
fn prior_v10_helper_collision_resolves_same_function_as_eager() {
    let src = "fn __golda_mega_utf8_seq_len(x: int) -> int { return x + 77 } fn seed(x: int) -> int { return @utf8_seq_len(x) } fn f(x: int) -> int { return @utf8_seq_len(x) } macro __golda_mega_utf8_seq_len(x) => 0\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(80));
}

#[test]
fn prior_v10_helper_type_position_template_ambiguity_stays_eager() {
    let src = "fn seed(x: int) -> int { return @bitset_set(x, 2) } @fn calculate(v) => @bitset_set(v, 2)\nfn f(x: int) -> int { return @size_of(@calculate(x)) } fn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn typed_calls_nested_in_existing_v10_helpers_match_eager_for_all_helpers() {
    for (name, seed, expr, returns_bool) in [
        ("ascii_class", "@ascii_class(x)", "@ascii_class(@work(x))", false),
        ("utf8_seq_len", "@utf8_seq_len(x)", "@utf8_seq_len(@work(x))", false),
        ("bitset_set", "@bitset_set(x, 2)", "@bitset_set(@work(x), 2)", false),
        ("bitset_clear", "@bitset_clear(x, 2)", "@bitset_clear(@work(x), 2)", false),
        ("bitset_has", "@bitset_has(x, 2)", "@bitset_has(@work(x), 2)", true),
        ("bitset_next", "@bitset_next(x)", "@bitset_next(@work(x))", false),
        ("align_up", "@align_up(x, 4)", "@align_up(@work(x), 4)", false),
        ("align_down", "@align_down(x, 4)", "@align_down(@work(x), 4)", false),
        ("is_power_of_two", "@is_power_of_two(x)", "@is_power_of_two(@work(x))", true),
        ("zigzag_encode", "@zigzag_encode(x)", "@zigzag_encode(@work(x))", false),
        ("zigzag_decode", "@zigzag_decode(x)", "@zigzag_decode(@work(x))", false),
        ("uleb128_len", "@uleb128_len(x)", "@uleb128_len(@work(x))", false),
        ("x86_rex", "@x86_rex(x, 0, 1, 0)", "@x86_rex(@work(x), 0, 1, 0)", false),
        ("x86_modrm", "@x86_modrm(x, 1, 2)", "@x86_modrm(@work(x), 1, 2)", false),
        ("x86_sib", "@x86_sib(x, 1, 2)", "@x86_sib(@work(x), 1, 2)", false),
        ("x86_rel32", "@x86_rel32(x, 2)", "@x86_rel32(@work(x), 2)", false),
        ("arm64_add_imm", "@arm64_add_imm(x, 1, 2, 3)", "@arm64_add_imm(@work(x), 1, 2, 3)", false),
        ("rv64_itype", "@rv64_itype(x, 1, 2, 3, 4)", "@rv64_itype(@work(x), 1, 2, 3, 4)", false),
        ("pack_u16_le", "@pack_u16_le(x, 2)", "@pack_u16_le(@work(x), 2)", false),
        ("pack_u32_le", "@pack_u32_le(x, 1, 2, 3)", "@pack_u32_le(@work(x), 1, 2, 3)", false),
        ("pack_u64_le", "@pack_u64_le(x, 2)", "@pack_u64_le(@work(x), 2)", false),
        ("hash_combine", "@hash_combine(x, 2)", "@hash_combine(@work(x), 2)", false),
    ] {
        let ty = if returns_bool { "bool" } else { "int" };
        let main = if returns_bool { "if f(3) { return 1 } return 0" } else { "return f(3)" };
        let defs = format!("@fn work(x: int) -> int {{ return x + 1 }}\nfn first(x: int) -> int {{ return @work(x) }} fn seed(x: int) -> {ty} {{ return {seed} }} fn f(x: int) -> {ty} {{ return {expr} }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        let src = format!("{defs}fn main() -> int {{ {main} }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{name}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{name} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn typed_calls_nested_in_v10_helper_keep_first_use_and_comptime_eager() {
    let base = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    for (name, expr) in [("utf8_seq_len", "@utf8_seq_len(@work(x))"), ("bitset_set", "@bitset_set(@work(x), 2)"), ("pack_u32_le", "@pack_u32_le(@work(x), 1, 2, 3)"), ("x86_rel32", "@x86_rel32(@work(x), 2)")] {
        let src = format!("{base}fn f(x: int) -> int {{ return {expr} }} fn inspect() -> bool {{ return @has_fn(\"__golda_mega_{name}\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{name}");
        assert_eq!(golda::reference_eval::evaluate(&p, "inspect", &[], &mut 1000).unwrap(), golda::reference_eval::Value::Bool(true), "{name}");
    }
    let defs = format!("{base}fn seed(x: int) -> int {{ return @utf8_seq_len(x) }} ");
    for body in ["return @utf8_seq_len(@work(1))", "let x = 1; return @utf8_seq_len(@work(x))", "if x == 1 { return @utf8_seq_len(@work(x)) } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap().funcs.iter().any(|f| f.name == "f"), "{body}");
    }
}

#[test]
fn typed_calls_nested_in_v10_helper_keep_diagnostics_and_template_bindings() {
    let defs = "const C = 2; fn effect(x: int) -> int { return x + C } @fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn seed(x: int) -> int { return @align_up(x, 4) } @fn wrap(v) { { effect(@work(v)); @align_up(@work(v), 4) } }\n";
    let src = format!("{defs}fn f(x: int) -> int {{ @wrap(x); return @align_up(@work(x), 4) }} const C = 90; macro effect(x) => x + 100\nfn main() -> int {{ return f(3) }}");
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(sir(&lazy), sir(&eager));
    let bad = format!("{defs}fn bad(x: int) -> int {{ return @align_up(@work(x), 3) }} fn main() -> int {{ return bad(3) }}");
    let unused = compile(&bad.replace("return bad(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "bad"));
    let lazy_err = compile(&bad).unwrap_err();
    let eager_err = SinglePassCompiler::new(&bad, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy_err.code, lazy_err.span.start, lazy_err.span.end), (eager_err.code, eager_err.span.start, eager_err.span.end));
}

#[test]
fn typed_wrapper_nested_helper_rejects_unproved_runtime_calls() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } fn seed(x: int) -> int { return @pack_u16_le(x, 2) } ";
    // The first statement establishes a valid typed call; the second must not
    // be accepted by the general expression fallback after typed proof fails.
    for stmt in ["@pack_u16_le(@work(1), 2)", "@pack_u16_le(@work(@select(true, 1, x)), 2)"] {
        let src = format!("{defs}@fn wrapper(v) {{ @work(v); {stmt} }}\nfn f(x: int) -> int {{ @wrapper(x); return 0 }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{stmt}: {} {}", e.code, e.title));
        assert!(lazy.funcs.iter().any(|f| f.name == "f"), "{stmt}");
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{stmt}");
    }
}

#[test]
fn typed_wrapper_nested_helper_first_specialization_stays_eager() {
    let src = "@fn work(x: int) -> int { return x + 1 }\nfn seed(x: int) -> int { return @pack_u16_le(x, 2) } @fn wrapper(v) { @pack_u16_le(@work(v), 2) }\nfn f(x: int) -> int { @wrapper(x); return 0 } fn inspect() -> bool { return @has_fn(\"__user_at_fn__work\") } fn main() -> int { if inspect() { return 1 } return 0 }";
    let lazy = compile(src).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn typed_wrapper_first_use_preserves_visibility_of_all_v10_helpers() {
    for (name, expr) in [
        ("ascii_class", "@ascii_class(@work(v))"),
        ("utf8_seq_len", "@utf8_seq_len(@work(v))"),
        ("bitset_set", "@bitset_set(@work(v), 2)"),
        ("bitset_clear", "@bitset_clear(@work(v), 2)"),
        ("bitset_has", "@bitset_has(@work(v), 2)"),
        ("bitset_next", "@bitset_next(@work(v))"),
        ("align_up", "@align_up(@work(v), 4)"),
        ("align_down", "@align_down(@work(v), 4)"),
        ("is_power_of_two", "@is_power_of_two(@work(v))"),
        ("zigzag_encode", "@zigzag_encode(@work(v))"),
        ("zigzag_decode", "@zigzag_decode(@work(v))"),
        ("uleb128_len", "@uleb128_len(@work(v))"),
        ("x86_rex", "@x86_rex(@work(v), 0, 1, 0)"),
        ("x86_modrm", "@x86_modrm(@work(v), 1, 2)"),
        ("x86_sib", "@x86_sib(@work(v), 1, 2)"),
        ("x86_rel32", "@x86_rel32(@work(v), 2)"),
        ("arm64_add_imm", "@arm64_add_imm(@work(v), 1, 2, 3)"),
        ("rv64_itype", "@rv64_itype(@work(v), 1, 2, 3, 4)"),
        ("pack_u16_le", "@pack_u16_le(@work(v), 2)"),
        ("pack_u32_le", "@pack_u32_le(@work(v), 1, 2, 3)"),
        ("pack_u64_le", "@pack_u64_le(@work(v), 2)"),
        ("hash_combine", "@hash_combine(@work(v), 2)"),
    ] {
        let src = format!("@fn work(x: int) -> int {{ return x + 1 }}\nfn first(x: int) -> int {{ return @work(x) }} @fn wrapper(v) {{ {expr} }}\nfn f(x: int) -> int {{ @wrapper(x); return 0 }} fn inspect() -> bool {{ return @has_fn(\"__golda_mega_{name}\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(lazy.funcs.iter().any(|f| f.name == "f"), "{name}");
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{name}");
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true), "{name}");
    }
}

#[test]
fn nested_specialized_typed_calls_are_lazy_and_match_eager() {
    let defs = "const C = 3; @fn inner(a: int, b: int) -> int { return a + b + C }\n@fn outer(a: int, b: int) -> int { return a * 2 + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } ";
    for body in [
        "return @outer(x, @inner(x, C))",
        "let q = @outer(x, @inner(x, C)); return q",
        "if @outer(x, @inner(x, C)) > 0 { return 7 } return 2",
    ] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 100; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{body} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn nested_specialized_typed_calls_inside_statement_wrapper_match_eager() {
    let src = "@fn inner(a: int, b: int) -> int { return a + b }\n@fn outer(a: int, b: int) -> int { return a * 2 + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } @fn wrapper(v) { @outer(v, @inner(v, 2)) }\nfn f(x: int) -> int { @wrapper(x); return @outer(x, @inner(x, 3)) } fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(sir(&lazy), sir(&eager));
}

#[test]
fn nested_specialized_typed_calls_reject_ctfe_and_first_specialization() {
    let defs = "@fn inner(a: int, b: int) -> int { return a + b }\n@fn outer(a: int, b: int) -> int { return a + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } ";
    for expr in ["@outer(x, @inner(1, 2))", "@outer(1, @select(true, 1, @inner(x, 2)))", "@outer(x, @inner(@select(true, 1, x), 2))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(lazy.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
    }
    let src = "@fn inner(a: int, b: int) -> int { return a + b }\n@fn outer(a: int, b: int) -> int { return a + b }\nfn first(x: int) -> int { return @outer(x, 1) } fn f(x: int) -> int { return @outer(x, @inner(x, 2)) } fn inspect() -> bool { return @has_fn(\"__user_at_fn__inner\") } fn main() -> int { if inspect() { return 1 } return 0 }";
    let lazy = compile(src).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn nested_specialized_typed_calls_respect_depth_and_wrapper_budget() {
    let build = |depth: usize, wrappers: usize| {
        let mut defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int) -> int { return @work(x, 1) } ".to_string();
        let mut expr = "1".to_string();
        for _ in 0..depth { expr = format!("@work(x, {expr})"); }
        if wrappers == 0 {
            return format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        }
        defs.push_str(&format!("@fn wrap0(x) {{ {expr} }}\n"));
        for i in 1..wrappers { defs.push_str(&format!("@fn wrap{i}(x) {{ @wrap{}(x) }}\n", i - 1)); }
        format!("{defs}fn f(x: int) -> int {{ @wrap{}(x); return 0 }} fn main() -> int {{ return 0 }}", wrappers - 1)
    };
    for (depth, wrappers) in [(16, 0), (2, 14)] {
        let src = build(depth, wrappers);
        let p = compile(&src).unwrap_or_else(|e| panic!("{depth} {wrappers}: {} {}", e.code, e.title));
        assert!(!p.funcs.iter().any(|f| f.name == "f"), "{depth} {wrappers}");
    }
    for (depth, wrappers) in [(17, 0), (2, 15)] {
        let src = build(depth, wrappers);
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!(lazy.code, "E0801", "{depth} {wrappers}");
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{depth} {wrappers}");
    }
}

#[test]
fn nested_specialized_typed_calls_preserve_errors_and_context() {
    let defs = "const C = 2; @fn inner(a: int, b: int) -> int { return a + b + C }\n@fn outer(a: int, b: int) -> int { return a + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } ";
    let bad = format!("{defs}fn f(x: int) -> int {{ return @outer(x, @inner(x, true)) }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&bad.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&bad).unwrap_err();
    let eager = SinglePassCompiler::new(&bad, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
    let src = format!("{defs}fn f(x: int) -> int {{ return @outer(x, @inner(x, C)) }} const C = 99; fn main() -> int {{ return f(3) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[golda::reference_eval::Value::Int(3)], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(10));
}

#[test]
fn nested_specialized_typed_call_count_includes_inner_calls() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int) -> int { return @work(x, 1) } ";
    let pair = "@work(x, @work(x, 1))";
    for (count, is_lazy) in [(8, true), (9, false)] {
        let expr = std::iter::repeat(pair).take(count).collect::<Vec<_>>().join(" + ");
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{count}: {} {}", e.code, e.title));
        assert_eq!(!p.funcs.iter().any(|f| f.name == "f"), is_lazy, "{count}");
    }
}

#[test]
fn nested_specialized_typed_calls_inside_generated_helper_match_eager() {
    let src = "@fn inner(x: int, y: int) -> int { return x + y }\n@fn outer(x: int, y: int) -> int { return x + y }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } fn seed(x: int) -> int { return @pack_u16_le(x, 0) } @fn wrap(v) { @pack_u16_le(@outer(v, @inner(v, 1)), 0) }\nfn f(x: int) -> int { @wrap(x); return @pack_u16_le(@outer(x, @inner(x, 2)), 0) } fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn composed_nested_typed_arguments_are_lazy_and_match_eager() {
    let defs = "const C = 3; @fn inner(a: int, b: int) -> int { return a + b + C }\n@fn outer(a: int, b: int) -> int { return a + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } ";
    for expr in ["@outer(x, @inner(x, C) + 1)", "@outer(x, (@inner(x, C) + 1) * 2)", "@outer(x, @inner(x, 1) + @inner(x, C))", "@outer(x, @inner(x, @outer(x, 2) + 1))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} const C = 90; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn composed_nested_typed_arguments_remain_eager_when_proof_or_context_is_unsafe() {
    let defs = "fn id(x: int) -> int { return x } @fn inner(a: int, b: int) -> int { return a + b }\n@fn outer(a: int, b: int) -> int { return a + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } ";
    for expr in ["@outer(x, @inner(1, 2) + 1)", "@outer(x, @size_of(@inner(x, 2)))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(lazy.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
    }
    let src = format!("{defs}fn f(x: int) -> int {{ return @outer(1, @inner(x, 2) + x) }} fn main() -> int {{ return f(3) }}");
    assert!(!compile(&src.replace("return f(3)", "return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn composed_nested_typed_wrapper_and_short_circuit_match_eager() {
    let src = "@fn inner(a: bool, b: bool) -> bool { return a and b }\n@fn outer(a: bool, b: bool) -> bool { return a or b }\nfn first(x: bool) -> bool { return @outer(x, @inner(x, true)) } @fn wrap(v) { @outer(v, false and @inner(v, true)); @outer(v, true or (@inner(v, false))) }\nfn f(x: bool) -> bool { @wrap(x); return @outer(x, false and @inner(x, true)) } fn main() -> int { if f(true) { return 1 } return 0 }";
    let unused = compile(&src.replace("if f(true) { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn composed_nested_typed_arguments_capture_context_and_diagnostics() {
    let defs = "@fn inner(a: int, b: int) -> int { return a + b }\n@fn outer(a: int, b: int) -> int { return a + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } ";
    let src = format!("{defs}fn f(x: int) -> int {{ return @outer(x, @inner(x, 2) + @select(@has_const(\"LATER\"), 10, 20)) }} const LATER = 1; fn main() -> int {{ return f(3) }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    let bad = format!("{defs}fn f(x: int) -> int {{ return @outer(x, @inner(x, true) + 1) }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&bad.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&bad).unwrap_err();
    let eager = SinglePassCompiler::new(&bad, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn composed_nested_typed_arguments_preserve_work_and_depth_limits() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn first(x: int) -> int { return @work(x, 1) } ";
    for (count, is_lazy) in [(7, true), (8, false)] {
        // One outer call plus two inner calls for each item: 15 vs 17.
        let terms = std::iter::repeat("(@work(x, 1) + @work(x, 2))").take(count).collect::<Vec<_>>().join(" + ");
        let src = format!("{defs}fn f(x: int) -> int {{ return @work(x, {terms}) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{count}: {} {}", e.code, e.title));
        assert_eq!(!p.funcs.iter().any(|f| f.name == "f"), is_lazy, "{count}");
    }
    let mut expr = "1".to_string();
    for _ in 0..17 { expr = format!("@work(x, ({expr}) + 1)"); }
    let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!(lazy.code, "E0801");
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn nested_typed_arguments_inside_scalar_containers_are_lazy_and_match_eager() {
    let defs = "const C = 2; fn id(x: int) -> int { return x + C } @fn inner(a: int, b: int) -> int { return a + b }\n@fn outer(a: int, b: int) -> int { return a + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } fn seed(x: int) -> int { return @pack_u16_le(x, 0) } ";
    for expr in ["@outer(x, id(@inner(x, 2)))", "@outer(x, @black_box(@inner(x, 2)))", "@outer(x, @max(@inner(x, 2), 1))", "@outer(x, @select(true, @inner(x, 2), 1))", "@outer(x, @pack_u16_le(@inner(x, 2), 0))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} const C = 90; macro id(x) => x + 90\nfn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn nested_typed_arguments_in_scalar_containers_keep_collisions_and_first_use_eager() {
    let defs = "fn id(x: int) -> int { return x } @fn inner(a: int, b: int) -> int { return a + b }\n@fn outer(a: int, b: int) -> int { return a + b }\nfn first(x: int) -> int { return @outer(x, @inner(x, 1)) } ";
    let src = format!("{defs}fn f(x: int) -> int {{ return @outer(x, @pack_u16_le(@inner(x, 2), 0)) }} fn inspect() -> bool {{ return @has_fn(\"__golda_mega_pack_u16_le\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    let collision = format!("{defs}macro id(x) => x + 1\nfn f(x: int) -> int {{ return @outer(x, id(@inner(x, 2))) }} fn main() -> int {{ return 0 }}");
    assert!(compile(&collision).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn nested_typed_runtime_result_proves_outer_runtime() {
    let defs = "const C = 2; @fn inner(a: int) -> int { return a + C }\n@fn middle(a: int) -> int { return a * 2 }\n@fn outer(a: int, b: int) -> int { return a + b }\nfn first(x: int) -> int { return @outer(@middle(@inner(x)), 1) } ";
    for body in ["return @outer(@middle(@inner(x)), 1)", "return @outer(1, ((@middle((@inner(x))))))", "let q = @outer(1, @middle(@inner(x))); return q", "if @outer(1, @middle(@inner(x))) > 0 { return 1 } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 90; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{body} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn nested_typed_runtime_proof_rejects_folding_and_first_use() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@outer(@inner(1))", "@outer(@select(true, 1, @inner(x)))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@select(true, 1, @inner(x))) }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__outer_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    let first = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(x) } fn f(x: int) -> int { return @outer(@inner(x)) } fn inspect() -> bool { return @has_fn(\"__user_at_fn__inner\") } fn main() -> int { if inspect() { return 1 } return 0 }";
    let p = compile(first).unwrap();
    assert!(p.funcs.iter().any(|f| f.name == "f"));
    assert_eq!(run(&p), golda::reference_eval::Value::Bool(true));
}

#[test]
fn nested_typed_runtime_result_proof_in_wrapper_and_depth_budget() {
    let build = |typed: usize, wrappers: usize, main: &str| {
        let mut defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ".to_string();
        let mut expr = "x".to_string();
        for _ in 0..typed { expr = format!("@work(({expr}))"); }
        if wrappers == 0 { return format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ {main} }}"); }
        defs.push_str(&format!("@fn wrap0(x) {{ {expr} }}\n"));
        for i in 1..wrappers { defs.push_str(&format!("@fn wrap{i}(x) {{ @wrap{}(x) }}\n", i - 1)); }
        format!("{defs}fn f(x: int) -> int {{ @wrap{}(x); return x }} fn main() -> int {{ {main} }}", wrappers - 1)
    };
    for (typed, wrappers) in [(16, 0), (3, 13)] {
        let unused = build(typed, wrappers, "return 0");
        let p = compile(&unused).unwrap_or_else(|e| panic!("{typed} {wrappers}: {} {}", e.code, e.title));
        assert!(!p.funcs.iter().any(|f| f.name == "f"), "{typed} {wrappers}");
        let src = build(typed, wrappers, "return f(3)");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{typed} {wrappers}");
    }
    for (typed, wrappers) in [(17, 0), (3, 14)] {
        let src = build(typed, wrappers, "return 0");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!(lazy.code, "E0801");
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
}

#[test]
fn nested_typed_runtime_proof_through_unary_scalar_calls_matches_eager() {
    let defs = "const C = 2; pure fn id(x: int) -> int { return x + C } fn effect(x: int) -> int { return x * 2 } @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } @fn wrap(v) { @outer(effect(id(@inner(v)))) }\n";
    for body in ["return @outer(id(@inner(x)))", "return @outer(((effect(id((@inner(x)))))))", "@wrap(x); return @outer(id(@inner(x)))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 90; macro id(x) => x + 90\nfn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{body} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn nested_typed_runtime_proof_through_unary_calls_keeps_unsafe_cases_eager() {
    let defs = "fn id(x: int) -> int { return x } fn pair(x: int, y: int) -> int { return x + y } @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@outer(pair(@select(true, 1, @inner(x)), 1))", "@outer(id(@select(true, 1, @inner(x))))", "@outer(id(@inner(1)))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let src = format!("{defs}macro id(x) => x + 1\nfn f(x: int) -> int {{ return @outer(id(@inner(x))) }} fn main() -> int {{ return 0 }}");
    assert!(compile(&src).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn nested_typed_runtime_proof_through_all_supported_unary_intrinsics() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for name in ["abs", "clz", "ctz", "pop_count", "byte_swap", "bit_reverse", "black_box"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@{name}(@inner(x))) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{name}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                let result = golda::compile_source_with_options(&src, target, Default::default(), tier, None);
                if name == "bit_reverse" && matches!(tier, golda::ast::OptTier::O0 | golda::ast::OptTier::O1) {
                    assert_eq!(result.err().expect("ReverseBits should be unsupported").code, "E0902", "{target:?} {tier:?}");
                } else {
                    result.unwrap_or_else(|e| panic!("{name} {target:?} {tier:?}: {} {}", e.code, e.title));
                }
            }
        }
    }
    let defs = "@fn inner(x: bool) -> bool { return x }\n@fn outer(x: bool) -> bool { return x }\nfn first(x: bool) -> bool { return @outer(@inner(x)) } ";
    for name in ["likely", "unlikely", "black_box"] {
        let src = format!("{defs}fn f(x: bool) -> bool {{ return @outer(@{name}(@inner(x))) }} fn main() -> int {{ if f(true) {{ return 1 }} return 0 }}");
        let unused = compile(&src.replace("if f(true) { return 1 } return 0", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{name}");
    }
}

#[test]
fn nested_typed_unary_intrinsic_proof_preserves_errors_and_collisions() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    let bad = format!("{defs}fn f(x: int) -> int {{ return @outer(@likely(@inner(x))) }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&bad.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&bad).unwrap_err();
    let eager = SinglePassCompiler::new(&bad, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
    let collision = format!("{defs}@fn abs(v) => v + 1\nfn f(x: int) -> int {{ return @outer(@abs(@inner(x))) }} fn main() -> int {{ return 0 }}");
    let lazy = compile(&collision).unwrap_err();
    let eager = SinglePassCompiler::new(&collision, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let fold = format!("{defs}fn f(x: int) -> int {{ return @outer(@abs(@select(true, 1, @inner(x)))) }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__outer_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
    let lazy = compile(&fold).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(&fold, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn nested_typed_runtime_proof_through_multiarg_scalar_calls_matches_eager() {
    let defs = "const C = 3; pure fn pair(a: int, b: int) -> int { return a * 2 + b + C } fn tri(a: int, b: int, c: int) -> int { return a + b + c } @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } @fn wrap(v) { @outer(pair(1, @inner(v))) }\n";
    for body in ["return @outer(pair(@inner(x), 1))", "return @outer(pair(1, @inner(x)))", "return @outer(tri(1, pair(2, @inner(x)), C))", "@wrap(x); return @outer(pair(@inner(x), C))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 99; macro pair(a, b) => a + b + 100\nfn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{body} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn nested_typed_multiarg_runtime_proof_rejects_ambiguous_or_folded_paths() {
    let defs = "fn pair(a: int, b: int) -> int { return a + b } @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@outer(pair(@select(true, 1, @inner(x)), 2))", "@outer(pair(@inner(1), 2))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let marker = format!("{defs}const __golda_runtime_proof_marker_2147483647 = 2; fn f(x: int) -> int {{ return @outer(pair(@inner(x), __golda_runtime_proof_marker_2147483647)) }} fn main() -> int {{ return 0 }}");
    assert!(compile(&marker).unwrap().funcs.iter().any(|f| f.name == "f"));
    let collision = format!("{defs}macro pair(a, b) => a + b\nfn f(x: int) -> int {{ return @outer(pair(1, @inner(x))) }} fn main() -> int {{ return 0 }}");
    assert!(compile(&collision).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn nested_typed_multiarg_runtime_proof_is_bounded() {
    let defs = "fn pair(a: int, b: int) -> int { return a + b } @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    let build = |n: usize| {
        let mut arg = "@inner(x)".to_string();
        for _ in 0..n { arg = format!("pair(1, {arg})"); }
        format!("{defs}fn f(x: int) -> int {{ return @outer({arg}) }} fn main() -> int {{ return 0 }}")
    };
    assert!(!compile(&build(30)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(32)).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn nested_typed_runtime_proof_through_numeric_intrinsics_matches_eager() {
    for (name, returns_bool) in [
        ("rotl", false), ("rotr", false), ("min", false), ("max", false),
        ("sat_add", false), ("sat_sub", false), ("wrap_add", false), ("wrap_sub", false), ("wrap_mul", false),
        ("overflow_add", true), ("overflow_sub", true), ("overflow_mul", true),
        ("div_trunc", false), ("div_floor", false), ("div_exact", false), ("mod_floor", false),
    ] {
        let defs = if returns_bool {
            "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: bool) -> int { if x { return 1 } return 0 }\nfn first(x: int, b: bool) -> int { @inner(x); return @outer(b) } "
        } else {
            "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } "
        };
        for expr in [format!("@{name}(@inner(x), 2)"), format!("@{name}(2, @inner(x))")] {
            let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
            let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
            let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(sir(&lazy), sir(&eager), "{expr}");
            golda::sir_verify::verify_program(&lazy).unwrap();
            for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
                for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                    golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
                }
            }
        }
    }
}

#[test]
fn nested_typed_runtime_proof_through_ternary_intrinsics_and_select_condition() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@clamp(@inner(x), 0, 9)", "@clamp(2, @inner(x), 9)", "@clamp(2, 0, @inner(x))", "@max(0, @min(@inner(x), 9))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
    let defs = "@fn inner(x: bool) -> bool { return x }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: bool, n: int) -> int { @inner(x); return @outer(n) } ";
    for expr in ["@select(@inner(x), 2, 3)", "@select(@unlikely(@inner(x)), 2, 3)"] {
        let src = format!("{defs}fn f(x: bool) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(true) }}");
        let unused = compile(&src.replace("return f(true)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
    }
    for expr in ["@select(false, @inner(x), 3)", "@select(true, 3, @inner(x))"] {
        let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap().funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
}

#[test]
fn nested_typed_runtime_proof_through_float_intrinsics() {
    let defs = "@fn inner(x: float) -> float { return x + 1.0 }\n@fn outer(x: float) -> float { return x + 2.0 }\nfn first(x: float) -> float { return @outer(@inner(x)) } ";
    for expr in ["@sqrt(@inner(x))", "@fast_math(@inner(x))", "@fma(@inner(x), 2.0, 3.0)", "@fma(2.0, @inner(x), 3.0)", "@fma(2.0, 3.0, @inner(x))"] {
        let src = format!("{defs}fn f(x: float) -> float {{ return @outer({expr}) }} fn main() -> int {{ if f(3.0) > 0.0 {{ return 1 }} return 0 }}");
        let unused = compile(&src.replace("if f(3.0) > 0.0 { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn nested_typed_runtime_proof_through_all_existing_v10_helpers() {
    for (name, seed, expr, returns_bool) in [
        ("ascii_class", "@ascii_class(x)", "@ascii_class(@inner(x))", false),
        ("utf8_seq_len", "@utf8_seq_len(x)", "@utf8_seq_len(@inner(x))", false),
        ("bitset_set", "@bitset_set(x, 2)", "@bitset_set(@inner(x), 2)", false),
        ("bitset_clear", "@bitset_clear(x, 2)", "@bitset_clear(@inner(x), 2)", false),
        ("bitset_has", "@bitset_has(x, 2)", "@bitset_has(@inner(x), 2)", true),
        ("bitset_next", "@bitset_next(x)", "@bitset_next(@inner(x))", false),
        ("align_up", "@align_up(x, 4)", "@align_up(@inner(x), 4)", false),
        ("align_down", "@align_down(x, 4)", "@align_down(@inner(x), 4)", false),
        ("is_power_of_two", "@is_power_of_two(x)", "@is_power_of_two(@inner(x))", true),
        ("zigzag_encode", "@zigzag_encode(x)", "@zigzag_encode(@inner(x))", false),
        ("zigzag_decode", "@zigzag_decode(x)", "@zigzag_decode(@inner(x))", false),
        ("uleb128_len", "@uleb128_len(x)", "@uleb128_len(@inner(x))", false),
        ("x86_rex", "@x86_rex(x, 0, 1, 0)", "@x86_rex(@inner(x), 0, 1, 0)", false),
        ("x86_modrm", "@x86_modrm(x, 1, 2)", "@x86_modrm(@inner(x), 1, 2)", false),
        ("x86_sib", "@x86_sib(x, 1, 2)", "@x86_sib(@inner(x), 1, 2)", false),
        ("x86_rel32", "@x86_rel32(x, 2)", "@x86_rel32(@inner(x), 2)", false),
        ("arm64_add_imm", "@arm64_add_imm(x, 1, 2, 3)", "@arm64_add_imm(@inner(x), 1, 2, 3)", false),
        ("rv64_itype", "@rv64_itype(x, 1, 2, 3, 4)", "@rv64_itype(@inner(x), 1, 2, 3, 4)", false),
        ("pack_u16_le", "@pack_u16_le(x, 2)", "@pack_u16_le(@inner(x), 2)", false),
        ("pack_u32_le", "@pack_u32_le(x, 1, 2, 3)", "@pack_u32_le(@inner(x), 1, 2, 3)", false),
        ("pack_u64_le", "@pack_u64_le(x, 2)", "@pack_u64_le(@inner(x), 2)", false),
        ("hash_combine", "@hash_combine(x, 2)", "@hash_combine(@inner(x), 2)", false),
    ] {
        let ty = if returns_bool { "bool" } else { "int" };
        let defs = format!("@fn inner(x: int) -> int {{ return x + 1 }}\n@fn outer(x: {ty}) -> int {{ return 1 }}\nfn first(x: int, y: {ty}) -> int {{ @inner(x); return @outer(y) }} fn seed(x: int) -> {ty} {{ return {seed} }} ");
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{name}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{name} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn typed_runtime_proof_through_helpers_preserves_first_use_and_folded_select() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for (name, expr) in [("pack_u16_le", "@pack_u16_le(@inner(x), 2)"), ("zigzag_encode", "@zigzag_encode(@inner(x))"), ("x86_rex", "@x86_rex(@inner(x), 0, 1, 0)")] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn inspect() -> bool {{ return @has_fn(\"__golda_mega_{name}\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(lazy.funcs.iter().any(|f| f.name == "f"), "{name}");
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{name}");
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true), "{name}");
    }
    let fold = format!("{defs}fn seed(x: int) -> int {{ return @pack_u16_le(x, 2) }} fn f(x: int) -> int {{ return @outer(@pack_u16_le(@select(true, 1, @inner(x)), 2)) }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__outer_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
    let lazy = compile(&fold).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(&fold, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn nested_typed_runtime_proof_rejects_comptime_ulp_bound() {
    let src = "@fn inner(x: float) -> float { return x + 1.0 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: float, y: int) -> int { @inner(x); return @outer(y) } fn f(x: float) -> int { return @outer(@ulp_bound(@inner(x))) } fn inspect() -> bool { return @has_fn(\"__user_at_fn__outer_1\") } fn main() -> int { if inspect() { return 1 } return 0 }";
    let lazy = compile(src).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn multiple_nested_typed_results_prove_runtime_in_calls_and_intrinsics() {
    let defs = "const C = 2; pure fn pair(a: int, b: int) -> int { return a * C + b } @fn inner(x: int) -> int { return x + C }\n@fn flag(x: bool) -> bool { return x }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int, b: bool) -> int { @flag(b); return @outer(@inner(x)) } fn seed(x: int) -> int { return @pack_u16_le(x, 2) } @fn wrap(v) { @outer(pair(@inner(v), @inner(v + 1))) }\n";
    for body in [
        "return @outer(pair(@inner(x), @inner(x + 1)))",
        "return @outer(pair(@select(true, 1, @inner(x)), @inner(x)))",
        "return @outer(@max(@inner(x), @inner(x + 1)))",
        "return @outer(@pack_u16_le(@inner(x), @inner(x + 1)))",
        "return @outer(@select(@flag(b), @inner(x), @inner(x + 1)))",
        "@wrap(x); return @outer(pair(@inner(x), @inner(x + 1)))",
    ] {
        let src = format!("{defs}fn f(x: int, b: bool) -> int {{ {body} }} const C = 90; macro pair(a, b) => a + b + 100\nfn main() -> int {{ return f(3, true) }}");
        let unused = compile(&src.replace("return f(3, true)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{body} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn multiple_nested_typed_results_each_require_safe_specialization() {
    let defs = "fn pair(a: int, b: int) -> int { return a + b } @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@outer(pair(@inner(1), @inner(x)))", "@outer(pair(@inner(x), @inner(1)))", "@outer(@select(false, @inner(x), 1))", "@outer(pair(@select(true, 1, @inner(x)), @select(false, @inner(x), 2)))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let bad = format!("{defs}fn f(x: int) -> int {{ return @outer(pair(@inner(x), @inner(x + true))) }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&bad.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&bad).unwrap_err();
    let eager = SinglePassCompiler::new(&bad, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn multiple_nested_typed_runtime_results_obey_shared_call_budget() {
    let build = |n: usize| {
        let params = (0..n).map(|i| format!("a{i}: int")).collect::<Vec<_>>().join(", ");
        let args = std::iter::repeat("@inner(x)").take(n).collect::<Vec<_>>().join(", ");
        format!("fn wide({params}) -> int {{ return a0 }} @fn inner(x: int) -> int {{ return x + 1 }}\n@fn outer(x: int) -> int {{ return x + 1 }}\nfn first(x: int) -> int {{ return @outer(@inner(x)) }} fn f(x: int) -> int {{ return @outer(wide({args})) }} fn main() -> int {{ return 0 }}")
    };
    assert!(!compile(&build(15)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(16)).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn typed_runtime_proof_for_selected_or_both_runtime_branches() {
    let defs = "const CHOICE = true; @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@select(true, @inner(x), 1)", "@select(false, 1, @inner(x))", "@select(true, @inner(x), @inner(x + 1))", "@select(false, @inner(x), @inner(x + 1))", "@select(@has_const(\"LATER\"), @inner(x), @inner(x + 1))", "@select(CHOICE, @inner(x), @inner(x + 1))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} const CHOICE = false; const LATER = 1; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn typed_runtime_proof_for_select_does_not_hide_comptime_specialization() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@select(false, @inner(x), 1)", "@select(true, 1, @inner(x))", "@select(@has_const(\"LATER\"), @inner(x), 1)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} const LATER = 1; fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__outer_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(lazy.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{expr}");
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true), "{expr}");
    }
}

#[test]
fn nested_typed_runtime_proof_through_scalar_operators_matches_eager() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@inner(x) + 1", "1 + @inner(x)", "@inner(x) - 1", "-@inner(x)", "~@inner(x)", "@inner(x) * 2", "@inner(x) / 2", "@inner(x) /? 2", "@inner(x) % 2", "@inner(x) & 7", "@inner(x) | 1", "@inner(x) ^ 1", "@inner(x) << 1", "@inner(x) >> 1", "(@inner(x) + 1) * (2 + 3)", "@select(true, 1, @inner(x)) + @inner(x)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn nested_typed_runtime_proof_through_comparison_and_short_circuit() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: bool) -> int { if x { return 1 } return 0 }\nfn first(x: int, b: bool) -> int { @inner(x); return @outer(b) } ";
    for expr in ["@inner(x) == 2", "@inner(x) != 2", "@inner(x) < 2", "@inner(x) <= 2", "@inner(x) > 2", "@inner(x) >= 2", "not (@inner(x) == 2)", "false and (@inner(x) == 2)", "true or (@inner(x) == 2)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn nested_typed_runtime_operators_do_not_hide_comptime_fold_or_first_use() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@select(true, 1, @inner(x)) + 2", "-@select(true, 1, @inner(x))", "(@select(false, @inner(x), 1) * 2) + 3", "@inner(1) + @inner(x)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let bad = format!("{defs}fn f(x: int) -> int {{ return @outer(@inner(x) + true) }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&bad.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&bad).unwrap_err();
    let eager = SinglePassCompiler::new(&bad, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn nested_typed_operator_runtime_proof_has_bounded_work() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    let build = |n: usize| {
        let expr = format!("{}@inner(x)", "1 + ".repeat(n));
        format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return 0 }}")
    };
    assert!(!compile(&build(30)).unwrap().funcs.iter().any(|f| f.name == "f"));
    assert!(compile(&build(32)).unwrap().funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn nested_typed_runtime_operator_proof_supports_float_and_string_comparisons() {
    let cases = [
        ("@fn inner(x: float) -> float { return x + 1.0 }\n@fn outer(x: float) -> float { return x + 2.0 }\nfn first(x: float) -> float { return @outer(@inner(x)) } ", "fn f(x: float) -> float { return @outer(-@inner(x) + 2.0) }", "if f(3.0) > 0.0 { return 1 } return 0"),
        ("@fn inner(x: str) -> str { return x }\n@fn outer(x: bool) -> int { if x { return 1 } return 0 }\nfn first(x: str, b: bool) -> int { @inner(x); return @outer(b) } ", "fn f(x: str) -> int { return @outer(@inner(x) == \"a\") }", "return f(\"a\")"),
    ];
    for (defs, function, main) in cases {
        let src = format!("{defs}{function} fn main() -> int {{ {main} }}");
        let unused = compile(&format!("{defs}{function} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{function}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{function}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{function}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        // String interning order can differ between eager and lazy programs.
        let body = |p: &golda::ast::CompiledProgram| {
            let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            for (id, value) in p.strings.iter().enumerate() {
                text = text.replace(&format!("StrId({id})"), &format!("String({value:?})"));
            }
            text
        };
        assert_eq!(body(&lazy), body(&eager), "{function}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{function} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn parameter_runtime_proof_through_generated_v10_intrinsics() {
    for (name, seed, expr, bool_value) in [
        ("ascii_class", "@ascii_class(x)", "@ascii_class(x)", false),
        ("utf8_seq_len", "@utf8_seq_len(x)", "@utf8_seq_len(x)", false),
        ("bitset_set", "@bitset_set(x, 2)", "@bitset_set(x, 2)", false),
        ("bitset_clear", "@bitset_clear(x, 2)", "@bitset_clear(x, 2)", false),
        ("bitset_has", "@bitset_has(x, 2)", "@bitset_has(x, 2)", true),
        ("bitset_next", "@bitset_next(x)", "@bitset_next(x)", false),
        ("align_up", "@align_up(x, 4)", "@align_up(x, 4)", false),
        ("align_down", "@align_down(x, 4)", "@align_down(x, 4)", false),
        ("is_power_of_two", "@is_power_of_two(x)", "@is_power_of_two(x)", true),
        ("zigzag_encode", "@zigzag_encode(x)", "@zigzag_encode(x)", false),
        ("zigzag_decode", "@zigzag_decode(x)", "@zigzag_decode(x)", false),
        ("uleb128_len", "@uleb128_len(x)", "@uleb128_len(x)", false),
        ("x86_rex", "@x86_rex(x, 0, 1, 0)", "@x86_rex(x, 0, 1, 0)", false),
        ("x86_modrm", "@x86_modrm(x, 1, 2)", "@x86_modrm(x, 1, 2)", false),
        ("x86_sib", "@x86_sib(x, 1, 2)", "@x86_sib(x, 1, 2)", false),
        ("x86_rel32", "@x86_rel32(x, 2)", "@x86_rel32(x, 2)", false),
        ("arm64_add_imm", "@arm64_add_imm(x, 1, 2, 3)", "@arm64_add_imm(x, 1, 2, 3)", false),
        ("rv64_itype", "@rv64_itype(x, 1, 2, 3, 4)", "@rv64_itype(x, 1, 2, 3, 4)", false),
        ("pack_u16_le", "@pack_u16_le(x, 2)", "@pack_u16_le(x, 2)", false),
        ("pack_u32_le", "@pack_u32_le(x, 1, 2, 3)", "@pack_u32_le(x, 1, 2, 3)", false),
        ("pack_u64_le", "@pack_u64_le(x, 2)", "@pack_u64_le(x, 2)", false),
        ("hash_combine", "@hash_combine(x, 2)", "@hash_combine(x, 2)", false),
    ] {
        let ty = if bool_value { "bool" } else { "int" };
        let defs = format!("@fn work(x: {ty}) -> int {{ return 1 }}\nfn first(x: {ty}) -> int {{ return @work(x) }} fn seed(x: int) -> {ty} {{ return {seed} }} ");
        let src = format!("{defs}fn f(x: int) -> int {{ return @work({expr}) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{name}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{name} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn parameter_runtime_proof_through_numeric_intrinsics_and_select() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    for expr in ["@abs(x)", "@clz(x)", "@ctz(x)", "@pop_count(x)", "@byte_swap(x)", "@black_box(x)", "@min(x, 2)", "@max(2, x)", "@rotl(x, 1)", "@rotr(1, x)", "@sat_add(x, 1)", "@sat_sub(1, x)", "@wrap_add(x, 1)", "@wrap_sub(1, x)", "@wrap_mul(x, 2)", "@div_trunc(x, 2)", "@div_floor(x, 2)", "@div_exact(x, 2)", "@mod_floor(x, 2)", "@clamp(x, 0, 10)", "@select(true, x, 2)", "@select(false, 2, x)", "@select(b, 2, 3)", "@select(@has_const(\"LATER\"), x, x + 1)", "@abs(@min(x, 4)) + 1"] {
        let src = format!("{defs}fn f(x: int, b: bool) -> int {{ return @work({expr}) }} const LATER = 1; fn main() -> int {{ return f(3, true) }}");
        let unused = compile(&src.replace("return f(3, true)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn parameter_intrinsic_proof_preserves_folding_and_shadowing_fallback() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    for body in ["return @work(@select(true, 1, x))", "return @work(@select(false, x, 1))", "return @work(@size_of((x)))", "let x = 1; return @work(@abs(x))", "if x == 1 { return @work(@abs(x)) } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{body}");
    }
    let src = format!("{defs}fn f(x: int) -> int {{ return @work(@select(true, 1, x)) }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__work_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn parameter_intrinsic_proof_in_wrappers_lets_headers_and_nested_typed_calls() {
    let defs = "const C = 4; @fn inner(x: int) -> int { return x + C }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } @fn wrap(v) { @outer(@inner(@abs(v))) }\n";
    for body in ["return @outer(@inner(@abs(x)))", "let q = @outer(@abs(x)); return q", "@wrap(x); return @outer(@black_box(x))", "if @outer(@min(x, 4)) > 0 { return 7 } return 2", "for i in 0..@outer(@abs(x)) { return i } return 0"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 90; fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body_sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body_sir(&lazy), body_sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn parameter_runtime_proof_through_boolean_and_float_intrinsics() {
    let defs = "@fn work(x: bool) -> int { if x { return 1 } return 0 }\nfn first(b: bool) -> int { return @work(b) } ";
    for expr in ["@overflow_add(x, 2)", "@overflow_sub(2, x)", "@overflow_mul(x, 2)", "@likely(b)", "@unlikely(b)", "@black_box(b)"] {
        let src = format!("{defs}fn f(x: int, b: bool) -> int {{ return @work({expr}) }} fn main() -> int {{ return f(3, true) }}");
        let unused = compile(&src.replace("return f(3, true)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
    let defs = "@fn work(x: float) -> float { return x + 1.0 }\nfn first(x: float) -> float { return @work(x) } ";
    for expr in ["@sqrt(x)", "@fast_math(x)", "@fma(x, 2.0, 3.0)", "@fma(2.0, x, 3.0)", "@fma(2.0, 3.0, x)"] {
        let src = format!("{defs}fn f(x: float) -> float {{ return @work({expr}) }} fn main() -> int {{ if f(3.0) > 0.0 {{ return 1 }} return 0 }}");
        let unused = compile(&src.replace("if f(3.0) > 0.0 { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn parameter_intrinsic_runtime_proof_preserves_helper_first_use() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    for (name, expr) in [("utf8_seq_len", "@utf8_seq_len(x)"), ("bitset_set", "@bitset_set(x, 2)"), ("pack_u32_le", "@pack_u32_le(x, 1, 2, 3)"), ("x86_rel32", "@x86_rel32(x, 2)")] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @work({expr}) }} fn inspect() -> bool {{ return @has_fn(\"__golda_mega_{name}\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(lazy.funcs.iter().any(|f| f.name == "f"), "{name}");
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager), "{name}");
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true), "{name}");
    }
}

#[test]
fn parameter_runtime_proof_through_audited_casts() {
    let cases = [
        ("@fn work(x: float) -> float { return x + 1.0 }\nfn first(x: float) -> float { return @work(x) } ", "fn f(x: int) -> float { return @work(@float_cast(float, x)) }", "if f(3) > 0.0 { return 1 } return 0"),
        ("@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ", "fn f(x: float) -> int { return @work(@bit_cast(int, x)) }", "return f(3.0)"),
        ("@fn work(x: float) -> float { return x + 1.0 }\nfn first(x: float) -> float { return @work(x) } ", "fn f(x: int) -> float { return @work(@bit_cast(float, x)) }", "if f(3) > 0.0 { return 1 } return 0"),
    ];
    for (defs, function, main) in cases {
        let src = format!("{defs}{function} fn main() -> int {{ {main} }}");
        let unused = compile(&format!("{defs}{function} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{function}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{function}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{function}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{function}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{function} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn parameter_cast_runtime_proof_preserves_comptime_and_type_errors() {
    let defs = "@fn work(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @work(x) } ";
    for expr in ["@int_cast(int, @select(true, 1, x))", "@truncate(int, @select(true, 1, x))", "@bit_cast(int, @select(true, 1.0, x))"] {
        let ty = if expr.contains("1.0") { "float" } else { "int" };
        let src = format!("{defs}fn f(x: {ty}) -> int {{ return @work({expr}) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let bad = format!("{defs}fn f(x: float) -> int {{ return @work(@bit_cast(u8, x)) }} fn main() -> int {{ return f(3.0) }}");
    let unused = compile(&bad.replace("return f(3.0)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&bad).unwrap_err();
    let eager = SinglePassCompiler::new(&bad, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn parameter_cast_in_statement_template_preserves_eager_type_token_error() {
    let src = "@fn work(x: float) -> float { return x + 1.0 }\nfn first(x: float) -> float { return @work(x) } @fn wrap(v) { @work(@float_cast(float, v)) }\nfn f(x: int) -> int { @wrap(x); return 0 } fn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!(lazy.code, "E0012");
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn nested_typed_runtime_calls_inside_audited_casts_are_lazy() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: float) -> float { return x + 2.0 }\nfn first(x: int) -> float { return @outer(@float_cast(float, @inner(x))) } ";
    for body in ["return @float_cast(float, @inner(x))", "return @outer(@float_cast(float, @inner(x)))", "return @outer(@bit_cast(float, @inner(x)))", "let y = @outer(@float_cast(float, @inner(x))); return y"] {
        let src = format!("{defs}fn f(x: int) -> float {{ {body} }} fn main() -> int {{ if f(3) > 0.0 {{ return 1 }} return 0 }}");
        let unused = compile(&src.replace("if f(3) > 0.0 { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{body} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
    let src = "@fn inner(x: float) -> float { return x + 1.0 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: float, y: int) -> int { @inner(x); return @outer(y) } fn f(x: float) -> int { return @outer(@bit_cast(int, @inner(x))) } fn main() -> int { return f(3.0) }";
    let unused = compile(&src.replace("return f(3.0)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(sir(&lazy), sir(&eager));
}

#[test]
fn nested_typed_casts_preserve_ctfe_first_use_and_diagnostics() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: float) -> float { return x + 1.0 }\nfn first(x: int) -> float { return @outer(@float_cast(float, @inner(x))) } ";
    for expr in ["@outer(@float_cast(float, @inner(1)))", "@outer(@float_cast(float, @select(true, 1, @inner(x))))"] {
        let src = format!("{defs}fn f(x: int) -> float {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let bad = format!("{defs}fn f(x: int) -> float {{ return @outer(@bit_cast(f32, @inner(x))) }} fn main() -> int {{ if f(3) > 0.0 {{ return 1 }} return 0 }}");
    let unused = compile(&bad.replace("if f(3) > 0.0 { return 1 } return 0", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&bad).unwrap_err();
    let eager = SinglePassCompiler::new(&bad, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
    let first = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: float) -> float { return x + 1.0 }\nfn seed(x: float) -> float { return @outer(x) } fn f(x: int) -> float { return @outer(@float_cast(float, @inner(x))) } fn inspect() -> bool { return @has_fn(\"__user_at_fn__inner\") } fn main() -> int { if inspect() { return 1 } return 0 }";
    let lazy = compile(first).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(first, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn direct_parameter_and_nested_typed_values_through_integer_casts_are_lazy() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@int_cast(int, x)", "@truncate(int, x)", "@int_cast(u8, x)", "@truncate(u8, x)", "@int_cast(int, @inner(x))", "@truncate(u8, ((@inner(x))))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn integer_cast_runtime_proof_stays_conservative_for_composed_values() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@int_cast(int, @select(true, 1, x))", "@truncate(int, @select(true, 1, x))", "@int_cast(int, @select(true, 1, @inner(x)))", "@truncate(int, @select(true, 1, @inner(x)))", "@int_cast(int, @inner(1))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@int_cast(int, @select(true, 1, @inner(x)))) }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__outer_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn integer_casts_prove_audited_nonliteral_intrinsics() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for op in ["abs", "clz", "ctz", "pop_count", "byte_swap", "bit_reverse", "black_box"] {
        for cast in ["int_cast", "truncate"] {
            for input in ["x", "@inner(x)"] {
                let expr = format!("@{cast}(u8, @{op}({input}))");
                let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
                let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
                assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
                let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
                let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
                let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
                assert_eq!(sir(&lazy), sir(&eager), "{expr}");
                golda::sir_verify::verify_program(&lazy).unwrap();
            }
        }
    }
}

#[test]
fn integer_cast_intrinsic_proof_rejects_folded_inputs() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@int_cast(int, @abs(1))", "@truncate(int, @clz(@select(true, 1, x)))", "@int_cast(int, @abs(@select(true, 1, @inner(x))))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
}

#[test]
fn integer_cast_nonliteral_proof_preserves_diagnostics_and_first_use() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    let bad = format!("{defs}fn f(x: int) -> int {{ return @outer(@truncate(bool, @abs(x))) }} fn main() -> int {{ return f(3) }}");
    let unused = compile(&bad.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&bad).unwrap_err();
    let eager = SinglePassCompiler::new(&bad, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
    let src = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn seed(x: int) -> int { return @outer(x) } fn f(x: int) -> int { return @outer(@int_cast(int, @abs(@inner(x)))) } fn inspect() -> bool { return @has_fn(\"__user_at_fn__inner\") } fn main() -> int { if inspect() { return 1 } return 0 }";
    let lazy = compile(src).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn integer_cast_runtime_proof_through_grouped_intrinsics_and_scalar_calls() {
    let defs = "pure fn id(x: int) -> int { return x } pure fn sum(a: int, b: int) -> int { return a + b } @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@int_cast(u8, ((@abs(x))))", "@truncate(int, (id(x)))", "@int_cast(int, sum(2, @inner(x)))", "@truncate(u8, id(@abs(@inner(x))))", "@int_cast(int, @abs(id(x)))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn integer_cast_grouped_scalar_call_proof_rejects_folded_arguments() {
    let defs = "pure fn id(x: int) -> int { return x } @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@int_cast(int, id(1))", "@truncate(int, (id(@select(true, 1, x))))", "@int_cast(int, id(@select(true, 1, @inner(x))))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
}

#[test]
fn integer_cast_grouping_proof_has_bounded_eager_fallback() {
    let defs = "pure fn id(x: int) -> int { return x } @fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(x) } ";
    for (depth, deferred) in [(5, true), (40, false)] {
        let grouped = format!("{}id(x){}", "(".repeat(depth), ")".repeat(depth));
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@int_cast(int, {grouped})) }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{depth}: {} {}", e.code, e.title));
        assert_eq!(!p.funcs.iter().any(|f| f.name == "f"), deferred, "{depth}");
    }
}

#[test]
fn first_typed_specialization_retains_visibility_and_definition_context() {
    let src = "const N = 2; @fn add(x: int) -> int { return x + N }\nfn before() -> bool { return @has_fn(\"__user_at_fn__add\") } fn first(x: int) -> int { return @add(x) } const N = 40; fn after() -> bool { return @has_fn(\"__user_at_fn__add\") } fn second(x: int) -> int { return @add(x) } fn main() -> int { if before() { return 99 } if after() { return second(3) } return 98 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram, name: &str, args: &[golda::reference_eval::Value]| golda::reference_eval::evaluate(p, name, args, &mut 1000).unwrap();
    for (name, expected) in [("before", golda::reference_eval::Value::Bool(false)), ("after", golda::reference_eval::Value::Bool(true))] {
        assert_eq!(run(&lazy, name, &[]), expected);
        assert_eq!(run(&lazy, name, &[]), run(&eager, name, &[]));
    }
    let args = [golda::reference_eval::Value::Int(3)];
    assert_eq!(run(&lazy, "second", &args), golda::reference_eval::Value::Int(5));
    assert_eq!(run(&lazy, "second", &args), run(&eager, "second", &args));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn first_typed_specialization_preserves_generated_symbol_collisions() {
    let src = "@fn add(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @add(x) } fn __user_at_fn__add(x: int) -> int { return x + 2 } fn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn first_typed_specialization_keeps_effectful_and_comptime_shapes_eager() {
    let cases = [
        "@fn add(x: int) -> int { println(x); return x + 1 }\nfn first(x: int) -> int { return @add(x) } fn main() -> int { return 0 }",
        "@fn add(x: int) -> int { return @abs(x) }\nfn first(x: int) -> int { return @add(x) } fn main() -> int { return 0 }",
        "@fn add(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @add(x + 1) } fn main() -> int { return 0 }",
        "@fn add(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @add(1) } fn main() -> int { return 0 }",
    ];
    for src in cases {
        let p = compile(src).unwrap_or_else(|e| panic!("{src}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "first"), "{src}");
    }
}

#[test]
fn typed_mixed_comptime_runtime_reuses_existing_projection_lazily() {
    let defs = "@fn add(comptime n: int, x: int) -> int { return n + x }\nfn first(x: int) -> int { return @add(2, x) } fn second(x: int) -> int { return @add(2, x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(unused.funcs.iter().any(|f| f.name == "first"));
    assert!(!unused.funcs.iter().any(|f| f.name == "second"));
    assert!(unused.funcs.iter().any(|f| f.name.starts_with("__fut1___user_at_fn__add_")));
    let src = format!("{defs}fn main() -> int {{ return second(3) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "second").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn mixed_typed_calls_reuse_matching_multiple_static_values_and_snapshots() {
    let src = "const N = 2; const FLAG = true; @fn mix(comptime flag: bool, x: int, comptime n: int) -> int { return x + n }\nfn seed(x: int) -> int { return @mix(true, x, 2) } fn f(x: int) -> int { return @mix(FLAG, x, N) } const N = 8; const FLAG = false; fn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn mixed_typed_calls_do_not_defer_new_projection_or_runtime_static_argument() {
    let defs = "@fn add(comptime n: int, x: int) -> int { return n + x }\nfn seed(x: int) -> int { return @add(2, x) } ";
    for expr in ["@add(3, x)", "@add(1 + 1, x)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let src = format!("{defs}fn f(n: int, x: int) -> int {{ return @add(n, x) }} fn main() -> int {{ return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn mixed_typed_projection_visibility_matches_eager_before_and_after_creation() {
    let hash = golda::futamura::StaticVal::fnv1a_hash_slice(&[golda::futamura::StaticVal::Int(3)]);
    let name = format!("__fut1___user_at_fn__add_{hash:016x}");
    let src = format!("@fn add(comptime n: int, x: int) -> int {{ return n + x }}\nfn seed(x: int) -> int {{ return @add(2, x) }} fn before() -> bool {{ return @has_fn(\"{name}\") }} fn f(x: int) -> int {{ return @add(3, x) }} fn after() -> bool {{ return @has_fn(\"{name}\") }} fn main() -> int {{ if before() {{ return 99 }} if after() {{ return f(4) }} return 98 }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram, name: &str| golda::reference_eval::evaluate(p, name, &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy, "before"), golda::reference_eval::Value::Bool(false));
    assert_eq!(run(&lazy, "after"), golda::reference_eval::Value::Bool(true));
    for q in ["before", "after"] { assert_eq!(run(&lazy, q), run(&eager, q)); }
}

#[test]
fn mixed_typed_cached_projection_handles_literals_nested_calls_and_shadowing() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn add(comptime n: int, x: int) -> int { return n + x }\nfn seed(x: int) -> int { return @add(-2, @inner(x)) } ";
    for body in ["return @add(-2, x)", "return @add(-2, @inner(x))", "return @add(-2, @abs(x))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(5) }}");
        let unused = compile(&src.replace("return f(5)", "return 0")).unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{body}");
    }
    let src = format!("const N = -2; {defs}fn f(N: int, x: int) -> int {{ return @add(N, x) }} fn main() -> int {{ return 0 }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn mixed_typed_cached_projection_preserves_type_errors_and_force_comptime() {
    let defs = "@fn add(comptime n: int, x: int) -> int { return n + x }\nfn seed(x: int) -> int { return @add(2, x) } ";
    let src = format!("{defs}fn f(x: bool) -> int {{ return @add(2, x) }} fn main() -> int {{ return f(true) }}");
    let unused = compile(&src.replace("return f(true)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
    let forced = "comptime fn @only(x: int) -> int { return x + 1 }\nfn f(x: int) -> int { return @only(x) } fn main() -> int { return 0 }";
    let lazy = compile(forced).unwrap_err();
    let eager = SinglePassCompiler::new(forced, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title));
}

#[test]
fn integer_cast_runtime_proof_through_unary_and_binary_operators() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for value in ["x + 1", "1 + @inner(x)", "(@inner(x) * 2) + x", "-@inner(x)", "~x", "x & 255", "x | 1", "x ^ 1", "x << 1", "x >> 1", "x /? 2", "@select(true, 1, @inner(x)) + x"] {
        for cast in ["int_cast", "truncate"] {
            let expr = format!("@{cast}(u8, {value})");
            let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
            let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
            let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(sir(&lazy), sir(&eager), "{expr}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn integer_cast_runtime_proof_through_select_preserves_branch_folding() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 2 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for value in ["@select(b, 1, 2)", "@select(true, @inner(x), 1)", "@select(false, 1, @inner(x))", "@select(b, @inner(x), x + 1)"] {
        let src = format!("{defs}fn f(x: int, b: bool) -> int {{ return @outer(@truncate(u8, {value})) }} fn main() -> int {{ return f(3, true) }}");
        let unused = compile(&src.replace("return f(3, true)", "return 0")).unwrap_or_else(|e| panic!("{value}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{value}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{value}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{value}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
    for value in ["@select(true, 1, @inner(x))", "@select(false, @inner(x), 1)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@int_cast(int, {value})) }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).unwrap().funcs.iter().any(|f| f.name == "f"), "{value}");
    }
}

#[test]
fn grouped_type_queries_accept_nested_existing_typed_calls_lazily() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int, y: int) -> int { return x + y }\nfn seed(x: int) -> int { return @outer(x, @inner(x)) } ";
    for expr in ["@size_of((@inner(x)))", "@bit_size_of((@inner(x)))", "@align_of((@inner(x)))", "@outer(x, @size_of((@inner(x))))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
    for expr in ["@is_int((@inner(x)))", "@is_bool((@inner(x)))"] {
        let src = format!("{defs}fn f(x: int) -> bool {{ return {expr} }} fn main() -> int {{ if f(3) {{ return 1 }} return 0 }}");
        let unused = compile(&src.replace("if f(3) { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{expr}");
    }
}

#[test]
fn grouped_typed_queries_keep_first_use_folding_and_type_ambiguity_eager() {
    let first = "@fn inner(x: int) -> int { return x + 1 }\nfn f(x: int) -> int { return @size_of((@inner(x))) } fn inspect() -> bool { return @has_fn(\"__user_at_fn__inner\") } fn main() -> int { if inspect() { return 1 } return 0 }";
    let lazy = compile(first).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(first, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    assert_eq!(run(&lazy), run(&eager));
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn seed(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@outer(@size_of((@inner(x))))", "@size_of((@inner(1)))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        let p = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(p.funcs.iter().any(|f| f.name == "f"), "{expr}");
    }
    let src = format!("{defs}fn f(x: int) -> int {{ return @size_of(@inner(x)) }} fn main() -> int {{ return 0 }}");
    let lazy = compile(&src).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(sir(&lazy), sir(&eager));
}

#[test]
fn grouped_type_query_typed_call_diagnostics_are_preserved() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\nfn seed(x: int) -> int { return @inner(x) } ";
    for (expr, ty, call) in [("@array_len((@inner(x)))", "int", "f(3)"), ("@size_of((@inner(x)))", "bool", "f(true)")] {
        let src = format!("{defs}fn f(x: {ty}) -> int {{ return {expr} }} fn main() -> int {{ return {call} }}");
        let unused = compile(&src.replace(&format!("return {call}"), "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title), "{expr}");
    }
}

#[test]
fn integer_cast_operator_proof_handles_bool_float_and_string_comparisons() {
    let defs = "@fn outer(x: int) -> int { return x + 1 }\nfn seed(x: int) -> int { return @outer(x) } ";
    for (ty, expr, arg) in [("bool", "not x", "true"), ("bool", "x and true", "true"), ("bool", "x or false", "true"), ("float", "x > 0.0", "2.0"), ("str", "x == \"abc\"", "\"abc\"")] {
        let src = format!("{defs}fn f(x: {ty}) -> int {{ return @outer(@int_cast(int, {expr})) }} fn main() -> int {{ return f({arg}) }}");
        let unused = compile(&src.replace(&format!("return f({arg})"), "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        if ty != "str" { assert_eq!(sir(&lazy), sir(&eager), "{expr}"); }
        let lazy_check = golda::sir_verify::verify_program(&lazy).map_err(|e| e.code);
        let eager_check = golda::sir_verify::verify_program(&eager).map_err(|e| e.code);
        assert_eq!(lazy_check, eager_check, "{expr}");
    }
}

#[test]
fn grouped_typed_queries_cover_scalar_predicates_and_bounds() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\nfn seed(x: int) -> int { return @inner(x) } ";
    for name in ["is_int", "is_signed", "is_unsigned", "is_float", "is_bool", "is_str", "is_array", "is_slice", "is_struct", "is_enum", "is_linear"] {
        let src = format!("{defs}fn f(x: int) -> bool {{ return @{name}((@inner(x))) }} fn main() -> int {{ if f(3) {{ return 1 }} return 0 }}");
        let unused = compile(&src.replace("if f(3) { return 1 } return 0", "return 0")).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{name}");
    }
    for name in ["min_val", "max_val"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @{name}((@inner(x))) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{name}");
    }
}

#[test]
fn integer_cast_runtime_proof_through_all_existing_v10_helpers() {
    for (name, seed, expr, bool_result) in [
        ("ascii_class", "@ascii_class(x)", "@ascii_class(@inner(x))", false),
        ("utf8_seq_len", "@utf8_seq_len(x)", "@utf8_seq_len(@inner(x))", false),
        ("bitset_set", "@bitset_set(x, 2)", "@bitset_set(@inner(x), 2)", false),
        ("bitset_clear", "@bitset_clear(x, 2)", "@bitset_clear(@inner(x), 2)", false),
        ("bitset_has", "@bitset_has(x, 2)", "@bitset_has(@inner(x), 2)", true),
        ("bitset_next", "@bitset_next(x)", "@bitset_next(@inner(x))", false),
        ("align_up", "@align_up(x, 4)", "@align_up(@inner(x), 4)", false),
        ("align_down", "@align_down(x, 4)", "@align_down(@inner(x), 4)", false),
        ("is_power_of_two", "@is_power_of_two(x)", "@is_power_of_two(@inner(x))", true),
        ("zigzag_encode", "@zigzag_encode(x)", "@zigzag_encode(@inner(x))", false),
        ("zigzag_decode", "@zigzag_decode(x)", "@zigzag_decode(@inner(x))", false),
        ("uleb128_len", "@uleb128_len(x)", "@uleb128_len(@inner(x))", false),
        ("x86_rex", "@x86_rex(x, 0, 1, 0)", "@x86_rex(@inner(x), 0, 1, 0)", false),
        ("x86_modrm", "@x86_modrm(x, 1, 2)", "@x86_modrm(@inner(x), 1, 2)", false),
        ("x86_sib", "@x86_sib(x, 1, 2)", "@x86_sib(@inner(x), 1, 2)", false),
        ("x86_rel32", "@x86_rel32(x, 2)", "@x86_rel32(@inner(x), 2)", false),
        ("arm64_add_imm", "@arm64_add_imm(x, 1, 2, 3)", "@arm64_add_imm(@inner(x), 1, 2, 3)", false),
        ("rv64_itype", "@rv64_itype(x, 1, 2, 3, 4)", "@rv64_itype(@inner(x), 1, 2, 3, 4)", false),
        ("pack_u16_le", "@pack_u16_le(x, 2)", "@pack_u16_le(@inner(x), 2)", false),
        ("pack_u32_le", "@pack_u32_le(x, 1, 2, 3)", "@pack_u32_le(@inner(x), 1, 2, 3)", false),
        ("pack_u64_le", "@pack_u64_le(x, 2)", "@pack_u64_le(@inner(x), 2)", false),
        ("hash_combine", "@hash_combine(x, 2)", "@hash_combine(@inner(x), 2)", false),
    ] {
        let seed_ty = if bool_result { "bool" } else { "int" };
        let defs = format!("@fn inner(x: int) -> int {{ return x + 1 }}\n@fn outer(x: int) -> int {{ return x + 1 }}\nfn first(x: int) -> int {{ return @outer(@inner(x)) }} fn seed(x: int) -> {seed_ty} {{ return {seed} }} ");
        for cast in ["int_cast", "truncate"] {
            let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@{cast}(int, {expr})) }} fn main() -> int {{ return f(3) }}");
            let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{name} {cast}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name} {cast}");
            let lazy = compile(&src).unwrap_or_else(|e| panic!("{name} {cast}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(body(&lazy), body(&eager), "{name} {cast}");
            let check = |p: &golda::ast::CompiledProgram| golda::sir_verify::verify_program(p).map_err(|e| e.code);
            assert_eq!(check(&lazy), check(&eager), "{name} {cast}");
            if !bool_result {
                for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
                    for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                        golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{name} {cast} {target:?} {tier:?}: {} {}", e.code, e.title));
                    }
                }
            }
        }
    }
}

#[test]
fn integer_cast_runtime_proof_through_audited_numeric_intrinsics() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@rotl(@inner(x), 1)", "@rotr(1, @inner(x))", "@min(@inner(x), 5)", "@max(5, @inner(x))", "@sat_add(@inner(x), 1)", "@sat_sub(5, @inner(x))", "@wrap_add(@inner(x), 1)", "@wrap_sub(5, @inner(x))", "@wrap_mul(@inner(x), 2)", "@div_trunc(@inner(x), 2)", "@div_floor(@inner(x), 2)", "@div_exact(@inner(x), 2)", "@mod_floor(@inner(x), 2)", "@clamp(@inner(x), 0, 5)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@int_cast(u8, {expr})) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn integer_cast_runtime_proof_through_float_intrinsics() {
    let defs = "@fn inner(x: float) -> float { return x + 1.0 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: float, y: int) -> int { @inner(x); return @outer(y) } ";
    for expr in ["@sqrt(@inner(x))", "@fma(@inner(x), 2.0, 1.0)", "@fma(1.0, 2.0, @inner(x))"] {
        let src = format!("{defs}fn f(x: float) -> int {{ return @outer(@truncate(int, {expr})) }} fn main() -> int {{ return f(3.0) }}");
        let unused = compile(&src.replace("return f(3.0)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
        golda::sir_verify::verify_program(&lazy).unwrap();
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn integer_cast_generated_intrinsic_first_use_keeps_visibility_for_all_helpers() {
    for (name, expr) in [
        ("ascii_class", "@ascii_class(@inner(x))"), ("utf8_seq_len", "@utf8_seq_len(@inner(x))"),
        ("bitset_set", "@bitset_set(@inner(x), 2)"), ("bitset_clear", "@bitset_clear(@inner(x), 2)"),
        ("bitset_has", "@bitset_has(@inner(x), 2)"), ("bitset_next", "@bitset_next(@inner(x))"),
        ("align_up", "@align_up(@inner(x), 4)"), ("align_down", "@align_down(@inner(x), 4)"),
        ("is_power_of_two", "@is_power_of_two(@inner(x))"), ("zigzag_encode", "@zigzag_encode(@inner(x))"),
        ("zigzag_decode", "@zigzag_decode(@inner(x))"), ("uleb128_len", "@uleb128_len(@inner(x))"),
        ("x86_rex", "@x86_rex(@inner(x), 0, 1, 0)"), ("x86_modrm", "@x86_modrm(@inner(x), 1, 2)"),
        ("x86_sib", "@x86_sib(@inner(x), 1, 2)"), ("x86_rel32", "@x86_rel32(@inner(x), 2)"),
        ("arm64_add_imm", "@arm64_add_imm(@inner(x), 1, 2, 3)"), ("rv64_itype", "@rv64_itype(@inner(x), 1, 2, 3, 4)"),
        ("pack_u16_le", "@pack_u16_le(@inner(x), 2)"), ("pack_u32_le", "@pack_u32_le(@inner(x), 1, 2, 3)"),
        ("pack_u64_le", "@pack_u64_le(@inner(x), 2)"), ("hash_combine", "@hash_combine(@inner(x), 2)"),
    ] {
        let defs = format!("@fn inner(x: int) -> int {{ return x + 1 }}\n@fn outer(x: int) -> int {{ return x + 1 }}\nfn first(x: int) -> int {{ return @outer(@inner(x)) }} fn before() -> bool {{ return @has_fn(\"__golda_mega_{name}\") }} fn f(x: int) -> int {{ return @outer(@int_cast(int, {expr})) }} fn after() -> bool {{ return @has_fn(\"__golda_mega_{name}\") }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        assert!(unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        let src = format!("{defs}fn main() -> int {{ if before() {{ return 99 }} if after() {{ return 1 }} return 0 }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram, q: &str| golda::reference_eval::evaluate(p, q, &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy, "before"), golda::reference_eval::Value::Bool(false), "{name}");
        assert_eq!(run(&lazy, "after"), golda::reference_eval::Value::Bool(true), "{name}");
        for q in ["before", "after"] { assert_eq!(run(&lazy, q), run(&eager, q), "{name}"); }
    }
}

#[test]
fn integer_cast_helpers_preserve_folded_inputs_and_user_symbol_collision() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } fn seed(x: int) -> int { return @pack_u16_le(x, 2) } ";
    let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@int_cast(int, @pack_u16_le(@select(true, 1, @inner(x)), 2))) }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__outer_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    assert_eq!(run(&lazy), run(&eager));
    let src = "fn __golda_mega_utf8_seq_len(x: int) -> int { return x + 77 } @fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } fn seed(x: int) -> int { return @utf8_seq_len(x) } fn f(x: int) -> int { return @outer(@truncate(int, @utf8_seq_len(@inner(x)))) } macro __golda_mega_utf8_seq_len(x) => 0\nfn main() -> int { return f(3) }";
    let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let args = [golda::reference_eval::Value::Int(3)];
    let eval = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &args, &mut 1000).unwrap();
    assert_eq!(eval(&lazy), eval(&eager));
    assert_eq!(eval(&lazy), golda::reference_eval::Value::Int(82));
}

#[test]
fn integer_cast_runtime_proof_through_overflow_intrinsics_matches_eager() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for name in ["overflow_add", "overflow_sub", "overflow_mul"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@int_cast(int, @{name}(@inner(x), 2))) }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{name}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{name}");
        let check = |p: &golda::ast::CompiledProgram| golda::sir_verify::verify_program(p).map_err(|e| e.code);
        assert_eq!(check(&lazy), check(&eager), "{name}");
    }
}

#[test]
fn integer_cast_comptime_only_intrinsics_never_prove_runtime() {
    let defs = "@fn inner(x: float) -> float { return x + 1.0 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: float, y: int) -> int { @inner(x); return @outer(y) } ";
    let src = format!("{defs}fn f(x: float) -> int {{ return @outer(@int_cast(int, @ulp_bound(@inner(x)))) }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__outer_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
    let lazy = compile(&src).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
    assert_eq!(run(&lazy), run(&eager));
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@comptime_eval(@inner(x))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@int_cast(int, {expr})) }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title), "{expr}");
    }
}

#[test]
fn multiply_high_runtime_proof_preserves_nested_typed_and_folding_behavior() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for name in ["mul_hi64", "umul_hi64"] {
        for expr in [format!("@{name}(@inner(x), 2)"), format!("@int_cast(u8, @{name}(2, @inner(x)))")] {
            let src = format!("{defs}fn f(x: int) -> int {{ return @outer({expr}) }} fn main() -> int {{ return f(3) }}");
            let unused = compile(&src.replace("return f(3)", "return 0")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
            let lazy = compile(&src).unwrap();
            let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(body(&lazy), body(&eager), "{expr}");
            golda::sir_verify::verify_program(&lazy).unwrap();
            for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
                for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                    golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
                }
            }
        }
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@int_cast(int, @{name}(@select(true, 1, @inner(x)), 2))) }} fn inspect() -> bool {{ return @has_fn(\"__user_at_fn__outer_1\") }} fn main() -> int {{ if inspect() {{ return 1 }} return 0 }}");
        let lazy = compile(&src).unwrap();
        assert!(lazy.funcs.iter().any(|f| f.name == "f"), "{name}");
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "inspect", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(true));
        assert_eq!(run(&lazy), run(&eager));
    }
}

#[test]
fn multiply_high_wrong_arity_and_comptime_errors_remain_eager() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn first(x: int) -> int { return @outer(@inner(x)) } ";
    for expr in ["@mul_hi64(@inner(x))", "@umul_hi64(@inner(x), 1, 2)", "@mul_hi64(@inner(1), true)"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return @outer(@int_cast(int, {expr})) }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title), "{expr}");
    }
}

#[test]
fn typed_nested_intrinsic_invalid_syntax_and_arity_match_eager_on_targets() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn seed(x: int) -> int { return @outer(@inner(x)) } fn generated(x: int) -> int { return @pack_u16_le(x, 1) } ";
    for expr in ["@outer(@int_cast(int, @max(@inner(x), )))", "@outer(@int_cast(int, @mul_hi64(@inner(x))))", "@outer(@truncate(int, @pack_u16_le(@inner(x))))", "@outer(@int_cast(int, @select(true, @inner(x))))", "@size_of((@inner(x) + ))"] {
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_err();
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap_err();
            assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title), "{expr} {target:?}");
        }
    }
}

#[test]
fn typed_nested_intrinsic_semantic_errors_delay_with_source_spans_on_targets() {
    let defs = "@fn inner(x: int) -> int { return x + 1 }\n@fn outer(x: int) -> int { return x + 1 }\nfn seed(x: int) -> int { return @outer(@inner(x)) } fn generated(x: int) -> int { return @pack_u16_le(x, 1) } ";
    for (expr, parameter, call) in [
        ("@outer(@int_cast(int, @max(@inner(x), 1)))", "bool", "true"),
        ("@outer(@truncate(int, @pack_u16_le(@inner(x), 1)))", "bool", "true"),
        ("@outer(@int_cast(bool, @mul_hi64(@inner(x), 1)))", "int", "3"),
        ("@size_of((@inner(x)))", "bool", "true"),
    ] {
        let src = format!("{defs}fn f(x: {parameter}) -> int {{ return {expr} }} fn main() -> int {{ return f({call}) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused_src = src.replace(&format!("return f({call})"), "return 0");
            let unused = SinglePassCompiler::new(&unused_src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{expr} {target:?}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr} {target:?}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_err();
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap_err();
            assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title), "{expr} {target:?}");
        }
    }
}

#[test]
fn typed_nested_cast_and_helper_depth_falls_back_without_losing_e0801() {
    let defs = "@fn work(x: int, y: int) -> int { return x + y }\nfn seed(x: int) -> int { return @work(x, 1) } fn generated(x: int) -> int { return @pack_u16_le(x, 1) } ";
    for (depth, must_fail) in [(4usize, false), (17, true)] {
        let mut expr = "1".to_string();
        for _ in 0..depth { expr = format!("@work(x, @int_cast(int, @pack_u16_le(@max({expr}, x), 0)))"); }
        let src = format!("{defs}fn f(x: int) -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            if must_fail {
                let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap_err();
                let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_err();
                assert_eq!(lazy.code, "E0801", "{depth} {target:?}");
                assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{depth} {target:?}");
            } else {
                let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{depth} {target:?}: {} {}", e.code, e.title));
                assert!(!lazy.funcs.iter().any(|f| f.name == "f"), "{depth} {target:?}");
            }
        }
    }
}

#[test]
fn variant_metadata_literal_queries_are_lazy_and_match_eager() {
    let defs = "enum Color { Red, Blue } enum Event { Empty, Number(int) } ";
    for (expr, ty) in [
        ("@variant_name_at(Color, 1)", "str"), ("@variant_name_at(Color, \"Red\")", "str"),
        ("@variant_arity(Color, 0)", "int"), ("@variant_arity(Event, \"Number\")", "int"),
        ("@variant_name_at(Event, 0)", "str"), ("@variant_arity(Event, 1)", "int"),
    ] {
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let source = format!("{defs}fn f() -> {ty} {{ return {expr} }} fn main() -> int {{ return 0 }}");
            let lazy = SinglePassCompiler::new(&source, target).compile_unoptimized().unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
            assert!(!lazy.funcs.iter().any(|f| f.name == "f"), "{expr}");
            let used = source.replace("return 0 }", "f(); return 0 }");
            let lazy = SinglePassCompiler::new(&used, target).compile_unoptimized().unwrap();
            let eager = SinglePassCompiler::new(&used, target).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| {
                let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
                for (id, value) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({id})"), &format!("String({value:?})")); }
                text
            };
            assert_eq!(body(&lazy), body(&eager), "{expr}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn futamura_specialization_query_for_known_function_is_lazy() {
    for arg in ["seed", "\"seed\""] {
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let source = format!("fn seed(x: int) -> int {{ return x }} fn f() -> bool {{ return @is_futamura_specialized({arg}) }} fn main() -> int {{ return 0 }}");
            let lazy = SinglePassCompiler::new(&source, target).compile_unoptimized().unwrap();
            assert!(!lazy.funcs.iter().any(|f| f.name == "f"));
            let used = source.replace("return 0 }", "f(); return 0 }");
            let lazy = SinglePassCompiler::new(&used, target).compile_unoptimized().unwrap();
            let eager = SinglePassCompiler::new(&used, target).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(body(&lazy), body(&eager));
        }
    }
    let unknown = "fn f() -> bool { return @is_futamura_specialized(later) } fn later() -> int { return 0 } fn main() -> int { return 0 }";
    let p = compile(unknown).unwrap();
    assert!(p.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn reflection_constant_selector_expressions_are_lazy() {
    let defs = "struct Pair { a: int, b: bool } enum Color { Red, Blue } ";
    for (expr, ty) in [
        ("@has_field(Pair, (\"b\"))", "bool"),
        ("@field_offset(Pair, (\"b\"))", "int"),
        ("@field_name(Pair, 1 - 1)", "str"),
        ("@field_type_name(Pair, (\"a\"))", "str"),
        ("@has_variant(Color, (\"Blue\"))", "bool"),
        ("@enum_name(Color, 1 + 0)", "str"),
        ("@variant_name_at(Color, (1))", "str"),
        ("@variant_arity(Color, 1 - 1)", "int"),
    ] {
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let source = format!("{defs}fn f() -> {ty} {{ return {expr} }} fn main() -> int {{ return 0 }}");
            let lazy = SinglePassCompiler::new(&source, target).compile_unoptimized().unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
            assert!(!lazy.funcs.iter().any(|f| f.name == "f"), "{expr}");
            let used = source.replace("return 0 }", "f(); return 0 }");
            let lazy = SinglePassCompiler::new(&used, target).compile_unoptimized().unwrap();
            let eager = SinglePassCompiler::new(&used, target).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| {
                let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
                for (id, value) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({id})"), &format!("String({value:?})")); }
                text
            };
            assert_eq!(body(&lazy), body(&eager), "{expr}");
        }
    }
}

#[test]
fn variant_metadata_preserves_definition_type_and_errors() {
    let src = "enum Color { Red, Blue } fn f() -> int { return @variant_arity(Color, 1) } fn invoke[Color](x: Color) -> int { return f() } fn main() -> int { return invoke::[int](1) }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy: {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let f = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(f(&lazy), f(&eager));
    for expr in ["@variant_arity(Color, 99)", "@variant_name_at(Color, \"missing\")"] {
        let ty = if expr.contains("name_at") { "str" } else { "int" };
        let src = format!("enum Color {{ Red, Blue }} fn f() -> {ty} {{ return {expr} }} fn main() -> int {{ f(); return 0 }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_err();
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap_err();
            assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
        }
    }
    let malformed = "enum Color { Red } fn f() -> int { return @variant_arity(Color, (1 + )) } fn main() -> int { return 0 }";
    assert!(compile(malformed).is_err());
    let unknown = "fn f() -> int { return @variant_arity(Later, 0) } enum Later { X } fn main() -> int { return 0 }";
    assert!(compile(unknown).is_err());
}

#[test]
fn new_reflection_queries_in_templates_and_tiers() {
    let defs = "enum Event { Empty, Number(int) } fn seed(x: int) -> int { return x } @fn meta() => @variant_arity(Event, 1) + @select(@is_futamura_specialized(seed), 3, 0)\nfn f() -> int { return @meta() + @size_of((@variant_arity(Event, 0))) } ";
    let src = format!("{defs} fn main() -> int {{ return f() - 9 }}");
    let unused = compile(&src.replace("return f() - 9", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), run(&eager));
        assert_eq!(run(&lazy), golda::reference_eval::Value::Int(9));
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn computed_type_intrinsics_are_lazy_with_literal_inputs() {
    let defs = "struct Pair { a: int, b: bool } ";
    for (name, expr) in [
        ("IntFitting", "@bit_size_of(@IntFitting(0, 255))"),
        ("UnsignedInt", "@bit_size_of(@UnsignedInt(9))"),
        ("SignedInt", "@bit_size_of(@SignedInt(12))"),
        ("TypeOf", "@size_of(@TypeOf(123))"),
        ("ElemType", "@size_of(@ElemType([int; 4]))"),
        ("FieldType", "@size_of(@FieldType(Pair, \"a\"))"),
        ("SelectType", "@size_of(@SelectType(true, int, bool))"),
    ] {
        let src = format!("{defs} fn f() -> int {{ return {expr} }} fn main() -> int {{ return f() }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = src.replace("return f()", "return 0");
            let lazy_unused = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
            assert!(!lazy_unused.funcs.iter().any(|f| f.name == "f"), "{name}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(body(&lazy), body(&eager), "{name}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn aggregate_value_and_trait_intrinsics_are_lazy_in_bounded_forms() {
    for (name, defs, body) in [
        ("splat", "", "let a = @splat(3, 5); return @array_len((a))"),
        ("bake_table", "pure fn gen(x: int[0..10]) -> int { return x + 1 } ", "let a = @bake_table(3, gen); return @array_len((a))"),
        ("variant_tag", "enum Color { Red, Blue } ", "return @variant_tag(Color::Blue)"),
        ("field_get", "struct Pair { x: int } fn make() -> Pair { return new Pair { x: 9 } } ", "return @field_get(make(), \"x\")"),
        ("implements", "", "return @select(@implements(int, Eq), 1, 0)"),
    ] {
        let src = format!("{defs} fn f() -> int {{ {body} }} fn main() -> int {{ return f() }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = src.replace("return f()", "return 0");
            let program = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
            assert!(!program.funcs.iter().any(|f| f.name == "f"), "{name}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{name}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(body(&lazy), body(&eager), "{name}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn computed_types_and_special_intrinsics_have_conservative_fallback() {
    for expr in ["@size_of(@UnsignedInt())", "@size_of(@IntFitting(1, ))", "@size_of(@ElemType([int; ]))", "@variant_tag(Color::)"] {
        let src = format!("enum Color {{ Red }} fn f() -> int {{ return {expr} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{expr}");
    }
    let forward = "fn f() -> int { return @field_get(later(), \"x\") } struct Pair { x: int } fn later() -> Pair { return new Pair { x: 1 } } fn main() -> int { return 0 }";
    assert!(compile(forward).is_err());
}

#[test]
fn computed_type_diagnostics_and_generic_context_match_eager() {
    for expr in ["@size_of(@UnsignedInt(0))", "@size_of(@SignedInt(65))", "@size_of(@IntFitting(5, 1))", "@size_of(@ElemType(int))", "@size_of(@FieldType(Pair, \"missing\"))", "@size_of(@SelectType(1, int, bool))"] {
        let src = format!("struct Pair {{ a: int }} fn f() -> int {{ return {expr} }} fn main() -> int {{ return f() }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = src.replace("return f()", "return 0");
            let p = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
            assert!(!p.funcs.iter().any(|f| f.name == "f"), "{expr}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_err();
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap_err();
            assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title), "{expr}");
        }
    }
    let src = "struct Pair { a: int } fn f() -> int { return @size_of(@FieldType(Pair, \"a\")) } fn invoke[Pair](x: Pair) -> int { return f() } fn main() -> int { return invoke::[bool](true) }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
    assert_eq!(run(&lazy), run(&eager));
    assert_eq!(run(&lazy), golda::reference_eval::Value::Int(8));
}

#[test]
fn computed_type_nesting_and_special_fallbacks_are_bounded() {
    let build = |n| {
        let mut t = "int".to_string();
        for _ in 0..n { t = format!("@SelectType(true, {t}, int)"); }
        format!("fn f() -> int {{ return @size_of({t}) }} fn main() -> int {{ return 0 }}")
    };
    assert!(!compile(&build(4)).unwrap().funcs.iter().any(|f| f.name == "f"));
    let deep = build(17);
    let lazy = compile(&deep).unwrap_err();
    let eager = SinglePassCompiler::new(&deep, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    // CTFE generator has a dependency: it must remain eager, not acquire a
    // definition that becomes available only after the declaration of f.
    let src = "pure fn later(x: int) -> int; pure fn gen(x: int[0..10]) -> int { return later(x) } fn f() -> int { let a = @bake_table(3, gen); return @array_len((a)) } pure fn later(x: int) -> int { return x } fn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn twelve_new_intrinsic_forms_compile_for_targets_and_tiers() {
    let cases = [
        ("", "@bit_size_of(@IntFitting(0, 255))"),
        ("", "@bit_size_of(@UnsignedInt(9))"),
        ("", "@bit_size_of(@SignedInt(12))"),
        ("", "@size_of(@TypeOf(1))"),
        ("", "@size_of(@ElemType([int; 4]))"),
        ("struct Pair { a: int } ", "@size_of(@FieldType(Pair, \"a\"))"),
        ("", "@size_of(@SelectType(true, int, bool))"),
        ("", "@select(@implements(int, Eq), 1, 0)"),
        ("enum Color { Red, Blue } ", "@variant_tag(Color::Blue)"),
        ("struct Pair { x: int } fn make() -> Pair { return new Pair { x: 9 } } ", "@field_get(make(), \"x\")"),
    ];
    for (defs, expr) in cases {
        let src = format!("{defs}fn f() -> int {{ return {expr} }} fn main() -> int {{ return f() }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{expr} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
    for (defs, init) in [("", "@splat(3, 5)"), ("pure fn gen(x: int[0..10]) -> int { return x + 1 } ", "@bake_table(3, gen)")] {
        let src = format!("{defs}fn f() -> int {{ let a = {init}; return @array_len((a)) }} fn main() -> int {{ return f() }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
                golda::compile_source_with_options(&src, target, Default::default(), tier, None).unwrap_or_else(|e| panic!("{init} {target:?} {tier:?}: {} {}", e.code, e.title));
            }
        }
    }
}

#[test]
fn new_intrinsics_in_template_name_positions_do_not_change_expansion() {
    for src in [
        "struct Pair { a: int } @fn size(Pair) => @size_of(@FieldType(Pair, \"a\"))\nfn f() -> int { return @size(Pair) } fn main() -> int { return 0 }",
        "enum Color { Red } @fn tag(Color) => @variant_tag(Color::Red)\nfn f() -> int { return @tag(Color) } fn main() -> int { return 0 }",
    ] {
        let lazy = compile(src).unwrap_err();
        let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
}

#[test]
fn deferred_implements_uses_declaration_time_impl_set() {
    let src = "trait Marker { fn mark(self) -> int } fn f() -> bool { return @implements(int, Marker) } impl Marker for int { fn mark(self) -> int { return self } } fn main() -> int { if f() { return 1 } return 0 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = src.replace("if f() { return 1 } return 0", "return 0");
        let p = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        assert!(!p.funcs.iter().any(|f| f.name == "f"));
        let lazy = SinglePassCompiler::new(src, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let run = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "f", &[], &mut 1000).unwrap();
        assert_eq!(run(&lazy), golda::reference_eval::Value::Bool(false));
        assert_eq!(run(&lazy), run(&eager));
    }
}

#[test]
fn computed_type_casts_and_templates_keep_bindings() {
    let cases = [
        "fn f(x: int) -> int { return @int_cast(@UnsignedInt(8), x) }",
        "fn f(x: int) -> int { return @truncate(@SignedInt(8), x) }",
        "@fn bits() => @bit_size_of(@UnsignedInt(9))\nfn f(x: int) -> int { return @bits() + x }",
        "@fn count() => @size_of(@ElemType([int; 3]))\nfn f(x: int) -> int { return @count() + x }",
    ];
    for defs in cases {
        let src = format!("{defs} fn main() -> int {{ return f(3) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let p = SinglePassCompiler::new(&src.replace("return f(3)", "return 0"), target).compile_unoptimized().unwrap();
            assert!(!p.funcs.iter().any(|f| f.name == "f"), "{defs}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{defs}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(body(&lazy), body(&eager), "{defs}");
        }
    }
}

#[test]
fn special_intrinsic_errors_match_eager_when_materialized() {
    for (defs, body) in [
        ("", "let a = @splat(0, 5); return @array_len((a))"),
        ("pure fn gen(x: int[0..10]) -> int { return x + 1 } ", "let a = @bake_table(0, gen); return @array_len((a))"),
        ("struct Pair { x: int } fn make() -> Pair { return new Pair { x: 9 } } ", "return @field_get(make(), \"missing\")"),
    ] {
        let src = format!("{defs}fn f() -> int {{ {body} }} fn main() -> int {{ return f() }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let p = SinglePassCompiler::new(&src.replace("return f()", "return 0"), target).compile_unoptimized().unwrap();
            assert!(!p.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_err();
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap_err();
            assert_eq!((lazy.code, lazy.span.start, lazy.span.end, lazy.title), (eager.code, eager.span.start, eager.span.end, eager.title), "{body}");
        }
    }
}

#[test]
fn local_array_index_and_struct_field_access_are_deferred() {
    let cases = [
        ("", "let a = @splat(3, x); return a[1]", 7),
        ("const I = 1; ", "let a = @splat(3, x); let z = a[I]; return z", 7),
        ("struct Pair { a: int, b: int } fn make() -> Pair { return new Pair { a: 7, b: 3 } } ", "let p = make(); return p.a + p.b", 10),
        ("struct Pair { a: int } fn make() -> Pair { return new Pair { a: 7 } } ", "let p = make(); let z = p.a; return z", 7),
    ];
    for (defs, body, _) in cases {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(7) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = src.replace("return f(7)", "return 0");
            let p = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            assert!(!p.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let code = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(code(&lazy), code(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn local_aggregate_postfix_preserves_bindings_and_diagnostics() {
    let src = "const I = 1; fn f(x: int) -> int { let a = @splat(3, x); return a[I] } const I = 99; fn main() -> int { return f(7) }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let code = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(code(&lazy), code(&eager));
    for body in ["let a = @splat(2, x); return a[4]", "let i = true; let a = @splat(2, x); return a[i]"] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(3) }}");
        let unused = compile(&src.replace("return f(3)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
    for body in ["let a = @splat(2, x); return a[]", "let a = @splat(2, x); return a[1", "let a = @splat(2, x); return a."] {
        assert!(compile(&format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}")).is_err(), "{body}");
    }
}

#[test]
fn local_struct_construction_with_captured_expressions_is_deferred() {
    let defs = "struct Pair { a: int, b: int } const C = 3; fn increment(x: int) -> int { return x + 1 } ";
    for body in ["let p = new Pair { a: x, b: C }; return p.a + p.b", "let p = new Pair { a: increment(x), b: x + C }; let z = p.a; return z + p.b"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 99; fn main() -> int {{ return f(4) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = SinglePassCompiler::new(&src.replace("return f(4)", "return 0"), target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let body_sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(body_sir(&lazy), body_sir(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn local_struct_construction_errors_keep_syntax_and_spans() {
    for body in ["let p = new Pair { a: x }; return 0", "let p = new Pair { a: true, b: 1 }; return 0"] {
        let src = format!("struct Pair {{ a: int, b: int }} fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(1) }}");
        let unused = compile(&src.replace("return f(1)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
    for body in ["let p = new Pair { a: }; return 0", "let p = new Pair { a x }; return 0"] {
        assert!(compile(&format!("struct Pair {{ a: int }} fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}")).is_err());
    }
}

#[test]
fn plain_struct_signatures_are_materialized_on_call() {
    let defs = "struct Pair { a: int, b: int } fn sum(p: Pair) -> int { return p.a + p.b } fn make() -> Pair { return new Pair { a: 4, b: 7 } } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = format!("{defs}fn main() -> int {{ return 0 }}");
        let p = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        assert!(!p.funcs.iter().any(|f| f.name == "sum" || f.name == "make"));
        let used = format!("{defs}fn main() -> int {{ return sum(make()) }}");
        let lazy = SinglePassCompiler::new(&used, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&used, target).with_test_mode(None).compile_unoptimized().unwrap();
        for name in ["sum", "make"] {
            let f = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == name).unwrap());
            assert_eq!(f(&lazy), f(&eager), "{name} {target:?}");
        }
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn plain_struct_signature_captures_definition_time_type() {
    let src = "struct Pair { a: int } fn get(p: Pair) -> int { return p.a } fn caller[Pair](x: Pair) -> int { return get(new Pair { a: 7 }) } fn main() -> int { return caller::[bool](true) }";
    // The generic caller's own `new Pair` has different meaning; test the
    // callee through a wrapper with the collision in scope instead.
    let src = src.replace("return get(new Pair { a: 7 })", "return get(make())");
    let src = src.replace("fn caller[Pair]", "fn make() -> Pair { return new Pair { a: 7 } } fn caller[Pair]");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_or_else(|e| panic!("eager {} {}", e.code, e.title));
    let f = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "get").unwrap());
    assert_eq!(f(&lazy), f(&eager));
}

#[test]
fn nested_calls_with_plain_struct_abi_are_deferred_transitively() {
    let defs = "struct Pair { a: int, b: int } fn make(x: int) -> Pair { return new Pair { a: x, b: x + 1 } } fn sum(p: Pair) -> int { return p.a + p.b } fn f(x: int) -> int { return sum(make(x)) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = format!("{defs}fn main() -> int {{ return 0 }}");
        let p = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        for n in ["make", "sum", "f"] { assert!(!p.funcs.iter().any(|f| f.name == n), "{n}"); }
        let src = format!("{defs}fn main() -> int {{ return f(3) }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        for n in ["make", "sum", "f"] {
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == n).unwrap().body);
            assert_eq!(sir(&lazy), sir(&eager), "{n}");
        }
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn plain_array_parameters_materialize_only_when_called() {
    let defs = "fn second(a: [int; 3]) -> int { return a[1] } fn outer(x: int) -> int { let a = @splat(3, x); return second(a) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = format!("{defs}fn main() -> int {{ return 0 }}");
        let p = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        for n in ["second", "outer"] { assert!(!p.funcs.iter().any(|f| f.name == n), "{n}"); }
        let src = format!("{defs}fn main() -> int {{ return outer(5) }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        for n in ["second", "outer"] {
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == n).unwrap());
            assert_eq!(sir(&lazy), sir(&eager), "{n}");
        }
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn plain_array_parameter_invalid_index_and_resource_fallbacks() {
    let src = "fn invalid(a: [int; 3]) -> int { return a[4] } fn main() -> int { let a = @splat(3, 5); return invalid(a) }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn local_array_literals_and_repeats_are_deferred() {
    let defs = "const C = 4; fn increment(x: int) -> int { return x + 1 } ";
    for body in ["let a = [x, x + C, increment(x)]; return a[1]", "let a = [x; 3]; return a[2]", "let a = [1, 2, 3,]; return a[0]"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} const C = 99; fn main() -> int {{ return f(5) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let p = SinglePassCompiler::new(&src.replace("return f(5)", "return 0"), target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            assert!(!p.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(sir(&lazy), sir(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn array_literal_errors_keep_eager_syntax_and_semantics() {
    for body in ["let a = [x, true]; return a[0]", "let a = [x; 0]; return 0"] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(1) }}");
        let unused = compile(&src.replace("return f(1)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
    for body in ["let a = [x, ]; return a[]", "let a = [x,,2]; return 0", "let a = [x;]; return 0"] {
        assert!(compile(&format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}")).is_err(), "{body}");
    }
}

#[test]
fn prelude_scalar_and_print_calls_are_lazy() {
    for body in ["println(x); return x", "return gcd(x, 3)", "let z = wrapping_add(x, 1); return z", "assert(x == x); return x", "return str_len(\"abc\") + x"] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(5) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let p = SinglePassCompiler::new(&src.replace("return f(5)", "return 0"), target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            assert!(!p.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let normalize = |p: &golda::ast::CompiledProgram| {
                let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
                for (id, s) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({id})"), &format!("String({s:?})")); }
                text
            };
            assert_eq!(normalize(&lazy), normalize(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn deferred_prelude_names_keep_definition_bindings_and_nested_context() {
    let src = "fn f(x: int) -> int { return gcd(x, 6) } fn gcd(x: int, y: int) -> int { return x + y } fn g(x: int) -> int { return gcd(x, 6) } fn main() -> int { return f(9) + g(9) }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    for n in ["f", "g"] {
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == n).unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager), "{n}");
    }
    let src = "fn f(x: int) -> int { return gcd(x, 6) } macro gcd(x, y) => x + y\nfn main() -> int { return f(9) }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(sir(&lazy), sir(&eager));
}

#[test]
fn deferred_prelude_wrong_arity_and_semantic_errors_match_eager() {
    for body in ["return gcd(x)", "return gcd(x, )"] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
    let src = "fn f(x: int) -> int { return gcd(true, x) } fn main() -> int { return f(5) }";
    assert!(!compile(&src.replace("return f(5)", "return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn standalone_contracts_defer_bodies_but_validate_declarations() {
    let source = "fn f(x: int) -> int requires x >= 0 ensures result >= x { return x + 1 } fn main() -> int { return 0 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(source, target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let used = source.replace("return 0 }", "return f(4) }");
        let lazy = SinglePassCompiler::new(&used, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(&used, target).with_test_mode(None).compile_unoptimized().unwrap();
        let f = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap());
        assert_eq!(f(&lazy), f(&eager));
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
    let bad_contract = "fn f(x: int) -> int requires x + 1 { return x } fn main() -> int { return 0 }";
    let lazy = compile(bad_contract).unwrap_err();
    let eager = SinglePassCompiler::new(bad_contract, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn deferred_contract_proofs_and_call_preconditions_are_not_skipped() {
    let invalid_post = "fn f(x: int) -> int ensures result > x { return x } fn main() -> int { return 0 }";
    assert!(!compile(invalid_post).unwrap().funcs.iter().any(|f| f.name == "f"));
    let called = invalid_post.replace("return 0 }", "return f(1) }");
    let lazy = compile(&called).unwrap_err();
    let eager = SinglePassCompiler::new(&called, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    let invalid_pre = "fn f(x: int) -> int requires x > 0 { return x } fn main() -> int { return f(0) }";
    let lazy = compile(invalid_pre).unwrap_err();
    let eager = SinglePassCompiler::new(invalid_pre, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn contract_external_bindings_and_prototype_definitions_stay_eager() {
    let src = "fn f(x: int) -> int ensures result > x; fn f(x: int) -> int ensures result > x { return x } fn main() -> int { return 0 }";
    assert!(compile(src).is_err());
    let src = "const LIMIT = 0 fn f(x: int) -> int ensures result > LIMIT { return x } fn main() -> int { return 0 }";
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized();
    assert_eq!(compile(src).err().map(|e| e.code), eager.err().map(|e| e.code));
}

#[test]
fn computed_local_index_expressions_capture_calls_and_constants() {
    let defs = "const I = 1; fn idx(x: int) -> int { return x } ";
    for body in ["return a[I + 1]", "let n = a[idx(I)]; return n", "return a[@min(I + 1, 2)]"] {
        let src = format!("{defs}fn f(x: int) -> int {{ let a = [2, 4, 6]; {body} }} const I = 0; fn main() -> int {{ return f(1) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = SinglePassCompiler::new(&src.replace("return f(1)", "return 0"), target).compile_unoptimized().unwrap();
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(sir(&lazy), sir(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
    for body in ["return a[I + ]", "return a[idx(,)]"] {
        let src = format!("{defs}fn f(x: int) -> int {{ let a = [2,4,6]; {body} }} fn main() -> int {{ return 0 }}");
        assert!(compile(&src).is_err(), "{body}");
    }
}

#[test]
fn annotated_local_plain_aggregates_are_deferred() {
    let defs = "struct Pair { a: int, b: int } ";
    for body in ["let p: Pair = new Pair { a: x, b: 2 }; return p.a + p.b", "let a: [int; 3] = [x, x + 1, x + 2]; return a[1]"] {
        let src = format!("{defs}fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(5) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = SinglePassCompiler::new(&src.replace("return f(5)", "return 0"), target).compile_unoptimized().unwrap();
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(sir(&lazy), sir(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn annotated_local_aggregate_errors_and_shadowed_type_bindings() {
    let src = "struct Pair { a: int } fn f(x: int) -> int { let p: Pair = new Pair { a: x }; return p.a } fn g[Pair](x: Pair) -> int { return f(3) } fn main() -> int { return g::[bool](true) }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(sir(&lazy), sir(&eager));
    for body in ["let a: [int; 2] = [1, true]; return 0", "let p: Pair = new Pair { a: true }; return 0"] {
        let src = format!("struct Pair {{ a: int }} fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(1) }}");
        assert!(!compile(&src.replace("return f(1)", "return 0")).unwrap().funcs.iter().any(|f| f.name == "f"));
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
}

#[test]
fn nested_aggregate_access_in_literals_and_indexes_is_deferred() {
    let src = "struct Pair { a: int, b: int } fn f(x: int) -> int { let a: [int; 2] = [0, x]; let p: Pair = new Pair { a: a[0], b: a[1] }; let b = [p.a, p.b]; return b[a[0] & 1] } fn main() -> int { return f(4) }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&src.replace("return f(4)", "return 0"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let lazy = SinglePassCompiler::new(src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(sir(&lazy), sir(&eager));
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn nested_calls_preserve_contract_proofs_and_defer_transitively() {
    let defs = "fn checked(x: int) -> int requires x >= 0 ensures result >= x { return x + 1 } fn wrapper(x: int) -> int requires x >= 0 { return checked(x) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let src = format!("{defs}fn main() -> int {{ return 0 }}");
        let unused = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "checked" || f.name == "wrapper"));
        let src = src.replace("return 0 }", "return wrapper(4) }");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        for name in ["checked", "wrapper"] {
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == name).unwrap());
            assert_eq!(sir(&lazy), sir(&eager), "{name}");
        }
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
    let src = "fn checked(x: int) -> int requires x > 0 { return x } fn wrapper(x: int) -> int { return checked(x) } fn main() -> int { return wrapper(4) }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn simple_async_bodies_are_deferred_and_future_semantics_preserved() {
    let defs = "async fn task(x: int) -> int { return x + 1 } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&format!("{defs}fn main() -> int {{ return 0 }}"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "task"));
        for body in ["return task(4).await", "let v = task(@black_box(4)); return v.await"] {
            let src = format!("{defs}fn main() -> int {{ {body} }}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "task").unwrap());
            assert_eq!(sir(&lazy), sir(&eager));
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
    let bad = "async fn task(x: int) -> int { return true } fn main() -> int { return 0 }";
    assert!(!compile(bad).unwrap().funcs.iter().any(|f| f.name == "task"));
    let used = bad.replace("return 0 }", "return task(2).await }");
    let lazy = compile(&used).unwrap_err();
    let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn deferred_async_comptime_await_compiles_on_both_targets() {
    let src = "async fn task(x: int) -> int { return x + 1 } fn main() -> int { return task(4).await - 5 }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn simple_enum_signatures_and_calls_defer_without_changing_abi() {
    let defs = "enum Color { Red, Blue } fn identity(c: Color) -> Color { return c } fn wrap(c: Color) -> Color { return identity(c) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let src = format!("{defs}fn main() -> int {{ return 0 }}");
        let unused = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "identity" || f.name == "wrap"));
        let src = format!("{defs}fn main() -> int {{ if wrap(Color::Red) == Color::Red {{ return 0 }} return 1 }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        for name in ["identity", "wrap"] {
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == name).unwrap());
            assert_eq!(sir(&lazy), sir(&eager), "{name}");
        }
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn deferred_enum_signature_keeps_definition_type_in_generic_caller() {
    let src = "enum Color { Red, Blue } fn identity(c: Color) -> Color { return c } fn call[Color](x: Color) -> int { if identity(make()) == make() { return 0 } return 1 } fn make() -> Color { return Color::Red } fn main() -> int { return call::[int](1) }";
    // Single-pass source rules require the enum producer to be declared first.
    let src = src.replace("fn call[Color]", "fn make() -> Color { return Color::Red } fn call[Color]").replace(" fn make() -> Color { return Color::Red } fn main()", " fn main()");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "identity").unwrap());
    assert_eq!(sir(&lazy), sir(&eager));
}

#[test]
fn simple_enum_variants_are_deferred_and_keep_type_bindings() {
    let defs = "enum Color { Red, Blue } ";
    for body in ["return Color::Red", "let c = Color::Blue; return c", "if x > 0 { return Color::Red } return Color::Blue"] {
        let src = format!("{defs}fn f(x: int) -> Color {{ {body} }} fn call[Color](x: Color) -> int {{ if f(1) == f(2) {{ return 0 }} return 1 }} fn main() -> int {{ return call::[bool](true) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = format!("{defs}fn f(x: int) -> Color {{ {body} }} fn main() -> int {{ return 0 }}");
            let p = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap();
            assert!(!p.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap());
            assert_eq!(sir(&lazy), sir(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn local_linear_buffer_operations_are_deferred_with_ownership_checks() {
    let body = "let a = alloc_buf(4); buf_write(a, 0, x); let v = buf_read(a, 0, 0); free_buf(a); return v";
    let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(7) }}");
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&src.replace("return f(7)", "return 0"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap());
        assert_eq!(sir(&lazy), sir(&eager));
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
    for body in ["let a = alloc_buf(4); return 0", "let a = alloc_buf(4); free_buf(a); free_buf(a); return 0", "let a = alloc_buf(4); if x > 0 { free_buf(a) } return 0", "let a = alloc_buf(0); free_buf(a); return 0"] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(1) }}");
        let unused = compile(&src.replace("return f(1)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
}

#[test]
fn composed_async_await_is_deferred_and_linear_future_checked() {
    let defs = "async fn inner(x: int) -> int { return x + 1 } ";
    for body in ["return inner(x).await", "let f = inner(x); let y = f.await; return y + 1"] {
        let src = format!("{defs}async fn outer(x: int) -> int {{ {body} }} fn main() -> int {{ return outer(3).await }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = format!("{defs}async fn outer(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
            let p = SinglePassCompiler::new(&unused, target).compile_unoptimized().unwrap();
            assert!(!p.funcs.iter().any(|f| f.name == "inner" || f.name == "outer"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            for name in ["inner", "outer"] {
                let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == name).unwrap());
                assert_eq!(sir(&lazy), sir(&eager), "{name} {body}");
            }
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
    for body in ["let f = inner(x); return 0", "let f = inner(x); let y = f.await; return f.await + y"] {
        let src = format!("{defs}async fn outer(x: int) -> int {{ {body} }} fn main() -> int {{ return outer(3).await }}");
        let unused = format!("{defs}async fn outer(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        assert!(!compile(&unused).unwrap().funcs.iter().any(|f| f.name == "outer"));
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
}

#[test]
fn owned_buffer_signatures_and_moves_defer_transitively() {
    let defs = "fn make(x: int) -> OwnedBuf { let a: OwnedBuf = alloc_buf(2); buf_write(a, 0, x); return a } fn take(a: OwnedBuf) -> int { let v = buf_read(a, 0, 0); free_buf(a); return v } fn f(x: int) -> int { return take(make(x)) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let src = format!("{defs}fn main() -> int {{ return 0 }}");
        let unused = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| ["make", "take", "f"].contains(&f.name.as_str())));
        let src = format!("{defs}fn main() -> int {{ return f(7) }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        for name in ["make", "take", "f"] {
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == name).unwrap());
            assert_eq!(sir(&lazy), sir(&eager), "{name}");
        }
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn deferred_owned_parameters_do_not_bypass_move_and_leak_checks() {
    for body in ["return 0", "free_buf(a); free_buf(a); return 0", "free_buf(a); return buf_len(a)"] {
        let defs = format!("fn take(a: OwnedBuf) -> int {{ {body} }} ");
        let unused = format!("{defs}fn main() -> int {{ return 0 }}");
        assert!(!compile(&unused).unwrap().funcs.iter().any(|f| f.name == "take"), "{body}");
        let used = format!("{defs}fn main() -> int {{ let a = alloc_buf(2); return take(a) }}");
        let lazy = compile(&used).unwrap_err();
        let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
    let src = "fn take(a: OwnedBuf) -> int { free_buf(a); return 0 } fn main() -> int { let a = alloc_buf(2); let x = take(a); return buf_len(a) + x }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn local_borrows_and_transactional_resize_defer_with_lifetimes() {
    let bodies = [
        "let mut a: [int; 2] = [x, x + 1]; let s: &[int] = &a; return slice_sum(s)",
        "let b = alloc_buf(2); buf_write(b, 0, x); let s: &[int] = slice_from_buf(b, 2); let v = slice_sum(s); free_buf(b); return v",
        "let mut status: [int; 1] = [0]; let b = empty_buf(); let n = try_resize_buf(b, 2, &mut status); free_buf(n); return status[0]",
    ];
    for body in bodies {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(2) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = SinglePassCompiler::new(&src.replace("return f(2)", "return 0"), target).compile_unoptimized().unwrap();
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap());
            assert_eq!(sir(&lazy), sir(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn deferred_borrow_move_and_lifetime_failures_match_eager() {
    for body in [
        "let mut status: [int; 1] = [0]; let b = alloc_buf(2); let n = try_resize_buf(b, 3, &mut status); let v = buf_len(b); free_buf(n); return v",
        "let b = alloc_buf(2); let s: &[int] = slice_from_buf(b, 2); free_buf(b); return slice_sum(s)",
        "let a = [x, x]; let s = &mut a; return slice_sum(s)",
    ] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(2) }}");
        let unused = compile(&src.replace("return f(2)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let lazy = compile(&src);
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized();
        match (lazy, eager) {
            (Err(a), Err(b)) => assert_eq!((a.code, a.span.start, a.span.end), (b.code, b.span.start, b.span.end), "{body}"),
            (Ok(a), Ok(b)) => {
                let a = golda::sir_verify::verify_program(&a).unwrap_err();
                let b = golda::sir_verify::verify_program(&b).unwrap_err();
                assert_eq!((a.code, a.span.start, a.span.end), (b.code, b.span.start, b.span.end), "{body}");
            }
            _ => panic!("lazy/eager differ: {body}"),
        }
    }
}

#[test]
fn borrowed_slice_parameters_defer_and_preserve_call_abi() {
    let defs = "fn sum(s: &[int]) -> int { return slice_sum(s) } fn f(x: int) -> int { let a = [x, x + 1]; return sum(&a) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let src = format!("{defs}fn main() -> int {{ return 0 }}");
        let p = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        assert!(!p.funcs.iter().any(|f| f.name == "sum" || f.name == "f"));
        let src = format!("{defs}fn main() -> int {{ return f(3) }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        for name in ["sum", "f"] {
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == name).unwrap());
            assert_eq!(sir(&lazy), sir(&eager), "{name}");
        }
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn deferred_borrowed_parameters_keep_immutability_and_lifetime_checks() {
    let src = "fn bad(s: &[int]) -> int { s[0] = 3; return 0 } fn main() -> int { let a = [1,2]; return bad(&a) }";
    assert!(!compile(&src.replace("let a = [1,2]; return bad(&a)", "return 0")).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn explicit_purity_still_rejects_unused_effectful_buffer_calls() {
    for body in ["return empty_buf()", "let a = alloc_buf(2); return a"] {
        let src = format!("pure fn f() -> OwnedBuf {{ {body} }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
}

#[test]
fn borrowed_return_values_defer_with_reference_identity() {
    let defs = "fn identity(x: &int) -> &int { return x } fn f(x: int) -> int { let r = identity(&x); return *r } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&format!("{defs}fn main() -> int {{ return 0 }}"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "identity" || f.name == "f"));
        let src = format!("{defs}fn main() -> int {{ return f(7) }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        for name in ["identity", "f"] {
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == name).unwrap());
            assert_eq!(sir(&lazy), sir(&eager), "{name}");
        }
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn deferred_borrowed_returns_do_not_let_local_escape() {
    let defs = "fn bad() -> &int { let x = black_box(3); return &x } ";
    let unused = format!("{defs}fn main() -> int {{ return 0 }}");
    assert!(!compile(&unused).unwrap().funcs.iter().any(|f| f.name == "bad"));
    let src = format!("{defs}fn main() -> int {{ return *bad() }}");
    let lazy = compile(&src);
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized();
    match (lazy, eager) {
        (Err(a), Err(b)) => assert_eq!((a.code, a.span.start, a.span.end), (b.code, b.span.start, b.span.end)),
        (Ok(mut a), Ok(mut b)) => {
            // Test mode synthesizes a different main; check the full lazy
            // program and compare the same function in isolation.
            golda::sir_verify::verify_program(&a).unwrap_err();
            a.funcs.retain(|f| f.name == "bad");
            b.funcs.retain(|f| f.name == "bad");
            let a = golda::sir_verify::verify_program(&a).unwrap_err();
            let b = golda::sir_verify::verify_program(&b).unwrap_err();
            assert_eq!((a.code, a.span.start, a.span.end), (b.code, b.span.start, b.span.end));
        }
        _ => panic!("lazy/eager escape diagnostics differ"),
    }
}

#[test]
fn mutable_slice_parameters_and_slice_returns_defer() {
    let defs = "fn update(s: &mut [int], x: int) { s[0] = x } fn identity(s: &[int]) -> &[int] { return s } fn f(x: int) -> int { let mut a = [0, 1]; update(&mut a, x); let s = identity(&a); return s[0] } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&format!("{defs}fn main() -> int {{ return 0 }}"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| ["update", "identity", "f"].contains(&f.name.as_str())));
        let src = format!("{defs}fn main() -> int {{ return f(7) }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        for name in ["update", "identity", "f"] {
            let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == name).unwrap());
            assert_eq!(sir(&lazy), sir(&eager), "{name}");
        }
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn deferred_slice_returns_preserve_interprocedural_lifetime_seals() {
    let defs = "fn identity(s: &[int]) -> &[int] { return s } fn f(x: int) -> int { let b = alloc_buf(2); let s: &[int] = slice_from_buf(b, 2); let r = identity(s); free_buf(b); return slice_sum(r) } ";
    let unused = format!("{defs}fn main() -> int {{ return 0 }}");
    let p = compile(&unused).unwrap();
    assert!(!p.funcs.iter().any(|f| f.name == "f" || f.name == "identity"));
    let src = format!("{defs}fn main() -> int {{ return f(1) }}");
    let a = compile(&src).unwrap();
    let b = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let a = golda::sir_verify::verify_program(&a).unwrap_err();
    let b = golda::sir_verify::verify_program(&b).unwrap_err();
    assert_eq!(a.code, b.code);
}

#[test]
fn slice_return_of_local_remains_an_eager_escape_error() {
    let src = "fn bad() -> &[int] { let a = [1, 2]; return &a } fn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn ordinary_defer_blocks_preserve_lifo_and_linear_cleanup() {
    let defs = "fn effect(x: int) { println(x) } fn f(x: int) -> int { let b = alloc_buf(2); defer { free_buf(b) } defer { effect(x) } buf_write(b, 0, x); return buf_read(b, 0, 0) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&format!("{defs}fn main() -> int {{ return 0 }}"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let src = format!("{defs}fn main() -> int {{ return f(4) }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap());
        assert_eq!(sir(&lazy), sir(&eager));
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn defer_hijack_errors_and_malformed_blocks_remain_eager() {
    for body in ["defer { return 1 } return 0", "defer { break } return 0", "defer { let x = 1 + } return 0"] {
        let src = format!("fn f() -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
}

#[test]
fn unbraced_defer_statements_are_deferred_with_original_bindings() {
    let defs = "fn effect(x: int) { println(x) } fn f(x: int) -> int { let b = alloc_buf(2); defer free_buf(b); defer effect(x); buf_write(b, 0, x); return buf_read(b, 0, 0) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&format!("{defs}fn main() -> int {{ return 0 }}"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let src = format!("{defs}fn main() -> int {{ return f(4) }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let sir = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap());
        assert_eq!(sir(&lazy), sir(&eager));
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
    for src in ["fn f() -> int { defer println(1) } fn main() -> int { return 0 }", "fn f() -> int { defer return 1; return 0 } fn main() -> int { return 0 }"] {
        let lazy = compile(src).unwrap_err();
        let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
    }
}

#[test]
fn expanded_prelude_numeric_and_string_functions_preserve_bindings() {
    for body in [
        "return crc32c(\"abc\") + x", "return splitmix64(x)", "return float_to_int(fsqrt(int_to_float(x)))",
        "return float_to_bits(fabs(bits_to_float(x)))", "return crc32(x)",
        "if utf8_is_valid(\"abc\") { return x } return 0", "return str_len(str_trim(\" abc \")) + x",
        "if str_eq_ignore_case(\"A\", \"a\") { return x } return 0",
    ] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(9) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = SinglePassCompiler::new(&src.replace("return f(9)", "return 0"), target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| {
                let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
                for (id, value) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({id})"), &format!("String({value:?})")); }
                text
            };
            assert_eq!(sir(&lazy), sir(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn expanded_prelude_arity_and_type_errors_keep_spans() {
    for body in ["return fsqrt()", "return crc32c(x, x)", "return crc32c(true)"] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(1) }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
}

#[test]
fn deferred_cleanup_diagnostics_match_eager() {
    for body in ["defer { print_int(true) } return 0", "defer print_int(true); return 0", "defer { let z = true + 1 } return 0"] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(1) }}");
        let unused = compile(&src.replace("return f(1)", "return 0")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
        let a = compile(&src).unwrap_err();
        let b = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((a.code, a.span.start, a.span.end), (b.code, b.span.start, b.span.end), "{body}");
        let fragment = &src[a.span.start as usize..a.span.end as usize];
        assert!(fragment.contains("true") || fragment == "+", "incorrect source span {fragment:?}: {body}");
    }
}

#[test]
fn deferred_cleanup_diagnostics_keep_original_location_through_expansion() {
    let src = "fn f(x: int) -> int { defer { print_int(true) } return x } @fn call(x) => f(x)\nfn main() -> int { return @call(1) }";
    let error = compile(src).unwrap_err();
    assert_eq!(error.code, "E0113");
    let frag = &src[error.span.start as usize..error.span.end as usize];
    assert_eq!(frag, "print_int(true)");
    let src = "fn bad(x: int) -> int { return true } fn f(x: int) -> int { defer { bad(x) } return x } fn main() -> int { return f(1) }";
    let error = compile(src).unwrap_err();
    assert_eq!(error.code, "E0100");
    assert_eq!(&src[error.span.start as usize..error.span.end as usize], "return");
}

#[test]
fn qualified_std_calls_defer_and_match_eager() {
    for body in [
        "return std.math.gcd(x, 6)", "return std::math::gcd(x, 6)",
        "return std.math.max(std.math.abs(x), 2)", "return std.str.len(\"abc\") + x",
        "let a = [std.math.gcd(x, 6), x]; return a[0]",
        "defer { std.math.gcd(x, 6) } return x",
    ] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return f(9) }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = SinglePassCompiler::new(&src.replace("return f(9)", "return 0"), target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{body}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{body}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let sir = |p: &golda::ast::CompiledProgram| {
                let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
                for (id, value) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({id})"), &format!("String({value:?})")); }
                text
            };
            assert_eq!(sir(&lazy), sir(&eager), "{body}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn qualified_std_unsupported_and_bad_calls_remain_eager() {
    for body in ["return std.math.gcd(x)", "return std.math.abs(1, 2)", "return std.math.not_a_function(x)"] {
        let src = format!("fn f(x: int) -> int {{ {body} }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{body}");
    }
    let src = "pure fn f() -> int { let b = std.mem.alloc_buf(2); return 0 } fn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn qualified_std_type_diagnostics_are_deferred_to_call() {
    let src = "fn f(x: int) -> int { return std.math.gcd(true, x) } fn main() -> int { return f(1) }";
    let unused = compile(&src.replace("return f(1)", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn qualified_std_in_expression_templates_preserves_resolution() {
    let defs = "@fn calc(v) => std.math.gcd(v, 6)\nfn f(x: int) -> int { return @calc(x) } ";
    let src = format!("{defs}fn main() -> int {{ return f(9) }}");
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&src.replace("return f(9)", "return 0"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager));
    }
}

#[test]
fn qualified_std_calls_ignore_later_unqualified_shadowing() {
    let defs = "fn f(x: int) -> int { return std.math.gcd(x, 6) } fn gcd(a: int, b: int) -> int { return a + b } macro gcd(a, b) => a + b + 100\n";
    let src = format!("{defs}fn main() -> int {{ return f(9) }}");
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager));
    }
}

#[test]
fn local_aggregate_meta_intrinsics_are_deferred_and_match_eager() {
    let cases = [
        ("struct Pair { x: int, y: int }", "fn f(p: Pair) -> int { return @field_get(p, \"x\") }", "f(new Pair { x: 3, y: 4 })"),
        ("struct Pair { x: int, y: int }", "fn f(p: Pair) -> int { let a = @field_get(p, 1); return a }", "f(new Pair { x: 3, y: 4 })"),
        ("enum Color { Red, Blue }", "fn f(c: Color) -> int { return @variant_tag(c) }", "f(Color::Blue)"),
    ];
    for (defs, function, call) in cases {
        let src = format!("{defs} {function} fn main() -> int {{ return {call} }}");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused_src = format!("{defs} {function} fn main() -> int {{ return 0 }}");
            let unused = SinglePassCompiler::new(&unused_src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{function}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{function}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{function}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            assert_eq!(body(&lazy), body(&eager), "{function}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn local_aggregate_meta_invalid_values_keep_diagnostics() {
    for expr in ["@field_get(p, \"bad\")", "@field_get(p, 4)", "@variant_tag(p)"] {
        let src = format!("struct Pair {{ x: int }} fn f(p: Pair) -> int {{ return {expr} }} fn main() -> int {{ return f(new Pair {{ x: 1 }}) }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{expr}");
    }
}

#[test]
fn local_meta_intrinsics_work_in_expression_templates() {
    let defs = "struct Pair { x: int } enum Color { Red, Blue } @fn get(p) => @field_get(p, \"x\")\n@fn tag(c) => @variant_tag(c)\nfn f(p: Pair, c: Color) -> int { return @get(p) + @tag(c) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(new Pair {{ x: 4 }}, Color::Blue) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn deferred_embed_bytes_in_templates_and_type_queries() {
    let path = std::env::temp_dir().join(format!("golda_lazy_embed_bytes_{}", std::process::id()));
    let shown = path.to_string_lossy().replace('\\', "\\\\");
    let defs = format!("@fn bytes() => @embed_bytes(\"{shown}\")\nfn f() -> int {{ let b = @bytes(); return b[1] }} ");
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let missing = format!("{defs}fn main() -> int {{ return f() }}");
    assert!(compile(&missing).is_err());
    std::fs::write(&path, [1u8, 7, 255]).unwrap();
    let lazy = compile(&missing).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&missing, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    let query = format!("fn f() -> int {{ return @size_of((@embed_bytes(\"{shown}\"))) }} fn main() -> int {{ return f() }}");
    let a = compile(&query).unwrap();
    let b = SinglePassCompiler::new(&query, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    assert_eq!(body(&a), body(&b));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn splat_intrinsic_works_in_deferred_expression_templates() {
    let defs = "@fn repeat(v) => @splat(3, v)\nfn f(x: int) -> int { let a = @repeat(x); return a[1] } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&format!("{defs}fn main() -> int {{ return 0 }}"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let src = format!("{defs}fn main() -> int {{ return f(7) }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager));
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
    let src = "fn f() -> int { return @size_of((@splat(3, 5))) } fn main() -> int { return f() }";
    let unused = compile(&src.replace("return f()", "return 0")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn static_string_map_in_templates_preserves_ctfe_and_runtime() {
    let defs = "@fn lookup(s) => @static_str_map(s, \"one\", 1, \"two\", 2, 7)\nfn f(s: str) -> int { return @lookup(s) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&format!("{defs}fn main() -> int {{ return 0 }}"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"));
        let src = format!("{defs}fn main() -> int {{ return f(\"two\") }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager));
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn futamura_opcodes_for_known_interpreter_is_lazy_and_stable() {
    let defs = "fn vm(op: int, x: int) -> int { if op == 1 { return x + 1 } return x } fn f() -> int { return @futamura_opcodes(vm) } ";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let unused = SinglePassCompiler::new(&format!("{defs}fn main() -> int {{ return 0 }}"), target).compile_unoptimized().unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f" || f.name == "vm"));
        let src = format!("{defs}fn main() -> int {{ return f() }}");
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap();
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager));
    }
    let src = "fn vm(op: int, x: int) -> int { if op == 1 { return x + 1 } return x } fn f() -> int { return @futamura_opcodes(vm) } const vm = \"unknown\"; fn main() -> int { return f() }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn futamura_opcodes_unknown_target_is_still_checked_at_definition() {
    let src = "fn f() -> int { return @futamura_opcodes(later) } fn later(x: int) -> int { return x } fn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn futamura_opcodes_existing_compiler_handle_is_deferred() {
    let defs = "fn vm(op: int, x: int) -> int { if op == 1 { return x + 1 } return x } comptime compiler = @futamura_2(vm); fn f() -> int { return @futamura_opcodes(compiler) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn existing_first_futamura_projection_is_deferred_without_regeneration() {
    let defs = "pure fn vm(op: int, x: int) -> int { return op + x } fn prime(x: int) -> int { return @futamura_1(vm, 2, x) } fn f(x: int) -> int { return @specialize(vm, 2, x) } ";
    let setup = format!("{defs}fn main() -> int {{ return prime(3) }}");
    let unused = compile(&setup).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    // The first source-order call creates the visible specialization eagerly.
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return prime(3) + f(4) }}");
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager));
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn first_projection_generation_keeps_definition_time_visibility() {
    let hash = golda::futamura::StaticVal::fnv1a_hash_slice(&[golda::futamura::StaticVal::Int(2)]);
    let symbol = format!("__fut1_vm_{hash:016x}");
    let src = format!("pure fn vm(op: int, x: int) -> int {{ return op + x }} fn prime(x: int) -> int {{ return @futamura_1(vm, 2, x) }} fn check() -> int {{ if @has_fn(\"{symbol}\") {{ return 1 }} return 0 }} fn main() -> int {{ return check() }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let check = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "check").unwrap().body);
    assert_eq!(check(&lazy), check(&eager));
    assert!(lazy.funcs.iter().any(|f| f.name == symbol));
}

#[test]
fn cached_projection_inside_expression_template_is_lazy() {
    let defs = "pure fn vm(op: int, x: int) -> int { return op + x } fn prime(x: int) -> int { return @futamura_1(vm, 2, x) } @fn invoke(x) => @specialize(vm, 2, x)\nfn f(x: int) -> int { return @invoke(x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return prime(3) }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return prime(3) + f(4) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn futamura_cogen_generation_order_is_observable_even_if_function_unused() {
    let src = "fn f() -> str { return @futamura_3() } comptime C = @futamura_3(); fn check() -> bool { return C == \"__fut3_cogen_1\" } fn main() -> int { if check() { return 0 } return 1 }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "f"), "first cogen creation must stay eager");
    let result = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "check", &[], &mut 1000).unwrap();
    assert_eq!(result(&lazy), result(&eager));
    assert_eq!(result(&lazy), golda::reference_eval::Value::Bool(true));
}

#[test]
fn existing_second_futamura_projection_keeps_compiler_binding() {
    let defs = "pure fn vm(op: int, x: int) -> int { return op + x } comptime compiler = @futamura_2(vm); fn prime(x: int) -> int { return @futamura_compile(compiler, 2, x) } fn f(x: int) -> int { return @futamura_compile(compiler, 2, x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return prime(3) }}")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}const compiler = \"not-a-compiler\"; fn main() -> int {{ return prime(3) + f(4) }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn first_second_projection_is_not_deferred_and_new_static_value_generates() {
    let hash = golda::futamura::StaticVal::fnv1a_hash_slice(&[golda::futamura::StaticVal::Int(3)]);
    let symbol = format!("__fut2_vm_{hash:016x}");
    let src = format!("pure fn vm(op: int, x: int) -> int {{ return op + x }} comptime compiler = @futamura_2(vm); fn first(x: int) -> int {{ return @futamura_compile(compiler, 2, x) }} fn next(x: int) -> int {{ return @futamura_compile(compiler, 3, x) }} fn check() -> bool {{ return @has_fn(\"{symbol}\") }} fn main() -> int {{ if check() {{ return 0 }} return 1 }}");
    let lazy = compile(&src).unwrap();
    assert!(lazy.funcs.iter().any(|f| f.name == "first"));
    assert!(lazy.funcs.iter().any(|f| f.name == "next"));
    assert!(lazy.funcs.iter().any(|f| f.name == symbol));
    let result = golda::reference_eval::evaluate(&lazy, "check", &[], &mut 1000).unwrap();
    assert_eq!(result, golda::reference_eval::Value::Bool(true));
}

#[test]
fn unused_cogen_factory_is_deferred_until_a_futamura_observer() {
    let defs = "fn f() -> str { return @futamura_3() } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let used = format!("{defs}fn main() -> int {{ f(); return 0 }}");
    let lazy = compile(&used).unwrap();
    let eager = SinglePassCompiler::new(&used, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let strings = |p: &golda::ast::CompiledProgram| p.strings.clone();
    assert!(strings(&lazy).contains(&"__fut3_cogen_0".to_string()));
    assert!(strings(&eager).contains(&"__fut3_cogen_0".to_string()));
}

#[test]
fn four_futamura_generators_defer_when_unused_and_match_eager() {
    for (prefix, function, call) in [
        ("", "fn f() -> str { return @futamura_3() }", "f(); return 0"),
        ("fn vm(op: int, x: int) -> int { return op + x }", "fn f() -> str { return @futamura_2(vm) }", "f(); return 0"),
        ("fn vm(op: int, x: int) -> int { return op + x } comptime cogen = @futamura_3();", "fn f() -> str { return @cogen_compiler(cogen, vm) }", "f(); return 0"),
        ("fn vm(op: int, x: int) -> int { return op + x } comptime cogen = @futamura_3();", "fn f(x: int) -> int { return @cogen_compile(cogen, vm, 2, x) }", "return f(5)"),
    ] {
        let defs = format!("{prefix} {function} ");
        for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
            let unused = SinglePassCompiler::new(&format!("{defs}fn main() -> int {{ return 0 }}"), target).compile_unoptimized().unwrap_or_else(|e| panic!("{function}: {} {}", e.code, e.title));
            assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{function}");
            let src = format!("{defs}fn main() -> int {{ {call} }}");
            let lazy = SinglePassCompiler::new(&src, target).compile_unoptimized().unwrap_or_else(|e| panic!("{function}: {} {}", e.code, e.title));
            let eager = SinglePassCompiler::new(&src, target).with_test_mode(None).compile_unoptimized().unwrap();
            let body = |p: &golda::ast::CompiledProgram| {
                let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
                for (i, st) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({i})"), &format!("String({st:?})")); }
                text
            };
            assert_eq!(body(&lazy), body(&eager), "{function}");
            golda::sir_verify::verify_program(&lazy).unwrap();
        }
    }
}

#[test]
fn deferred_futamura_compiler_and_cogen_order_matches_eager() {
    let cases = [
        "fn vm(op: int, x: int) -> int { return op + x } fn f() -> str { return @futamura_2(vm) } comptime C = @futamura_2(vm); fn check() -> str { return C } fn main() -> int { check(); return 0 }",
        "fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn f() -> str { return @cogen_compiler(engine, vm) } comptime C = @cogen_compiler(engine, vm); fn check() -> str { return C } fn main() -> int { check(); return 0 }",
    ];
    for src in cases {
        let lazy = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        assert!(lazy.funcs.iter().any(|f| f.name == "f"));
        let body = |p: &golda::ast::CompiledProgram| {
            let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "check").unwrap().body);
            for (i, st) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({i})"), &format!("String({st:?})")); }
            text
        };
        assert_eq!(body(&lazy), body(&eager), "{src}");
    }
}

#[test]
fn deferred_cogen_residual_is_visible_to_source_and_reflection() {
    let hash = golda::futamura::StaticVal::fnv1a_hash_slice(&[golda::futamura::StaticVal::Int(2)]);
    let target = format!("__fut3_vm_{hash:016x}");
    let src = format!("pure fn vm(op: int, x: int) -> int {{ return op + x }} comptime engine = @futamura_3(); fn f(x: int) -> int {{ return @cogen_compile(engine, vm, 2, x) }} fn check() -> bool {{ return @has_fn(\"{target}\") }} fn main() -> int {{ if check() {{ return {target}(5) }} return 0 }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let result = |p: &golda::ast::CompiledProgram| golda::reference_eval::evaluate(p, "check", &[], &mut 1000).unwrap();
    assert_eq!(result(&lazy), result(&eager));
    assert_eq!(result(&lazy), golda::reference_eval::Value::Bool(true));
    assert!(lazy.funcs.iter().any(|f| f.name == target));
}

#[test]
fn four_generators_in_expression_templates_are_lazy() {
    let cases = [
        ("", "@fn gen() => @futamura_3()\n", "fn f() -> str { return @gen() }", "f(); return 0"),
        ("fn vm(op: int, x: int) -> int { return op + x }", "@fn gen() => @futamura_2(vm)\n", "fn f() -> str { return @gen() }", "f(); return 0"),
        ("fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3();", "@fn gen() => @cogen_compiler(engine, vm)\n", "fn f() -> str { return @gen() }", "f(); return 0"),
        ("fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3();", "@fn gen(x) => @cogen_compile(engine, vm, 2, x)\n", "fn f(x: int) -> int { return @gen(x) }", "return f(5)"),
    ];
    for (prefix, template, func, call) in cases {
        let defs = format!("{prefix} {template}{func} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{template}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{template}");
        let src = format!("{defs}fn main() -> int {{ {call} }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{template}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| {
            let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            for (i, st) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({i})"), &format!("String({st:?})")); }
            text
        };
        assert_eq!(body(&lazy), body(&eager), "{template}");
    }
}

#[test]
fn cogen_projection_binding_and_invalid_interpreters_match_eager() {
    let defs = "fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, 2, x) } ";
    let src = format!("{defs}const engine = \"not-a-cogen\"; fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    for expr in ["@futamura_2(later)", "@cogen_compiler(engine, later)", "@cogen_compile(engine, later, 2, x)"] {
        let src = format!("comptime engine = @futamura_3(); fn f(x: int) -> int {{ {expr}; return x }} fn later(op: int, x: int) -> int {{ return op + x }} fn main() -> int {{ return 0 }}");
        let a = compile(&src).unwrap_err();
        let b = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((a.code, a.span.start, a.span.end), (b.code, b.span.start, b.span.end), "{expr}");
    }
}

#[test]
fn deferred_cogen_target_can_be_referenced_directly() {
    let hash = golda::futamura::StaticVal::fnv1a_hash_slice(&[golda::futamura::StaticVal::Int(2)]);
    let target = format!("__fut3_vm_{hash:016x}");
    let src = format!("pure fn vm(op: int, x: int) -> int {{ return op + x }} comptime engine = @futamura_3(); fn f(x: int) -> int {{ return @cogen_compile(engine, vm, 2, x) }} fn main() -> int {{ return {target}(5) }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(lazy.funcs.iter().any(|f| f.name == target));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn futamura_generator_errors_keep_syntax_and_used_diagnostic_spans() {
    for expr in ["@futamura_3(1)", "@futamura_2(vm, )", "@cogen_compiler(engine)"] {
        let src = format!("fn vm(op: int, x: int) -> int {{ return op + x }} comptime engine = @futamura_3(); fn f() -> int {{ {expr}; return 0 }} fn main() -> int {{ return 0 }}");
        let lazy = compile(&src).unwrap_err();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
        assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end), "{expr}");
    }
    let defs = "fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn f() -> int { return @cogen_compile(engine, vm, 2, true) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn local_nested_cogen_inputs_and_comptime_count_defer() {
    let cases = [
        ("fn vm(op: int, x: int) -> int { return op + x } fn f() -> str { let e = @futamura_3(); return @cogen_compiler(e, vm) }", "f(); return 0"),
        ("fn vm(op: int, x: int) -> int { return op + x } fn f() -> str { return @cogen_compiler(@futamura_3(), vm) }", "f(); return 0"),
        ("fn vm(op: int, x: int) -> int { return op + x } fn f(x: int) -> int { let e = @futamura_3(); return @cogen_compile(e, vm, 2, x) }", "return f(5)"),
        ("fn vm(op: int, x: int) -> int { return op + x } const N = 1; fn f() -> str { return @futamura_2(vm, N) }", "f(); return 0"),
    ];
    for (defs, call) in cases {
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{defs}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{defs}");
        let src = format!("{defs} fn main() -> int {{ {call} }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{defs}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| {
            let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            for (i, st) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({i})"), &format!("String({st:?})")); }
            text
        };
        assert_eq!(body(&lazy), body(&eager), "{defs}");
    }
}

#[test]
fn futamura_generators_in_type_queries_are_deferred() {
    for expr in ["@futamura_3()", "@futamura_2(vm)", "@cogen_compiler(engine, vm)", "@cogen_compile(engine, vm, 2, x)"] {
        let defs = format!("fn vm(op: int, x: int) -> int {{ return op + x }} comptime engine = @futamura_3(); fn f(x: int) -> int {{ return @size_of(({expr})) }} ");
        let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{expr}");
        let src = format!("{defs}fn main() -> int {{ return f(5) }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{expr}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{expr}");
    }
}

#[test]
fn four_futamura_generators_compile_for_targets_and_tiers() {
    let src = "pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn mk3() -> str { return @futamura_3() } fn mk2() -> str { return @futamura_2(vm) } fn mkcompiler() -> str { return @cogen_compiler(engine, vm) } fn f(x: int) -> int { return @cogen_compile(engine, vm, 2, x) } fn main() -> int { mk3(); mk2(); mkcompiler(); return f(@black_box(5)) }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn futamura_generators_materialize_in_declaration_order_when_called_out_of_order() {
    let src = "fn first() -> str { return @futamura_3() } fn second() -> str { return @futamura_3() } fn main() -> int { second(); return 0 }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    for name in ["first", "second"] {
        let body = |p: &golda::ast::CompiledProgram| {
            let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == name).unwrap().body);
            for (i, st) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({i})"), &format!("String({st:?})")); }
            text
        };
        assert_eq!(body(&lazy), body(&eager), "{name}");
    }
}

#[test]
fn futamura_generator_scalar_expressions_capture_definition_bindings() {
    let defs = "pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); const N = 2; fn f(x: int) -> int { return @cogen_compile(engine, vm, N + 1, x * 2) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}const N = 99; fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
    let defs = "fn vm(op: int, x: int) -> int { return op + x } const N = 1; fn f() -> str { return @futamura_2(vm, N + 0) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn deferred_cogen_compile_captures_static_const_array() {
    let defs = "pure fn vm(prog: &[int], x: int) -> int { return x + prog[0] } comptime engine = @futamura_3(); const PROG = [2, 3]; fn f(x: int) -> int { return @cogen_compile(engine, vm, &PROG, x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}const PROG = [8, 9]; fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn forward_cogen_handle_resolution_does_not_change() {
    let src = "fn vm(op: int, x: int) -> int { return op + x } const engine = \"__fut3_cogen_0\"; fn f() -> str { return @cogen_compiler(engine, vm) } comptime later = @futamura_3(); fn main() -> int { f(); return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn futamura_projection_arguments_support_calls_intrinsics_and_aggregate_values() {
    let cases = [
        ("pure fn vm(op: int, x: int) -> int { return op + x } pure fn bump(x: int) -> int { return x + 1 } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, @abs(-3), bump(x)) }", "return f(5)"),
        ("fn vm(op: int, x: int) -> int { return op + x } fn f() -> str { return @futamura_2(vm, @abs(-1)) }", "f(); return 0"),
        ("pure fn vm(prog: [int; 2], x: int) -> int { return prog[0] + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, @splat(2, 3), x) }", "return f(5)"),
    ];
    for (defs, call) in cases {
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{defs}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{defs}");
        let src = format!("{defs} fn main() -> int {{ {call} }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{defs}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| {
            let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            for (i, st) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({i})"), &format!("String({st:?})")); }
            text
        };
        assert_eq!(body(&lazy), body(&eager), "{defs}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn cogen_handle_can_be_a_comptime_expression_and_keeps_creation_order() {
    let defs = "pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(@comptime_concat(\"__fut3_\", \"cogen_0\"), vm, 2, x) } ";
    let unused = compile(&format!("{defs}fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs}fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn futamura_projection_arguments_support_nested_templates_and_projections() {
    let cases = [
        ("@fn bump(v) => v + 1\npure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, 2, @bump(x)) }", "return f(5)"),
        ("pure fn vm(handle: str, x: int) -> int { return x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, @futamura_3(), x) }", "return f(5)"),
        ("fn vm(op: int, x: int) -> int { return op + x } @fn n() => 1\nfn f() -> str { return @futamura_2(vm, @n()) }", "f(); return 0"),
    ];
    for (defs, call) in cases {
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{defs}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{defs}");
        let src = format!("{defs} fn main() -> int {{ {call} }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("{defs}: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| {
            let mut text = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            for (i, st) in p.strings.iter().enumerate() { text = text.replace(&format!("StrId({i})"), &format!("String({st:?})")); }
            text
        };
        assert_eq!(body(&lazy), body(&eager), "{defs}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn recursive_projection_templates_fail_boundedly_and_restore_preflight() {
    let src = "pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); @fn recur(v) => @cogen_compile(engine, vm, @recur(v), v)\nfn f(x: int) -> int { return @recur(x) } fn main() -> int { return 0 }";
    let a = compile(src).unwrap_err();
    let b = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((a.code, a.span.start, a.span.end), (b.code, b.span.start, b.span.end));
    assert_eq!(a.code, "E0801");
    let good = "fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, 2, x) } fn main() -> int { return 0 }";
    let ok = compile(good).unwrap();
    assert!(!ok.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn projection_arguments_capture_non_integer_aggregate_constants() {
    let cases = [
        ("pure fn vm(op: int, data: [float; 2]) -> int { return op } comptime engine = @futamura_3(); const DATA = [1.0, 2.0]; fn f(x: int) -> int { return @cogen_compile(engine, vm, 3, DATA) + x }", "const DATA = [9.0, 8.0];"),
        ("struct Pair { a: int, b: int } pure fn vm(op: int, data: Pair) -> int { return op } comptime engine = @futamura_3(); const DATA = new Pair { a: 1, b: 2 }; fn f(x: int) -> int { return @cogen_compile(engine, vm, 3, DATA) + x }", "const DATA = new Pair { a: 9, b: 8 };"),
    ];
    for (defs, shadow) in cases {
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("{defs}: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{defs}");
        let src = format!("{defs} {shadow} fn main() -> int {{ return f(5) }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_or_else(|e| panic!("eager: {} {}", e.code, e.title));
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{defs}");
        assert_eq!(golda::sir_verify::verify_program(&lazy).is_ok(), golda::sir_verify::verify_program(&eager).is_ok());
    }
}

#[test]
fn cogen_compile_trailing_comma_is_deferred_and_matches_eager() {
    let defs = "pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, 2, x,) }";
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn cogen_argument_captures_indexed_aggregate_constant() {
    let defs = "pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); const PROG = [3, 8]; fn f(x: int) -> int { return @cogen_compile(engine, vm, PROG[0] + 1, x) }";
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} const PROG = [9, 10]; fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn futamura_projection_supports_large_interpreter_arity() {
    let params = (0..129).map(|i| format!("p{i}: int")).collect::<Vec<_>>().join(", ");
    let defs = format!("fn vm({params}) -> int {{ return p0 }} fn f() -> str {{ return @futamura_2(vm) }}");
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} fn main() -> int {{ f(); return 0 }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let text = |p: &golda::ast::CompiledProgram| {
        let mut result = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        for (i, st) in p.strings.iter().enumerate() { result = result.replace(&format!("StrId({i})"), &format!("String({st:?})")); }
        result
    };
    assert_eq!(text(&lazy), text(&eager));
}

#[test]
fn projections_accept_named_generated_interpreters() {
    let prefix = "pure fn vm(a: int, b: int, x: int) -> int { return a + b + x } comptime fn inner = @futamura_1(vm, 2); comptime engine = @futamura_3();";
    let cases = [
        ("fn f() -> str { return @futamura_2(inner) }", "f(); return 0"),
        ("fn f() -> str { return @cogen_compiler(engine, inner) }", "f(); return 0"),
        ("fn f(x: int) -> int { return @cogen_compile(engine, inner, 3, x) }", "return f(5)"),
    ];
    for (def, call) in cases {
        let unused = compile(&format!("{prefix} {def} fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{def}");
        let src = format!("{prefix} {def} fn main() -> int {{ {call} }}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let text = |p: &golda::ast::CompiledProgram| {
            let mut result = format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
            for (i, st) in p.strings.iter().enumerate() { result = result.replace(&format!("StrId({i})"), &format!("String({st:?})")); }
            result
        };
        assert_eq!(text(&lazy), text(&eager), "{def}");
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn projection_arguments_support_array_and_struct_literals() {
    let cases = [
        "pure fn vm(prog: [int; 2], x: int) -> int { return prog[0] + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, [2, 3], x) }",
        "pure fn vm(prog: [int; 2], x: int) -> int { return prog[0] + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, [2; 2], x) }",
        "struct Pair { a: int, b: int } pure fn vm(op: int, data: Pair) -> int { return op } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, 3, new Pair { a: x, b: 2 }) }",
    ];
    for defs in cases {
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("unused: {} {}", e.code, e.title));
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{defs}");
        let src = format!("{defs} fn main() -> int {{ return f(5) }}");
        let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy: {} {}", e.code, e.title));
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_or_else(|e| panic!("eager: {} {}", e.code, e.title));
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager), "{defs}");
        assert_eq!(golda::sir_verify::verify_program(&lazy).is_ok(), golda::sir_verify::verify_program(&eager).is_ok());
    }
}

#[test]
fn projection_argument_supports_nested_array_literals() {
    let defs = "pure fn vm(op: int, data: [[int; 2]; 2]) -> int { return op } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, 3, [[x, 2], [3, 4]]) }";
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("unused: {} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy: {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_or_else(|e| panic!("eager: {} {}", e.code, e.title));
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    assert_eq!(golda::sir_verify::verify_program(&lazy).is_ok(), golda::sir_verify::verify_program(&eager).is_ok());
}

#[test]
fn projection_argument_can_nest_immutable_constant_array_borrow() {
    let defs = "pure fn vm(op: int, data: &[int]) -> int { return op + data[0] } comptime engine = @futamura_3(); const DATA = [3, 4]; fn f(x: int) -> int { return @cogen_compile(engine, vm, 2, @black_box(&DATA)) + x }";
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap_or_else(|e| panic!("unused: {} {}", e.code, e.title));
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} const DATA = [8, 9]; fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap_or_else(|e| panic!("lazy: {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_or_else(|e| panic!("eager: {} {}", e.code, e.title));
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    assert_eq!(golda::sir_verify::verify_program(&lazy).is_ok(), golda::sir_verify::verify_program(&eager).is_ok());
}

#[test]
fn nested_projection_array_borrow_respects_local_shadowing() {
    let src = "pure fn vm(op: int, data: &[int]) -> int { return op + data[0] } comptime engine = @futamura_3(); const DATA = [3, 4]; fn f(x: int) -> int { let DATA = [x, 5]; return @cogen_compile(engine, vm, 2, @black_box(&DATA)) } fn main() -> int { return f(5) }";
    let lazy = compile(src).unwrap_or_else(|e| panic!("lazy: {} {}", e.code, e.title));
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_or_else(|e| panic!("eager: {} {}", e.code, e.title));
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
}

#[test]
fn generic_call_inside_projection_argument_currently_falls_back_eagerly() {
    let src = "pure fn identity[T](v: T) -> T { return v } pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn f(x: int) -> int { return @cogen_compile(engine, vm, identity::[int](2), x) } fn main() -> int { return 0 }";
    let program = compile(src).unwrap_or_else(|e| panic!("{} {}", e.code, e.title));
    assert!(program.funcs.iter().any(|f| f.name == "f"));
}

#[test]
fn generated_interpreter_and_indexed_cogen_arguments_compile_for_both_targets() {
    let src = "pure fn vm(a: int, b: int, x: int) -> int { return a + b + x } comptime fn inner = @futamura_1(vm, 2); comptime engine = @futamura_3(); const DATA = [3, 4]; fn f(x: int) -> int { return @cogen_compile(engine, inner, DATA[0], x,) } fn main() -> int { return f(@black_box(5)) }";
    for target in [TargetOs::LinuxX86_64, TargetOs::WindowsX86_64] {
        for tier in [golda::ast::OptTier::O0, golda::ast::OptTier::O1, golda::ast::OptTier::O2, golda::ast::OptTier::O3] {
            golda::compile_source_with_options(src, target, Default::default(), tier, None)
                .unwrap_or_else(|e| panic!("{target:?} {tier:?}: {} {}", e.code, e.title));
        }
    }
}

#[test]
fn previously_instantiated_explicit_generic_in_projection_is_deferred() {
    let defs = "pure fn identity[T](v: T) -> T { return v } pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn prime(x: int) -> int { return identity::[int](x) } fn f(x: int) -> int { return @cogen_compile(engine, vm, identity::[int](2), x) }";
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn deferred_explicit_generic_binding_ignores_later_caller_context() {
    let defs = "pure fn identity[T](v: T) -> T { return v } fn prime(x: int) -> int { return identity::[int](x) } fn f(x: int) -> int { return identity::[int](x) + 1 } ";
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} const LATER = 7; fn wrap[const N: int](x: int) -> int {{ return f(x) + N }} fn main() -> int {{ return wrap::[3](5) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn deferred_known_generic_reports_argument_errors_on_use() {
    let defs = "pure fn identity[T](v: T) -> T { return v } fn prime(x: int) -> int { return identity::[int](x) } fn f() -> int { return identity::[int](true) } ";
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} fn main() -> int {{ return f() }}");
    let lazy = compile(&src).unwrap_err();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
    assert_eq!((lazy.code, lazy.span.start, lazy.span.end), (eager.code, eager.span.start, eager.span.end));
}

#[test]
fn replacing_a_comptime_generic_materializes_prior_users_first() {
    let src = "comptime fn identity[T](v: T) -> T { return v } fn prime(x: int) -> int { return identity::[int](x) } fn f(x: int) -> int { return identity::[int](x) } comptime fn identity[T](v: T) -> T { return v + v } fn main() -> int { return f(5) }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn previously_instantiated_const_generic_call_is_deferred() {
    for (param, value) in [("const N: int", "-2"), ("const N: bool", "true")] {
        let defs = format!("pure fn generic[{param}](x: int) -> int {{ return x }} fn prime(x: int) -> int {{ return generic::[{value}](x) }} fn f(x: int) -> int {{ return generic::[{value}](x) }}");
        let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap();
        assert!(!unused.funcs.iter().any(|f| f.name == "f"), "{param}");
        let src = format!("{defs} const LATER = 7; fn main() -> int {{ return f(5) }}");
        let lazy = compile(&src).unwrap();
        let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
        let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
        assert_eq!(body(&lazy), body(&eager));
        golda::sir_verify::verify_program(&lazy).unwrap();
    }
}

#[test]
fn previously_instantiated_inferred_generic_literal_in_projection_is_deferred() {
    let defs = "pure fn identity[T](v: T) -> T { return v } pure fn vm(op: int, x: int) -> int { return op + x } comptime engine = @futamura_3(); fn prime(x: int) -> int { return identity::[int](x) } fn f(x: int) -> int { return @cogen_compile(engine, vm, identity(2), x) }";
    let unused = compile(&format!("{defs} fn main() -> int {{ return 0 }}")).unwrap();
    assert!(!unused.funcs.iter().any(|f| f.name == "f"));
    let src = format!("{defs} const LATER = 9; fn main() -> int {{ return f(5) }}");
    let lazy = compile(&src).unwrap();
    let eager = SinglePassCompiler::new(&src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    golda::sir_verify::verify_program(&lazy).unwrap();
}

#[test]
fn replacing_generic_specialization_symbol_materializes_earlier_user() {
    let src = "pure fn identity[T](v: T) -> T { return v } fn prime(x: int) -> int { return identity::[int](x) } fn f(x: int) -> int { return identity::[int](x) } pure fn vm(a: int, x: int) -> int { return a + x } comptime fn identity__int = @futamura_1(vm, 2); fn main() -> int { return f(5) }";
    let lazy = compile(src).unwrap();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap();
    let body = |p: &golda::ast::CompiledProgram| format!("{:?}", p.funcs.iter().find(|f| f.name == "f").unwrap().body);
    assert_eq!(body(&lazy), body(&eager));
    assert_eq!(golda::sir_verify::verify_program(&lazy).is_ok(), golda::sir_verify::verify_program(&eager).is_ok());
}
