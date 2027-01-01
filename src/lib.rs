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
pub mod process_budget;
mod program_clone;
mod verifier_budget;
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
pub mod input_budgets;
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
use input_budgets::{
    read_string as read_bounded_string, BudgetError, ReadError, GLD_FILE_MAX_BYTES,
    IMPORT_AGGREGATE_MAX_BYTES, IMPORT_MAX_DEPTH, IMPORT_MAX_MODULES, InvocationBudget,
};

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

fn preflight_source_budget(src: &str, budget: &InvocationBudget) -> Result<(), Diagnostic> {
    budget.ensure_source_capacity(src.len()).map_err(|error| {
        budget.resource_diagnostic(span::Span::new(0, 0), &error)
    })
}

fn preflight_file_source_budget_with_budget(
    path: &Path,
    budget: &InvocationBudget,
) -> Result<(), String> {
    if let Some(error) = budget.failure() {
        // Import ingestion has already charged every unique source buffer.
        // Do not charge the bundled copy again or clone it just to render an
        // already-rejected diagnostic.  Form the display name only on this
        // error path; successful invocations must charge before path clones.
        let diagnostic = budget.resource_diagnostic(span::Span::new(0, 0), &error);
        return Err(diagnostic.render(
            &SourceFile::new(path.display().to_string(), ""),
            true,
        ));
    }
    Ok(())
}

fn import_budget_error(budget: &InvocationBudget, error: BudgetError) -> String {
    budget
        .resource_diagnostic(span::Span::new(0, 0), &error)
        .render(&SourceFile::new(String::new(), String::new()), true)
}

/// Select the tier entry point according to the public invocation API.  The
/// budget-free options entry points historically create a default frontend
/// budget, but must not start charging Phase B merely because that budget is
/// present.  Only the explicit `*_with_budget` APIs opt into transactional
/// Phase-B accounting; both modes still share the frontend's budget handle.
fn optimize_program_for_invocation(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
    policy: trust::Policy,
    budget: &InvocationBudget,
    budgeted: bool,
) -> Result<SuperoptReport, Diagnostic> {
    if budgeted {
        tiers::optimize_program_with_tier_policy_with_budget(
            prog, tier, cpu, pgo_weights, policy, budget,
        )
    } else {
        tiers::optimize_program_with_tier_policy(prog, tier, cpu, pgo_weights, policy)
    }
}

/// Charge the owned source/path copy made for diagnostic rendering before any
/// `SourceFile` allocation.  The path display conversion can expand invalid
/// Unicode to three UTF-8 bytes per input byte, so use that conservative bound
/// and checked arithmetic for the combined allocation.
fn charge_source_file_clone(
    budget: &InvocationBudget,
    src: &str,
    path: &Path,
) -> Result<(), BudgetError> {
    let path_bytes = path
        .as_os_str()
        .len()
        .checked_mul(3)
        .ok_or_else(|| BudgetError::overflow("source diagnostic path byte count overflow"))?;
    let amount = src
        .len()
        .checked_add(path_bytes)
        .ok_or_else(|| BudgetError::overflow("source diagnostic clone byte count overflow"))?;
    budget.charge_allocation_bytes(amount)
}

