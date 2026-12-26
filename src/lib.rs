#![forbid(unsafe_code)]

pub mod adt_generics;
pub mod ast;
pub mod codegen_aarch64;
pub mod codegen_riscv64;
pub mod codegen_x86_64;
mod comptime_binary;
pub mod comptime_mega;
pub mod cost_model;
pub mod cpu;
pub mod diag;
pub mod dependent;
pub mod egraph;
pub mod async_safety;
pub mod elf64;
pub mod frontend;
pub mod futamura;
pub mod hw_safety;
pub mod lexer;
mod lazy_syntax;
pub mod lir_x86_64;
pub mod ll1;
pub mod loop_nest;
pub mod multiversion;
pub mod pe64;
pub mod pgo_branch;
pub mod regalloc;
pub mod scev;
pub mod span;
pub mod sir_verify;
mod sir_layout;
mod sir_scope_confinement;
mod sir_init;
mod sir_lifetime;
mod sir_descriptors;
mod sir_byte_masks;
mod sir_memory_contracts;
mod sir_loan_memory;
mod sir_physical_abi;
mod fp_policy;
mod soft_fma_x86;
mod host_runtime_x86;
mod page_mapping_runtime_blobs;
mod async_scheduler_x86;
mod async_channels_x86;
mod par_threads_x86;
mod windows_memory_x86;
mod windows_file_x86;
mod windows_context_x86;
mod windows_metadata_x86;
mod windows_path_x86;
mod windows_directory_x86;
mod windows_scheduler_x86;
mod windows_process_x86;
mod sir_types;
mod sir_simd;
mod sir_effects;
mod sir_param_contracts;
mod sir_regions;
mod sir_ranges;
pub mod typed_ids;
pub mod verified;
pub mod checked_arena;
pub mod reference_eval;
pub mod oracle_vm;
pub mod oracle_capsule;
pub mod sroa_escape;
pub mod ssa_opt;
pub mod std_catalog;
pub mod stdlib;
pub mod intrinsic_contracts;
pub mod stoke;
pub mod supercompile;
pub mod superopt;
pub mod across_await;
pub mod tiers;
pub mod traits;
pub mod trust;
pub mod memory_oracle;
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
    /// VerificationStats of the final program, taken from the verified
    /// revision that gated emission (no repeat verification is performed).
    pub verification_stats: sir_verify::VerificationStats,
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
    compile_source_with_options_policy(src, target, cpu, tier, pgo_weights, trust::Policy::Legacy)
}

/// Same as [`compile_source_with_options`] with an explicit P7 admission
/// policy (default `Legacy` in the un-suffixed entry point).
pub fn compile_source_with_options_policy(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    policy: trust::Policy,
) -> Result<BuildArtifact, Diagnostic> {
    compile_source_with_symbols_policy(src, target, cpu, tier, pgo_weights, false, policy)
}

pub fn compile_source_with_symbols(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    emit_symbols: bool,
) -> Result<BuildArtifact, Diagnostic> {
    compile_source_with_symbols_policy(src, target, cpu, tier, pgo_weights, emit_symbols, trust::Policy::Legacy)
}

pub fn compile_source_with_symbols_policy(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    emit_symbols: bool,
    policy: trust::Policy,
) -> Result<BuildArtifact, Diagnostic> {
    let t0 = Instant::now();
    let mut program =
        SinglePassCompiler::with_cpu_and_tier(src, target, cpu.clone(), tier).compile_unoptimized()?;
    let _ = tiers::optimize_program_with_tier_policy(&mut program, tier, &cpu, pgo_weights, policy)?;
    let revision=verified::VerifiedRevision::new(program)?;
    let verified=revision.borrowed().for_target(target)?;
    let verification_stats=verified.stats();

    let bytes = match target {
        TargetOs::LinuxX86_64 | TargetOs::WindowsX86_64 | TargetOs::BareMetalX86_64 => {
            CodegenX86_64::emit_verified(&verified, &cpu, emit_symbols, tier == OptTier::O0)?
        }
        TargetOs::LinuxAarch64 => codegen_aarch64::emit_verified(&verified)?,
        TargetOs::LinuxRiscv64 => codegen_riscv64::emit_verified(&verified)?,
    };
    let program=revision.into_program();
    let compile_duration = t0.elapsed();
    Ok(BuildArtifact {
        bytes,
        program,
        cpu,
        tier,
        compile_duration,
        verification_stats,
    })
}

