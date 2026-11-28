#![forbid(unsafe_code)]

pub mod ast;
pub mod codegen_aarch64;
pub mod codegen_riscv64;
pub mod codegen_x86_64;
pub mod cost_model;
pub mod cpu;
pub mod diag;
pub mod egraph;
pub mod elf64;
pub mod frontend;
pub mod lexer;
pub mod ll1;
pub mod loop_nest;
pub mod multiversion;
pub mod pe64;
pub mod pgo_branch;
pub mod regalloc;
pub mod scev;
pub mod span;
pub mod sroa_escape;
pub mod ssa_opt;
pub mod stdlib;
pub mod stoke;
pub mod supercompile;
pub mod superopt;
pub mod tiers;
pub mod trust;
pub mod vectorizer;
pub mod whole_prog;

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use ast::{CompiledProgram, OptTier, SuperoptReport, TargetOs};
use codegen_x86_64::CodegenX86_64;
use cpu::CpuFeatures;
use diag::Diagnostic;
use frontend::SinglePassCompiler;
use span::SourceFile;

pub struct BuildArtifact {
    pub bytes: Vec<u8>,
    pub program: CompiledProgram,
    pub cpu: CpuFeatures,
    pub tier: OptTier,
    pub compile_duration: Duration,
}

/// Compiles Golda source text into a standalone portable `x86-64` Linux ELF64, Windows PE32+,
/// `AArch64` ELF64, or `RISC-V` `RV64GC+RVV` ELF64 executable using the default release pipeline (`-O2`).
pub fn compile_source(src: &str, target: TargetOs) -> Result<BuildArtifact, Diagnostic> {
    compile_source_with_options(src, target, CpuFeatures::baseline(), OptTier::O2, None)
}

/// Compiles Golda source text tuned for a specific CPU ISA profile (e.g. `CpuFeatures::native()`
/// when `-native` is passed, unlocking AVX-512/AVX2/BMI1/BMI2/ABM/POPCNT/SSE4.2).
pub fn compile_source_with_cpu(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
) -> Result<BuildArtifact, Diagnostic> {
    compile_source_with_options(src, target, cpu, OptTier::O3, None)
}

/// Full 28-pillar compilation entry point with explicit `TargetOs`, `CpuFeatures`, `OptTier` (`-O0`..`-O3`),
/// and optional PGO / AutoFDO `.gldprof` execution weights!
pub fn compile_source_with_options(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
) -> Result<BuildArtifact, Diagnostic> {
    let t0 = Instant::now();
    let mut program =
        SinglePassCompiler::with_cpu_and_tier(src, target, cpu.clone(), tier).compile_unoptimized()?;
    let _ = tiers::optimize_program_with_tier(&mut program, tier, &cpu, pgo_weights);

    let bytes = match target {
        TargetOs::LinuxX86_64 | TargetOs::WindowsX86_64 => {
            CodegenX86_64::emit_binary_with_cpu(&program, target, &cpu)
        }
        TargetOs::LinuxAarch64 => codegen_aarch64::emit_linux_aarch64_elf(&program),
        TargetOs::LinuxRiscv64 => codegen_riscv64::emit_linux_riscv64_elf(&program),
    };
    let compile_duration = t0.elapsed();
    Ok(BuildArtifact {
        bytes,
        program,
        cpu,
        tier,
        compile_duration,
    })
}

/// Compiles source to `CompiledProgram` SIR at a specific `OptTier` (used by `inspect`, `trust`, and fuzzing).
pub fn compile_to_sir_with_tier(src: &str, tier: OptTier) -> Result<CompiledProgram, String> {
    let sf = SourceFile::new("<sir>".to_string(), src.to_string());
    let mut prog = SinglePassCompiler::with_cpu_and_tier(
        src,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
    )
    .compile_unoptimized()
    .map_err(|d| d.render(&sf, false))?;
    let _ = tiers::optimize_program_with_tier(&mut prog, tier, &CpuFeatures::baseline(), None);
    Ok(prog)
}

pub fn compile_to_sir_with_tier_and_report(
    src: &str,
    tier: OptTier,
    cpu: &CpuFeatures,
) -> Result<(CompiledProgram, SuperoptReport), String> {
    let sf = SourceFile::new("<sir>".to_string(), src.to_string());
    let mut prog =
        SinglePassCompiler::with_cpu_and_tier(src, TargetOs::LinuxX86_64, cpu.clone(), tier)
            .compile_unoptimized()
            .map_err(|d| d.render(&sf, false))?;
    let rep = tiers::optimize_program_with_tier(&mut prog, tier, cpu, None);
    Ok((prog, rep))
}

pub fn compile_file_to_path(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
) -> Result<BuildArtifact, String> {
    compile_file_to_path_with_cpu(input_path, output_path, target, CpuFeatures::baseline())
}

pub fn compile_file_to_path_with_cpu(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
) -> Result<BuildArtifact, String> {
    let tier = if cpu.is_native || cpu.avx2 || cpu.avx512f {
        OptTier::O3
    } else {
        OptTier::O2
    };
    compile_file_to_path_with_options(input_path, output_path, target, cpu, tier, None)
}

pub fn compile_file_to_path_with_options(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
) -> Result<BuildArtifact, String> {
    let src = fs::read_to_string(input_path)
        .map_err(|e| format!("failed to read `{}`: {e}", input_path.display()))?;
    let sf = SourceFile::new(input_path.display().to_string(), src.clone());
    let artifact = compile_source_with_options(&src, target, cpu, tier, pgo_weights)
        .map_err(|d| d.render(&sf, true))?;
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    fs::write(output_path, &artifact.bytes)
        .map_err(|e| format!("failed to write `{}`: {e}", output_path.display()))?;

    #[cfg(unix)]
    if matches!(
        target,
        TargetOs::LinuxX86_64 | TargetOs::LinuxAarch64 | TargetOs::LinuxRiscv64
    ) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(output_path, fs::Permissions::from_mode(0o755));
    }

    Ok(artifact)
}
