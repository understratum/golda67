#![forbid(unsafe_code)]
//! `SirExpr::Lea` for `linux-riscv64` (P1 phase 4). Mirrors `aarch64_lea_subset_tests`:
//! the optimizer's Lea forms (scales 1/2/4/8) are accepted by the subset verifier
//! and emitted as SLLI + ADD (`codegen_riscv64.rs`). Scale 3 stays rejected (E0902).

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
fn optimizer_lea_forms_compile_for_riscv64_at_o2_and_o3() {
    for &(name, src) in LEA_PROGRAMS {
        for tier in [OptTier::O2, OptTier::O3] {
            // Premise: this tier really produces a `Lea` node for the program.
            let sir = golda::compile_to_sir_with_tier(src, tier)
                .unwrap_or_else(|e| panic!("{name} at {tier:?} SIR: {e}"));
            assert!(
                format!("{:?}", sir.funcs).contains("Lea {"),
                "{name} at {tier:?}: expected the optimizer to emit `Lea`"
            );
            golda::compile_source_with_options(src, TargetOs::LinuxRiscv64, CpuFeatures::baseline(), tier, None)
                .unwrap_or_else(|d| panic!("{name} at {tier:?} for riscv64: {} ({})", d.title, d.code));
        }
    }
}

/// `f`'s body is `return <lea>`; replace the return value with a `Lea` and verify for `target`.
fn verify_with_lea(scale: u8, disp: i32, base: bool, target: TargetOs) -> Result<(), golda::diag::Diagnostic> {
    let mut p = golda::compile_to_sir_with_tier(
        "fn f(a: int) -> int { return a }\nfn main() -> int { return f(6) }\n",
        OptTier::O0,
    )
    .expect("baseline program compiles");
    let f = p.funcs.iter_mut().find(|f| f.name == "f").expect("f exists");
    f.body = vec![SirStmt::Return(Some(SirExpr::Lea {
        base: if base { Some(Box::new(SirExpr::Var(0))) } else { None },
        index: Box::new(SirExpr::Var(0)),
        scale,
        disp,
    }))];
    golda::sir_verify::verify_target(&p, target)
}

#[test]
fn lea_scales_1_2_4_8_are_accepted_for_riscv64() {
    for scale in [1u8, 2, 4, 8] {
        verify_with_lea(scale, 0, false, TargetOs::LinuxRiscv64)
            .unwrap_or_else(|d| panic!("scale {scale} rejected for riscv64: {} ({})", d.title, d.code));
        verify_with_lea(scale, 0, true, TargetOs::LinuxRiscv64)
            .unwrap_or_else(|d| panic!("scale {scale} with base rejected for riscv64: {} ({})", d.title, d.code));
    }
}

#[test]
fn lea_with_displacement_is_accepted_for_riscv64() {
    verify_with_lea(4, 16, true, TargetOs::LinuxRiscv64)
        .unwrap_or_else(|d| panic!("disp rejected for riscv64: {} ({})", d.title, d.code));
}

#[test]
fn lea_scale_3_is_rejected_for_riscv64_as_unsupported() {
    // The emitter would treat scale 3 as 1 (silent miscompile), so it stays rejected.
    let d = verify_with_lea(3, 0, true, TargetOs::LinuxRiscv64).expect_err("scale 3 must be rejected");
    assert_eq!(d.code, "E0902", "{}", d.title);
}

#[test]
fn lea_scale_3_is_rejected_for_aarch64_as_unsupported() {
    let d = verify_with_lea(3, 0, true, TargetOs::LinuxAarch64).expect_err("scale 3 must be rejected");
    assert_eq!(d.code, "E0902", "{}", d.title);
}
