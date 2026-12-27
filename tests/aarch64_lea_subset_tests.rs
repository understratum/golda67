#![forbid(unsafe_code)]
//! E0902 at O2/O3 for `linux-aarch64`: the e-graph introduces `SirExpr::Lea`
//! (strength reduction of `x << {1,2,3}`, `x * {2,3,4,5,8,9}`), and the subset
//! verifier rejected every `Lea`. The AArch64 emitter does handle `Lea`
//! (`codegen_aarch64.rs`, LSL + ADD) for scales 1/2/4/8, which are the only scales
//! the optimizer produces. RISC-V has its own admission in `riscv64_lea_subset_tests`.

use golda::ast::{OptTier, SirExpr, SirStmt, TargetOs};
use golda::cpu::CpuFeatures;

const LEA_PROGRAMS: &[(&str, &str)] = &[
    ("shl1", "fn f(a: int) -> int { return a << 1 }\nfn main() -> int { return f(6) }\n"),
    ("shl2_plus_a", "fn f(a: int) -> int { return (a << 2) + a }\nfn main() -> int { return f(6) }\n"),
    ("mul3", "fn f(a: int) -> int { return a * 3 }\nfn main() -> int { return f(6) }\n"),
    ("mul5_plus_b", "fn f(a: int, b: int) -> int { return a * 5 + b }\nfn main() -> int { return f(6, 7) }\n"),
    ("mul9", "fn f(a: int) -> int { return a * 9 }\nfn main() -> int { return f(6) }\n"),
    ("mul8", "fn f(a: int) -> int { return a * 8 }\nfn main() -> int { return f(6) }\n"),
    ("double", "fn f(a: int) -> int { return a + a }\nfn main() -> int { return f(6) }\n"),
];

#[test]
fn optimizer_lea_forms_compile_for_aarch64_at_o2_and_o3() {
    for &(name, src) in LEA_PROGRAMS {
        for tier in [OptTier::O2, OptTier::O3] {
            // Premise: this tier really produces a `Lea` node for the program.
            let sir = golda::compile_to_sir_with_tier(src, tier)
                .unwrap_or_else(|e| panic!("{name} at {tier:?} SIR: {e}"));
            assert!(
                format!("{:?}", sir.funcs).contains("Lea {"),
                "{name} at {tier:?}: expected the optimizer to emit `Lea`"
            );
            golda::compile_source_with_options(src, TargetOs::LinuxAarch64, CpuFeatures::baseline(), tier, None)
                .unwrap_or_else(|d| panic!("{name} at {tier:?} for aarch64: {} ({})", d.title, d.code));
        }
    }
}

/// `f`'s body is `return <param>`; replace the return value with a `Lea` of the
/// given scale and verify the program for `target`.
fn verify_with_lea(scale: u8, target: TargetOs) -> Result<(), golda::diag::Diagnostic> {
    let mut p = golda::compile_to_sir_with_tier(
        "fn f(a: int) -> int { return a }\nfn main() -> int { return f(6) }\n",
        OptTier::O0,
    )
    .expect("baseline program compiles");
    let f = p.funcs.iter_mut().find(|f| f.name == "f").expect("f exists");
    f.body = vec![SirStmt::Return(Some(SirExpr::Lea {
        base: None,
        index: Box::new(SirExpr::Var(0)),
        scale,
        disp: 0,
    }))];
    golda::sir_verify::verify_target(&p, target)
}

#[test]
fn lea_scales_1_2_4_8_are_accepted_for_aarch64() {
    for scale in [1u8, 2, 4, 8] {
        verify_with_lea(scale, TargetOs::LinuxAarch64)
            .unwrap_or_else(|d| panic!("scale {scale} rejected for aarch64: {} ({})", d.title, d.code));
    }
}

#[test]
fn lea_scale_3_is_rejected_for_aarch64_as_unsupported() {
    // The emitter would treat scale 3 as 1 (silent miscompile), so it stays rejected.
    let d = verify_with_lea(3, TargetOs::LinuxAarch64).expect_err("scale 3 must be rejected");
    assert_eq!(d.code, "E0902", "{}", d.title);
}