fn charge_named_source_clone(
    budget: &InvocationBudget,
    src: &str,
    name: &str,
) -> Result<(), BudgetError> {
    let amount = src
        .len()
        .checked_add(name.len())
        .ok_or_else(|| BudgetError::overflow("source diagnostic clone byte count overflow"))?;
    budget.charge_allocation_bytes(amount)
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

pub fn compile_source_with_budget(
    src: &str,
    target: TargetOs,
    budget: InvocationBudget,
) -> Result<BuildArtifact, Diagnostic> {
    compile_source_with_options_and_budget(
        src,
        target,
        CpuFeatures::baseline(),
        OptTier::O2,
        None,
        budget,
    )
}

/// Compile with an explicitly injected frontend invocation budget.  The
/// existing options entry point delegates here with a fresh default budget;
/// callers which need adversarial limits can share one budget across nested
/// frontend work without changing the public options API.
pub fn compile_source_with_options_and_budget(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    budget: InvocationBudget,
) -> Result<BuildArtifact, Diagnostic> {
    compile_source_with_symbols_and_budget(
        src, target, cpu, tier, pgo_weights, false, budget,
    )
}

pub fn compile_source_with_symbols(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    emit_symbols: bool,
) -> Result<BuildArtifact, Diagnostic> {
    compile_source_with_symbols_policy(
        src, target, cpu, tier, pgo_weights, emit_symbols, trust::Policy::Legacy,
    )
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
    compile_source_with_symbols_and_budget_policy(
        src, target, cpu, tier, pgo_weights, emit_symbols, InvocationBudget::new(), policy, false, false,
    )
}

pub fn compile_source_with_symbols_and_budget(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    emit_symbols: bool,
    budget: InvocationBudget,
) -> Result<BuildArtifact, Diagnostic> {
    compile_source_with_symbols_and_budget_policy(
        src, target, cpu, tier, pgo_weights, emit_symbols, budget, trust::Policy::Legacy, false, true,
    )
}

fn compile_source_with_symbols_and_budget_policy(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    emit_symbols: bool,
    budget: InvocationBudget,
    policy: trust::Policy,
    source_precharged: bool,
    budgeted: bool,
) -> Result<BuildArtifact, Diagnostic> {
    let t0 = Instant::now();
    let tier_budget = budget.clone();
    let compiler = if source_precharged {
        SinglePassCompiler::with_cpu_and_tier_and_precharged_budget(
            src,
            target,
            cpu.clone(),
            tier,
            budget,
        )
    } else {
        SinglePassCompiler::with_cpu_and_tier_and_budget(
            src,
            target,
            cpu.clone(),
            tier,
            budget,
        )
    };
    let mut program = compiler.compile_unoptimized()?;
    // Budget-free path (P2 S3): the optimizer's final structural pass is the
    // revision's verification; no second pass. The budgeted path is unchanged.
    let revision=if budgeted {
        let _ = optimize_program_for_invocation(
            &mut program, tier, &cpu, pgo_weights, policy, &tier_budget, true,
        )?;
        verified::VerifiedRevision::new_with_budget(program,&tier_budget)?
    } else {
        let (_, facts) = tiers::optimize_program_with_tier_policy_facts(
            &mut program, tier, &cpu, pgo_weights, policy,
        )?;
        verified::VerifiedRevision::from_verified_facts(program, facts)
    };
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
    disassemble_source_with_budget_and_source_charge(
        src, cpu, tier, filter_fn, InvocationBudget::new(), false, false,
    )
}

pub fn disassemble_source_with_budget(
    src: &str,
    cpu: CpuFeatures,
    tier: OptTier,
    filter_fn: Option<&str>,
    budget: InvocationBudget,
) -> Result<String, Diagnostic> {
    disassemble_source_with_budget_and_source_charge(src, cpu, tier, filter_fn, budget, false, true)
}

fn disassemble_source_with_budget_and_source_charge(
    src: &str,
    cpu: CpuFeatures,
    tier: OptTier,
    filter_fn: Option<&str>,
    budget: InvocationBudget,
    source_precharged: bool,
    budgeted: bool,
) -> Result<String, Diagnostic> {
    let tier_budget = budget.clone();
    let compiler = if source_precharged {
        SinglePassCompiler::with_cpu_and_tier_and_precharged_budget(
            src,
            TargetOs::LinuxX86_64,
            cpu.clone(),
            tier,
            budget,
        )
    } else {
        SinglePassCompiler::with_cpu_and_tier_and_budget(
            src,
            TargetOs::LinuxX86_64,
            cpu.clone(),
            tier,
            budget,
        )
    };
    let mut program = compiler.compile_unoptimized()?;
    sir_verify::verify_program(&program)?;
    let _ = optimize_program_for_invocation(
        &mut program, tier, &cpu, None, trust::Policy::Legacy, &tier_budget, budgeted,
    )?;
    sir_verify::verify_program(&program)?;
    CodegenX86_64::try_disassemble_program(&program, &cpu, filter_fn)
}

/// Compiles source to `CompiledProgram` SIR at a specific `OptTier` (used by `inspect`, `trust`, and fuzzing).
pub fn compile_to_sir_with_tier(src: &str, tier: OptTier) -> Result<CompiledProgram, String> {
    compile_to_sir_with_tier_and_budget_policy(
        src, tier, InvocationBudget::new(), trust::Policy::Legacy, false,
    )
}

pub fn compile_to_sir_with_tier_and_budget(
    src: &str,
    tier: OptTier,
    budget: InvocationBudget,
) -> Result<CompiledProgram, String> {
    compile_to_sir_with_tier_and_budget_policy(src, tier, budget, trust::Policy::Legacy, true)
}

/// Same as [`compile_to_sir_with_tier`] with an explicit P7 admission policy.
pub fn compile_to_sir_with_tier_policy(
    src: &str,
    tier: OptTier,
    policy: trust::Policy,
) -> Result<CompiledProgram, String> {
    compile_to_sir_with_tier_and_budget_policy(src, tier, InvocationBudget::new(), policy, false)
}

fn compile_to_sir_with_tier_and_budget_policy(
    src: &str,
    tier: OptTier,
    budget: InvocationBudget,
    policy: trust::Policy,
    budgeted: bool,
) -> Result<CompiledProgram, String> {
    if let Err(diagnostic) = preflight_source_budget(src, &budget) {
        return Err(diagnostic.render(&SourceFile::new("<sir>".to_string(), ""), false));
    }
    charge_named_source_clone(&budget, src, "<sir>").map_err(|error| {
        budget
            .resource_diagnostic(span::Span::new(0, 0), &error)
            .render(&SourceFile::new("<sir>".to_string(), ""), false)
    })?;
    let sf = SourceFile::new("<sir>".to_string(), src.to_string());
    let tier_budget = budget.clone();
    let mut prog = SinglePassCompiler::with_cpu_and_tier_and_budget(
        src,
        TargetOs::LinuxX86_64,
        CpuFeatures::baseline(),
        tier,
        budget,
    )
    .compile_unoptimized()
    .map_err(|d| d.render(&sf, false))?;
    sir_verify::verify_program(&prog).map_err(|d| d.render(&sf,false))?;
    let _ = optimize_program_for_invocation(
        &mut prog,
        tier,
        &CpuFeatures::baseline(),
        None,
        policy,
        &tier_budget,
        budgeted,
    )
    .map_err(|d| d.render(&sf, false))?;
    sir_verify::verify_program(&prog).map_err(|d| d.render(&sf,false))?;
    Ok(prog)
}

pub fn compile_to_sir_with_tier_and_report(
    src: &str,
    tier: OptTier,
    cpu: &CpuFeatures,
) -> Result<(CompiledProgram, SuperoptReport), String> {
    let budget = InvocationBudget::new();
    if let Err(diagnostic) = preflight_source_budget(src, &budget) {
        return Err(diagnostic.render(&SourceFile::new("<sir>".to_string(), ""), false));
    }
    charge_named_source_clone(&budget, src, "<sir>").map_err(|error| {
        budget
            .resource_diagnostic(span::Span::new(0, 0), &error)
            .render(&SourceFile::new("<sir>".to_string(), ""), false)
    })?;
    let sf = SourceFile::new("<sir>".to_string(), src.to_string());
    let tier_budget = budget.clone();
    let mut prog =
        SinglePassCompiler::with_cpu_and_tier_and_budget(src, TargetOs::LinuxX86_64, cpu.clone(), tier, budget)
            .compile_unoptimized()
            .map_err(|d| d.render(&sf, false))?;
    sir_verify::verify_program(&prog).map_err(|d| d.render(&sf,false))?;
    let rep = optimize_program_for_invocation(
        &mut prog,
        tier,
        cpu,
        None,
        trust::Policy::Legacy,
        &tier_budget,
        false,
    )
    .map_err(|d| d.render(&sf, false))?;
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

pub fn read_gld_source(path: &Path) -> Result<String, String> {
    read_bounded_string(path, GLD_FILE_MAX_BYTES).map_err(|error| {
        let detail = match error {
            ReadError::TooLarge => {
                format!("file exceeds the {GLD_FILE_MAX_BYTES} byte limit")
            }
            ReadError::Io(error) => error.to_string(),
        };
        format!("failed to read `{}`: {detail}", path.display())
    })
}

#[derive(Clone, Copy)]
struct ImportLimits {
    file_bytes: u64,
    source_bytes: u64,
    output_bytes: u64,
    modules: usize,
    depth: usize,
}

impl Default for ImportLimits {
    fn default() -> Self {
        Self {
            file_bytes: GLD_FILE_MAX_BYTES,
            source_bytes: IMPORT_AGGREGATE_MAX_BYTES,
            output_bytes: IMPORT_AGGREGATE_MAX_BYTES,
            modules: IMPORT_MAX_MODULES,
            depth: IMPORT_MAX_DEPTH,
        }
    }
}

#[derive(Default)]
struct ImportState {
    modules: usize,
    source_bytes: u64,
    output_bytes: u64,
    limits: ImportLimits,
    // This is a clone of the one invocation budget, not a per-module budget.
    // It shares the same Arc/Mutex counters as the subsequent frontend lexer.
    budget: Option<InvocationBudget>,
}

impl ImportState {
    fn check_module(&self, depth: usize) -> Result<(), String> {
        if let Some(budget) = &self.budget {
            budget.ensure_ok().map_err(|error| import_budget_error(budget, error))?;
        }
        if depth > self.limits.depth {
            return Err(format!(
                "import depth exceeds the {} limit",
                self.limits.depth
            ));
        }
        if self.modules >= self.limits.modules {
            return Err(format!(
                "import module count exceeds the {} limit",
                self.limits.modules
            ));
        }
        Ok(())
    }

    fn register_module(&mut self, source_len: usize, depth: usize) -> Result<(), String> {
        self.check_module(depth)?;
        let source_len_u64 = u64::try_from(source_len)
            .map_err(|_| "import source byte count overflow".to_string())?;
        let source_bytes = self
            .source_bytes
            .checked_add(source_len_u64)
            .ok_or_else(|| "import source byte count overflow".to_string())?;
        if source_bytes > self.limits.source_bytes {
            return Err(format!(
                "aggregate import source exceeds the {} byte limit",
                self.limits.source_bytes
            ));
        }
        if let Some(budget) = &self.budget {
            // Charge each unique module once.  Repeated and cyclic edges are
            // skipped by `visited` before this method is called, so they cannot
            // amplify either this counter or the later frontend work counters.
            budget
                .charge_source_bytes(source_len)
                .map_err(|error| import_budget_error(budget, error))?;
        }
        self.modules = self
            .modules
            .checked_add(1)
            .ok_or_else(|| "import module count overflow".to_string())?;
        self.source_bytes = source_bytes;
        Ok(())
    }

    fn append(&mut self, out: &mut String, text: &str) -> Result<(), String> {
        if let Some(budget) = &self.budget {
            budget.ensure_ok().map_err(|error| import_budget_error(budget, error))?;
        }
        let text_len = u64::try_from(text.len())
            .map_err(|_| "bundled import byte count overflow".to_string())?;
        let output_bytes = self
            .output_bytes
            .checked_add(text_len)
            .ok_or_else(|| "bundled import byte count overflow".to_string())?;
        if output_bytes > self.limits.output_bytes {
            return Err(format!(
                "bundled import output exceeds the {} byte limit",
                self.limits.output_bytes
            ));
        }
        let needed = out
            .len()
            .checked_add(text.len())
            .ok_or_else(|| "bundled import byte count overflow".to_string())?;
        let grow = needed.saturating_sub(out.capacity());
        if let Some(budget) = &self.budget {
            // Charge the capacity which will actually be added, not the whole
            // output again on every append.  The existing output_bytes guard
            // remains a compatibility limit; this is the same invocation's
            // shared allocation counter, not a second allowance.
            budget
                .charge_allocation_bytes(grow)
                .map_err(|error| import_budget_error(budget, error))?;
        }
        out.try_reserve_exact(text.len()).map_err(|_| {
            let error = BudgetError::allocation_failed("cannot grow bundled import output");
            if let Some(budget) = &self.budget {
                budget.record_failure(error.clone());
                import_budget_error(budget, error)
            } else {
                error.message
            }
        })?;
        out.push_str(text);
        self.output_bytes = output_bytes;
        Ok(())
    }
}

fn read_imported_source(
    path: &Path,
    max_bytes: u64,
    file_bytes: u64,
    aggregate_bytes: u64,
) -> Result<String, String> {
    read_bounded_string(path, max_bytes).map_err(|error| {
        let detail = match error {
            ReadError::TooLarge if max_bytes < file_bytes => {
                format!("aggregate import source exceeds the {aggregate_bytes} byte limit")
            }
            ReadError::TooLarge => format!("file exceeds the {file_bytes} byte limit"),
            ReadError::Io(error) => error.to_string(),
        };
        format!(
            "failed to read imported module `{}`: {detail}",
            path.display()
        )
    })
}

#[cfg(test)]
fn bundle_local_imports(
    entry_path: &Path,
    raw_src: &str,
    visited: &mut std::collections::HashSet<std::path::PathBuf>,
) -> Result<String, String> {
    bundle_local_imports_with_limits(
        entry_path,
        raw_src,
        visited,
        ImportLimits::default(),
    )
}

fn bundle_local_imports_with_budget(
    entry_path: &Path,
    raw_src: &str,
    visited: &mut std::collections::HashSet<std::path::PathBuf>,
    budget: &InvocationBudget,
) -> Result<String, String> {
    bundle_local_imports_with_limits_and_budget(
        entry_path,
        raw_src,
        visited,
        ImportLimits::default(),
        Some(budget.clone()),
    )
}

#[cfg(test)]
fn bundle_local_imports_with_limits(
    entry_path: &Path,
    raw_src: &str,
    visited: &mut std::collections::HashSet<std::path::PathBuf>,
    limits: ImportLimits,
) -> Result<String, String> {
    bundle_local_imports_with_limits_and_budget(entry_path, raw_src, visited, limits, None)
}

fn bundle_local_imports_with_limits_and_budget(
    entry_path: &Path,
    raw_src: &str,
    visited: &mut std::collections::HashSet<std::path::PathBuf>,
    limits: ImportLimits,
    budget: Option<InvocationBudget>,
) -> Result<String, String> {
    if let Some(budget) = &budget {
        budget.ensure_ok().map_err(|error| import_budget_error(budget, error))?;
    }
    let raw_source_len = u64::try_from(raw_src.len())
        .map_err(|_| "import source byte count overflow".to_string())?;
    if raw_source_len > limits.file_bytes {
        return Err(format!("file exceeds the {} byte limit", limits.file_bytes));
    }
    let mut state = ImportState {
        limits,
        budget,
        ..ImportState::default()
    };
    state.register_module(raw_src.len(), 0)?;
    let mut out = String::new();
    bundle_local_imports_inner(
        entry_path,
        raw_src,
        visited,
        0,
        &mut state,
        &mut out,
    )?;
    Ok(out)
}

fn bundle_local_imports_inner(
    entry_path: &Path,
    raw_src: &str,
    visited: &mut std::collections::HashSet<std::path::PathBuf>,
    depth: usize,
    state: &mut ImportState,
    out: &mut String,
) -> Result<(), String> {
    if let Ok(canon) = entry_path.canonicalize() {
        visited.insert(canon);
    }
    let base_dir = entry_path.parent().unwrap_or_else(|| Path::new("."));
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
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.' || b == b'/')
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
                        let next_depth = depth
                            .checked_add(1)
                            .ok_or_else(|| "import depth overflow".to_string())?;
                        // Check count and depth before reading the next file.
                        state.check_module(next_depth)?;
                        let limits = state.limits;
                        let remaining = limits
                            .source_bytes
                            .saturating_sub(state.source_bytes);
                        let max_bytes = limits.file_bytes.min(remaining);
                        let sub_src = read_imported_source(
                            &cand,
                            max_bytes,
                            limits.file_bytes,
                            limits.source_bytes,
                        )?;
                        state.register_module(sub_src.len(), next_depth)?;
                        bundle_local_imports_inner(
                            &cand,
                            &sub_src,
                            visited,
                            next_depth,
                            state,
                            out,
                        )?;
                        state.append(out, "\n")?;
                    }
                    continue;
                }
            }
        }
        state.append(out, line)?;
        state.append(out, "\n")?;
    }
    Ok(())
}