pub fn disassemble_source(
    src: &str,
    cpu: CpuFeatures,
    tier: OptTier,
    filter_fn: Option<&str>,
) -> Result<String, Diagnostic> {
    let mut program = SinglePassCompiler::with_cpu_and_tier(
        src,
        TargetOs::LinuxX86_64,
        cpu.clone(),
        tier,
    )
    .compile_unoptimized()?;
    sir_verify::verify_program(&program)?;
    let _ = tiers::optimize_program_with_tier(&mut program, tier, &cpu, None)?;
    sir_verify::verify_program(&program)?;
    CodegenX86_64::try_disassemble_program(&program, &cpu, filter_fn)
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
    sir_verify::verify_program(&prog).map_err(|d| d.render(&sf,false))?;
    let _ = tiers::optimize_program_with_tier(&mut prog, tier, &CpuFeatures::baseline(), None).map_err(|d| d.render(&sf,false))?;
    sir_verify::verify_program(&prog).map_err(|d| d.render(&sf,false))?;
    Ok(prog)
}

/// Same as [`compile_to_sir_with_tier`] with an explicit P7 admission policy.
pub fn compile_to_sir_with_tier_policy(src: &str, tier: OptTier, policy: trust::Policy) -> Result<CompiledProgram, String> {
    let sf = SourceFile::new("<sir>".to_string(), src.to_string());
    let mut prog = SinglePassCompiler::with_cpu_and_tier(
        src,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
    )
    .compile_unoptimized()
    .map_err(|d| d.render(&sf, false))?;
    sir_verify::verify_program(&prog).map_err(|d| d.render(&sf,false))?;
    let _ = tiers::optimize_program_with_tier_policy(&mut prog, tier, &CpuFeatures::baseline(), None, policy).map_err(|d| d.render(&sf,false))?;
    sir_verify::verify_program(&prog).map_err(|d| d.render(&sf,false))?;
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
    sir_verify::verify_program(&prog).map_err(|d| d.render(&sf,false))?;
    let rep = tiers::optimize_program_with_tier(&mut prog, tier, cpu, None).map_err(|d| d.render(&sf,false))?;
    sir_verify::verify_program(&prog).map_err(|d| d.render(&sf,false))?;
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

fn bundle_local_imports(
    entry_path: &Path,
    raw_src: &str,
    visited: &mut std::collections::HashSet<std::path::PathBuf>,
) -> Result<String, String> {
    if let Ok(canon) = entry_path.canonicalize() {
        visited.insert(canon);
    }
    let base_dir = entry_path.parent().unwrap_or_else(|| Path::new("."));
    let mut out = String::with_capacity(raw_src.len());
    for line in raw_src.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("import ") {
            let raw_spec = rest.trim().trim_end_matches(';').trim();
            let unquoted = raw_spec
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(raw_spec);
            let mod_spec = unquoted.strip_suffix(".gld").unwrap_or(unquoted);
            if !mod_spec.is_empty()
                && !mod_spec.starts_with("std.")
                && mod_spec != "std"
                && mod_spec
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'/')
            {
                let rel_file = if mod_spec.contains('/') {
                    format!("{mod_spec}.gld")
                } else {
                    format!("{}.gld", mod_spec.replace('.', "/"))
                };
                let cand = base_dir.join(&rel_file);
                if cand.is_file() {
                    let canon = cand.canonicalize().unwrap_or_else(|_| cand.clone());
                    if !visited.contains(&canon) {
                        let sub_src = fs::read_to_string(&cand)
                            .map_err(|e| format!("failed to read imported module `{}`: {e}", cand.display()))?;
                        let expanded = bundle_local_imports(&cand, &sub_src, visited)?;
                        out.push_str(&expanded);
                        out.push('\n');
                    }
                    continue;
                }
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

pub fn compile_file_with_options(
    input_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
) -> Result<BuildArtifact, String> {
    compile_file_with_options_policy(input_path, target, cpu, tier, pgo_weights, trust::Policy::Legacy)
}

/// Same as [`compile_file_with_options`] with an explicit P7 admission policy.
pub fn compile_file_with_options_policy(
    input_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    policy: trust::Policy,
) -> Result<BuildArtifact, String> {
    let raw_src = fs::read_to_string(input_path)
        .map_err(|e| format!("failed to read `{}`: {e}", input_path.display()))?;
    let mut visited = std::collections::HashSet::new();
    let src = bundle_local_imports(input_path, &raw_src, &mut visited)?;
    let sf = SourceFile::new(input_path.display().to_string(), src.clone());
    compile_source_with_options_policy(&src, target, cpu, tier, pgo_weights, policy)
        .map_err(|d| d.render(&sf, true))
}

pub fn compile_file_to_path_with_options(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
) -> Result<BuildArtifact, String> {
    compile_file_to_path_with_symbols(
        input_path,
        output_path,
        target,
        cpu,
        tier,
        pgo_weights,
        false,
    )
}

pub fn compile_file_to_path_with_symbols(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    emit_symbols: bool,
) -> Result<BuildArtifact, String> {
    let raw_src = fs::read_to_string(input_path)
        .map_err(|e| format!("failed to read `{}`: {e}", input_path.display()))?;
    let mut visited = std::collections::HashSet::new();
    let src = bundle_local_imports(input_path, &raw_src, &mut visited)?;
    let sf = SourceFile::new(input_path.display().to_string(), src.clone());
    let artifact =
        compile_source_with_symbols(&src, target, cpu, tier, pgo_weights, emit_symbols)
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

pub fn disassemble_file(
    input_path: &Path,
    cpu: CpuFeatures,
    tier: OptTier,
    filter_fn: Option<&str>,
) -> Result<String, String> {
    let raw_src = fs::read_to_string(input_path)
        .map_err(|e| format!("failed to read `{}`: {e}", input_path.display()))?;
    let mut visited = std::collections::HashSet::new();
    let src = bundle_local_imports(input_path, &raw_src, &mut visited)?;
    let sf = SourceFile::new(input_path.display().to_string(), src.clone());
    disassemble_source(&src, cpu, tier, filter_fn).map_err(|d| d.render(&sf, true))
}

/// Compiles all `test "name" { ... }` blocks in `src` (optionally filtered by substring `filter`)
/// into a standalone native test-runner executable (`ELF64` / `PE32+`)!
pub fn compile_tests_source(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    filter: Option<&str>,
) -> Result<BuildArtifact, Diagnostic> {
    let t0 = Instant::now();
    let mut program = SinglePassCompiler::with_cpu_and_tier(src, target, cpu.clone(), tier)
        .with_test_mode(filter.map(|s| s.to_string()))
        .compile_unoptimized()?;
    let _ = tiers::optimize_program_with_tier(&mut program, tier, &cpu, None)?;
    let verified=verified::VerifiedProgram::new(&program)?.for_target(target)?;
    let verification_stats=verified.stats();
    let bytes = match target {
        TargetOs::LinuxX86_64 | TargetOs::WindowsX86_64 | TargetOs::BareMetalX86_64 => {
            CodegenX86_64::emit_verified(&verified, &cpu, false, tier == OptTier::O0)?
        }
        TargetOs::LinuxAarch64 => codegen_aarch64::emit_verified(&verified)?,
        TargetOs::LinuxRiscv64 => codegen_riscv64::emit_verified(&verified)?,
    };
    let compile_duration = t0.elapsed();
    Ok(BuildArtifact {
        bytes,
        program,
        cpu,
        tier,
        compile_duration,
        verification_stats,
    })
}

pub fn compile_tests_file_to_path(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    filter: Option<&str>,
) -> Result<BuildArtifact, String> {
    let raw_src = fs::read_to_string(input_path)
        .map_err(|e| format!("failed to read `{}`: {e}", input_path.display()))?;
    let mut visited = std::collections::HashSet::new();
    let src = bundle_local_imports(input_path, &raw_src, &mut visited)?;
    let sf = SourceFile::new(input_path.display().to_string(), src.clone());
    let artifact = compile_tests_source(&src, target, cpu, tier, filter)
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
