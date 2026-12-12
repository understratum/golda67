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
fn unary_borrow_remains_eager_and_is_not_mistaken_for_bitwise_and() {
    let src = "fn bad(x: int) -> int { let p = &x; return true } fn main() -> int { return 0 }";
    assert_eq!(compile(src).unwrap_err().code, "E0100");
    let nested = "fn bad(x: int) -> int { let p = (&x); return true } fn main() -> int { return 0 }";
    assert_eq!(compile(nested).unwrap_err().code, "E0100");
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
    for arg in ["(GLOBAL + 1)", "missing", "(missing)"] {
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
    assert!(program.funcs.iter().any(|f| f.name == "unused"));
    assert!(program.funcs.iter().any(|f| f.name == "__user_at_fn__twice"));
    let src = "@fn bad(x: int) -> int { return x + true }\nfn unused(x: int) -> int { return @bad(x) } fn main() -> int { return 0 }";
    let lazy = compile(src).unwrap_err();
    let eager = SinglePassCompiler::new(src, TargetOs::LinuxX86_64).with_test_mode(None).compile_unoptimized().unwrap_err();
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
    for template in ["@fn bad(x) { let y = x; x = y + true }"] {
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
        if body.contains('{') { assert!(compile(&src).unwrap().funcs.iter().any(|f| f.name == "f"), "{body}"); }
        else { assert!(compile(&src).is_err(), "{body}"); }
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
    for body in ["@size_of(1 + 2)", "@size_of((1 + 2))"] {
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