/// Read a Golda file and inline its local imports using the standard import
/// budget.  File compilation APIs use this same source preparation; keeping it
/// available to the CLI also makes `golda check` validate the complete module
/// rather than parsing an unresolved `import` statement as a syntax error.
pub fn read_bundled_gld_source(input_path: &Path) -> Result<String, String> {
    let raw_src = read_gld_source(input_path)?;
    let budget = InvocationBudget::new_for_imports();
    let mut visited = std::collections::HashSet::new();
    let src = bundle_local_imports_with_budget(input_path, &raw_src, &mut visited, &budget)?;
    preflight_file_source_budget_with_budget(input_path, &budget)?;
    charge_source_file_clone(&budget, &src, input_path)
        .map_err(|error| import_budget_error(&budget, error))?;
    Ok(src)
}

pub fn compile_file_with_options(
    input_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
) -> Result<BuildArtifact, String> {
    compile_file_with_options_policy(
        input_path, target, cpu, tier, pgo_weights, trust::Policy::Legacy,
    )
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
    compile_file_with_options_policy_and_budget(
        input_path,
        target,
        cpu,
        tier,
        pgo_weights,
        policy,
        InvocationBudget::new_for_imports(),
        false,
    )
}

/// Compile a file with an explicitly injected invocation budget.  The budget is
/// created by the caller once and is shared by every imported module and by the
/// bundled frontend lexer.
pub fn compile_file_with_options_and_budget(
    input_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    budget: InvocationBudget,
) -> Result<BuildArtifact, String> {
    compile_file_with_options_policy_and_budget(
        input_path,
        target,
        cpu,
        tier,
        pgo_weights,
        trust::Policy::Legacy,
        budget,
        true,
    )
}

