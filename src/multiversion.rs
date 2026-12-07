use crate::ast::{SirFunc, SirStmt};
use crate::cpu::CpuFeatures;

/// Function Multi-Versioning & Startup `CPUID` IFUNC-Style Dispatch (`src/multiversion.rs`, Item #20).
///
/// Portable binaries (`--cpu=baseline`) often execute on servers supporting `AVX2+FMA+BMI2` (`x86-64-v3`)
/// or `AVX-512` (`x86-64-v4`). Golda's Multi-Versioning subsystem identifies SIMD-hot functions
/// (`SimdVecLoop` or `ClosedForm` / vector reductions) so portable builds can embed specialized
/// ISA clones (`fn$avx512`, `fn$avx2`, `fn$baseline`) resolved ONCE in `_start` via `CPUID`!
#[derive(Debug, Clone)]
pub struct MultiversionCandidate {
    pub func_name: String,
    pub avx2_profile: CpuFeatures,
    pub avx512_profile: CpuFeatures,
}

pub fn find_multiversion_candidates(
    funcs: &[SirFunc],
    base_cpu: &CpuFeatures,
) -> Vec<MultiversionCandidate> {
    // If already compiling with `-native` or explicit `avx2`/`avx512`, single specialized clone suffices!
    if base_cpu.avx2 || base_cpu.avx512f {
        return Vec::new();
    }

    let mut out = Vec::new();
    for f in funcs {
        if function_has_simd_kernel(&f.body) {
            out.push(MultiversionCandidate {
                func_name: f.name.clone(),
                avx2_profile: CpuFeatures::from_name("x86-64-v3").unwrap(),
                avx512_profile: CpuFeatures::from_name("x86-64-v4").unwrap(),
            });
        }
    }
    out
}

pub fn function_has_simd_kernel(stmts: &[SirStmt]) -> bool {
    stmts.iter().any(|s| match s {
        SirStmt::SimdVecLoop { .. } => true,
        SirStmt::If {
            then_body,
            else_body,
            ..
        } => function_has_simd_kernel(then_body) || function_has_simd_kernel(else_body),
        SirStmt::ForRange { body, .. } | SirStmt::While { body, .. } => {
            function_has_simd_kernel(body)
        }
        _ => false,
    })
}