fn compile_file_with_options_policy_and_budget(
    input_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    policy: trust::Policy,
    budget: InvocationBudget,
    budgeted: bool,
) -> Result<BuildArtifact, String> {
    let raw_src = read_gld_source(input_path)?;
    let mut visited = std::collections::HashSet::new();
    let src = bundle_local_imports_with_budget(input_path, &raw_src, &mut visited, &budget)?;
    preflight_file_source_budget_with_budget(input_path, &budget)?;
    charge_source_file_clone(&budget, &src, input_path)
        .map_err(|error| import_budget_error(&budget, error))?;
    let sf = SourceFile::new(input_path.display().to_string(), src.clone());
    compile_source_with_symbols_and_budget_policy(
        &src, target, cpu, tier, pgo_weights, false, budget, policy, true, budgeted,
    )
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
    compile_file_to_path_with_symbols_and_budget_inner(
        input_path,
        output_path,
        target,
        cpu,
        tier,
        pgo_weights,
        emit_symbols,
        InvocationBudget::new_for_imports(),
        false,
    )
}

pub fn compile_file_to_path_with_symbols_and_budget(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    emit_symbols: bool,
    budget: InvocationBudget,
) -> Result<BuildArtifact, String> {
    compile_file_to_path_with_symbols_and_budget_inner(
        input_path,
        output_path,
        target,
        cpu,
        tier,
        pgo_weights,
        emit_symbols,
        budget,
        true,
    )
}

fn compile_file_to_path_with_symbols_and_budget_inner(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<&HashMap<String, u64>>,
    emit_symbols: bool,
    budget: InvocationBudget,
    budgeted: bool,
) -> Result<BuildArtifact, String> {
    let raw_src = read_gld_source(input_path)?;
    let mut visited = std::collections::HashSet::new();
    let src = bundle_local_imports_with_budget(input_path, &raw_src, &mut visited, &budget)?;
    preflight_file_source_budget_with_budget(input_path, &budget)?;
    charge_source_file_clone(&budget, &src, input_path)
        .map_err(|error| import_budget_error(&budget, error))?;
    let sf = SourceFile::new(input_path.display().to_string(), src.clone());
    let artifact = compile_source_with_symbols_and_budget_policy(
        &src,
        target,
        cpu,
        tier,
        pgo_weights,
        emit_symbols,
        budget,
        trust::Policy::Legacy,
        true,
        budgeted,
    )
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
    disassemble_file_with_budget_inner(
        input_path,
        cpu,
        tier,
        filter_fn,
        InvocationBudget::new_for_imports(),
        false,
    )
}

pub fn disassemble_file_with_budget(
    input_path: &Path,
    cpu: CpuFeatures,
    tier: OptTier,
    filter_fn: Option<&str>,
    budget: InvocationBudget,
) -> Result<String, String> {
    disassemble_file_with_budget_inner(input_path, cpu, tier, filter_fn, budget, true)
}

fn disassemble_file_with_budget_inner(
    input_path: &Path,
    cpu: CpuFeatures,
    tier: OptTier,
    filter_fn: Option<&str>,
    budget: InvocationBudget,
    budgeted: bool,
) -> Result<String, String> {
    let raw_src = read_gld_source(input_path)?;
    let mut visited = std::collections::HashSet::new();
    let src = bundle_local_imports_with_budget(input_path, &raw_src, &mut visited, &budget)?;
    preflight_file_source_budget_with_budget(input_path, &budget)?;
    charge_source_file_clone(&budget, &src, input_path)
        .map_err(|error| import_budget_error(&budget, error))?;
    let sf = SourceFile::new(input_path.display().to_string(), src.clone());
    disassemble_source_with_budget_and_source_charge(
        &src, cpu, tier, filter_fn, budget, true, budgeted,
    )
    .map_err(|d| d.render(&sf, true))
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
    compile_tests_source_with_budget_and_source_charge(
        src, target, cpu, tier, filter, InvocationBudget::new(), false, false,
    )
}

pub fn compile_tests_source_with_budget(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    filter: Option<&str>,
    budget: InvocationBudget,
) -> Result<BuildArtifact, Diagnostic> {
    compile_tests_source_with_budget_and_source_charge(
        src, target, cpu, tier, filter, budget, false, true,
    )
}

fn compile_tests_source_with_budget_and_source_charge(
    src: &str,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    filter: Option<&str>,
    budget: InvocationBudget,
    source_precharged: bool,
    budgeted: bool,
) -> Result<BuildArtifact, Diagnostic> {
    let t0 = Instant::now();
    let tier_budget = budget.clone();
    let compiler = if source_precharged {
        SinglePassCompiler::with_cpu_and_tier_and_precharged_budget(src, target, cpu.clone(), tier, budget)
    } else {
        SinglePassCompiler::with_cpu_and_tier_and_budget(src, target, cpu.clone(), tier, budget)
    };
    let mut program = compiler
        .with_test_mode(filter.map(|s| s.to_string()))
        .compile_unoptimized()?;
    let _ = optimize_program_for_invocation(
        &mut program,
        tier,
        &cpu,
        None,
        trust::Policy::Legacy,
        &tier_budget,
        budgeted,
    )?;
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
    compile_tests_file_to_path_with_budget_inner(
        input_path,
        output_path,
        target,
        cpu,
        tier,
        filter,
        InvocationBudget::new_for_imports(),
        false,
    )
}

pub fn compile_tests_file_to_path_with_budget(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    filter: Option<&str>,
    budget: InvocationBudget,
) -> Result<BuildArtifact, String> {
    compile_tests_file_to_path_with_budget_inner(
        input_path, output_path, target, cpu, tier, filter, budget, true,
    )
}

fn compile_tests_file_to_path_with_budget_inner(
    input_path: &Path,
    output_path: &Path,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    filter: Option<&str>,
    budget: InvocationBudget,
    budgeted: bool,
) -> Result<BuildArtifact, String> {
    let raw_src = read_gld_source(input_path)?;
    let mut visited = std::collections::HashSet::new();
    let src = bundle_local_imports_with_budget(input_path, &raw_src, &mut visited, &budget)?;
    preflight_file_source_budget_with_budget(input_path, &budget)?;
    charge_source_file_clone(&budget, &src, input_path)
        .map_err(|error| import_budget_error(&budget, error))?;
    let sf = SourceFile::new(input_path.display().to_string(), src.clone());
    let artifact = compile_tests_source_with_budget_and_source_charge(
        &src, target, cpu, tier, filter, budget, true, budgeted,
    )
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

#[cfg(test)]
mod import_budget_tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "golda_import_budget_{}_{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn limits(source_bytes: u64, output_bytes: u64, modules: usize, depth: usize) -> ImportLimits {
        ImportLimits {
            file_bytes: 1024,
            source_bytes,
            output_bytes,
            modules,
            depth,
        }
    }

    fn bundle(
        entry: &Path,
        raw: &str,
        limits: ImportLimits,
    ) -> Result<String, String> {
        bundle_local_imports_with_limits(entry, raw, &mut HashSet::new(), limits)
    }

    // This is the pre-Phase-2 algorithm, retained only as a test oracle.
    fn reference_bundle(
        entry_path: &Path,
        raw_src: &str,
        visited: &mut HashSet<PathBuf>,
    ) -> String {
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
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.' || b == b'/')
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
                            let sub_src = std::fs::read_to_string(&cand).unwrap();
                            let expanded = reference_bundle(&cand, &sub_src, visited);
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
        out
    }

    #[test]
    fn default_limits_come_from_the_central_budget_module() {
        let limits = ImportLimits::default();
        assert_eq!(limits.file_bytes, GLD_FILE_MAX_BYTES);
        assert_eq!(limits.source_bytes, IMPORT_AGGREGATE_MAX_BYTES);
        assert_eq!(limits.output_bytes, IMPORT_AGGREGATE_MAX_BYTES);
        assert_eq!(limits.modules, IMPORT_MAX_MODULES);
        assert_eq!(limits.depth, IMPORT_MAX_DEPTH);
    }

    #[test]
    fn recursive_boundaries_are_exact() {
        let dir = TempDir::new();
        let entry = dir.0.join("entry.gld");
        let raw = "import \"leaf\"\n";
        let leaf = "// leaf\n";
        std::fs::write(&entry, raw).unwrap();
        std::fs::write(dir.0.join("leaf.gld"), leaf).unwrap();
        let source_exact = (raw.len() + leaf.len()) as u64;
        let output_exact = (leaf.len() + 1) as u64;

        let exact = bundle(
            &entry,
            raw,
            limits(source_exact, output_exact, 2, 1),
        )
        .unwrap();
        assert_eq!(exact, "// leaf\n\n");

        let count_over = bundle(&entry, raw, limits(source_exact, output_exact, 1, 1))
            .unwrap_err();
        assert!(count_over.contains("module count"), "{count_over}");

        let depth_over = bundle(&entry, raw, limits(source_exact, output_exact, 2, 0))
            .unwrap_err();
        assert!(depth_over.contains("depth"), "{depth_over}");

        let source_over = bundle(
            &entry,
            raw,
            limits(source_exact - 1, output_exact, 2, 1),
        )
        .unwrap_err();
        assert!(source_over.contains("aggregate import source"), "{source_over}");

        let output_over = bundle(
            &entry,
            raw,
            limits(source_exact, output_exact - 1, 2, 1),
        )
        .unwrap_err();
        assert!(output_over.contains("bundled import output"), "{output_over}");
    }

    #[test]
    fn shared_output_matches_the_original_cyclic_and_diamond_expansion() {
        let dir = TempDir::new();
        let entry = dir.0.join("entry.gld");
        let raw = "entry before\nimport \"left\"\nimport \"right\"\nentry after\n";
        std::fs::write(&entry, raw).unwrap();
        std::fs::write(
            dir.0.join("left.gld"),
            "left before\nimport \"shared\"\nimport \"entry\"\nleft after\n",
        )
        .unwrap();
        std::fs::write(
            dir.0.join("right.gld"),
            "right before\nimport \"shared\"\nright after\n",
        )
        .unwrap();
        std::fs::write(dir.0.join("shared.gld"), "shared\n").unwrap();

        let expected = reference_bundle(&entry, raw, &mut HashSet::new());
        let actual = bundle(
            &entry,
            raw,
            limits(1024, 1024, 16, 16),
        )
        .unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn imported_file_limit_is_distinct_from_aggregate_limit() {
        let dir = TempDir::new();
        let entry = dir.0.join("entry.gld");
        let raw = "import \"leaf\"\n";
        std::fs::write(&entry, raw).unwrap();
        std::fs::write(dir.0.join("leaf.gld"), "12345678901234567890").unwrap();

        let error = bundle(
            &entry,
            raw,
            ImportLimits {
                file_bytes: 14,
                ..limits(1024, 1024, 2, 1)
            },
        )
        .unwrap_err();
        assert!(error.contains("file exceeds the 14 byte limit"), "{error}");
    }

    #[test]
    fn oversized_import_is_a_diagnostic() {
        let dir = TempDir::new();
        let entry = dir.0.join("entry.gld");
        let raw = "import \"oversized\"\n";
        std::fs::write(&entry, raw).unwrap();
        let oversized = dir.0.join("oversized.gld");
        let file = std::fs::File::create(&oversized).unwrap();
        file.set_len(GLD_FILE_MAX_BYTES + 1).unwrap();

        let error = bundle_local_imports(&entry, raw, &mut HashSet::new()).unwrap_err();
        assert!(error.contains("failed to read imported module"), "{error}");
        assert!(error.contains("byte limit"), "{error}");
    }

    #[test]
    fn phase4_import_budget_is_shared_and_charges_only_unique_modules() {
        let dir = TempDir::new();
        let entry = dir.0.join("entry.gld");
        let raw = "import \"a\"\nimport \"a\"\nimport \"entry\"\n";
        let imported = "imported declaration\n";
        std::fs::write(&entry, raw).unwrap();
        std::fs::write(dir.0.join("a.gld"), imported).unwrap();

        let budget = InvocationBudget::new_for_imports();
        assert_eq!(budget.limits().source_bytes, IMPORT_AGGREGATE_MAX_BYTES);
        let actual = bundle_local_imports_with_budget(
            &entry,
            raw,
            &mut HashSet::new(),
            &budget,
        )
        .unwrap();
        let expected = reference_bundle(&entry, raw, &mut HashSet::new());
        assert_eq!(actual, expected);
        // The duplicate edge and the entry back-edge are not registered or
        // charged again; the single budget still reaches the frontend.
        assert_eq!(budget.snapshot().0 as usize, raw.len() + imported.len());
    }
}
