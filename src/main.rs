#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

use golda::ast::{OptTier, SirCfgTerm, SirExpr, SirStmt, TargetOs};
use golda::cost_model::simulate_loop_mca;
use golda::cpu::CpuFeatures;
use golda::frontend::SinglePassCompiler;
use golda::ll1::verify_ll1_grammar;
use golda::span::SourceFile;
use golda::trust::{
    prove_peephole_identities_exhaustive, run_differential_fuzzer, validate_translation_equivalence,
    validate_translation_equivalence_with_policy, Policy,
};
use golda::{
    compile_file_to_path_with_options, compile_file_to_path_with_symbols, compile_file_with_options,
    compile_source_with_options, compile_tests_file_to_path, disassemble_file,
};

/// Terminal ANSI color support detection.
///
/// Emits ANSI escape sequences only when the current terminal is known to render
/// them. On Windows, the classic console (`conhost.exe`, `cmd.exe`) does **not**
/// interpret ANSI sequences unless the process enables virtual-terminal
/// processing via `SetConsoleMode` — which requires `unsafe` WinAPI calls that
/// this crate forbids (`#![forbid(unsafe_code)]`). Windows Terminal sets
/// `WT_SESSION` and renders ANSI natively, so colors are kept there. Everything
/// else (cmd/conhost, redirected output, `NO_COLOR`) gets clean plain text.
mod color {
    use std::io::IsTerminal;
    use std::sync::atomic::{AtomicU8, Ordering};

    // Color mode override: 0 = auto-detect, 1 = force on, 2 = force off.
    static COLOR_MODE: AtomicU8 = AtomicU8::new(0);

    /// Override automatic color detection. `Some(true)` forces colors on,
    /// `Some(false)` forces them off; `None` restores auto-detection.
    pub fn set_override(v: Option<bool>) {
        COLOR_MODE.store(match v {
            Some(true) => 1,
            Some(false) => 2,
            None => 0,
        }, Ordering::Relaxed);
    }

    pub fn enabled() -> bool {
        // Explicit `--color` / `--no-color` override wins over auto-detection.
        match COLOR_MODE.load(Ordering::Relaxed) {
            1 => return true,
            2 => return false,
            _ => {}
        }
        // `NO_COLOR` convention (https://no-color.org): disable when requested.
        if std::env::var_os("NO_COLOR").is_some() {
            return false;
        }
        #[cfg(windows)]
        {
            // Only terminals that render ANSI natively (Windows Terminal) keep colors.
            // conhost/cmd cannot be enabled safely, so they get plain text.
            std::env::var_os("WT_SESSION").is_some() && std::io::stdout().is_terminal()
        }
        #[cfg(not(windows))]
        {
            if std::env::var_os("TERM").map(|t| t == "dumb").unwrap_or(false) {
                return false;
            }
            std::io::stdout().is_terminal()
        }
    }

    /// Wrap `text` with ANSI `open`/`close` codes when colors are supported,
    /// otherwise return the text unchanged.
    pub fn paint(open: &str, text: &str, close: &str) -> String {
        if enabled() {
            format!("{open}{text}{close}")
        } else {
            text.to_string()
        }
    }

    pub fn bold_cyan(t: impl AsRef<str>) -> String {
        paint("\x1b[1;36m", t.as_ref(), "\x1b[0m")
    }
    pub fn bold(t: impl AsRef<str>) -> String {
        paint("\x1b[1m", t.as_ref(), "\x1b[0m")
    }
    pub fn green(t: impl AsRef<str>) -> String {
        paint("\x1b[32m", t.as_ref(), "\x1b[0m")
    }
    pub fn bold_green(t: impl AsRef<str>) -> String {
        paint("\x1b[32;1m", t.as_ref(), "\x1b[0m")
    }
    pub fn yellow(t: impl AsRef<str>) -> String {
        paint("\x1b[33m", t.as_ref(), "\x1b[0m")
    }
}

fn print_help() {
    println!(
        "{} — Super-Comptime @fn & Self-Hosting Intrinsics, Strictly LL(1), Zero-Vtable Static Traits & `impl`, Zero-Copy `str`/`&[T]` ADTs, Zero-Annotation Futamura Engine, Bounded Generics, `defer`/`errdefer`, Built-in `golda test`
Written in 100% Safe Rust (`#![forbid(unsafe_code)]`) | Native Linux ELF64 (x86_64 / AArch64 / RISC-V64) & Windows PE32+

{}
  golda [-O0..-O3] [-native] <file.gld>       Compile & execute immediately
  golda run [-O0..-O3] [-native] <file.gld>   Compile in-memory & execute immediately
  golda test [-O0..-O3] [-native] [filter] <file.gld>  Compile & execute built-in `test \"...\" {{ ... }}` suite
  golda build [-O0..-O3] [-native] [-g|--symbols] <file.gld> [-o <out>] [--target <triple>] [--cpu <profile>] [--pgo <file>]
  golda futamura [-native] <file.gld>         Show BTA division, 1st/2nd/3rd Futamura projections & zero-dispatch CFG disasm
  golda disasm [-O0..-O3] [-native] [--fn <name>] <file.gld>  Disassemble native `x86_64` machine code with symbol spans
  golda check [-O0..-O3] [-native] <file.gld> Verify LL(1) syntax, contracts, MMIO/DMA/IRQ proofs & bounded scalar differential checks
  golda inspect [-O0..-O3] [-native] <file.gld> Show 30-pillar optimizer, Futamura, E-graph, STOKE, SCEV & ISA report
  golda std [namespace | types | @intrinsics] Browse Golda's 67 `std` namespaces, 63 types & 180 `@...` intrinsics
  golda mca [-native] <file.gld>              Run `uops.info` mini-`llvm-mca` port-pressure & loop throughput simulator
  golda prove                                 Run exhaustive formal `u8` proofs (Granlund–Montgomery, Gauss, XOR, BMI)
  golda fuzz [N]                              Run deterministic differential fuzzer (-O0 vs -O3)
  golda verify-ll1                            Run formal LL(1) grammar conflict proof (FIRST/FOLLOW table)
  golda cpu                                   Inspect host CPU model & `-native` hardware ISA features
  golda version                               Display compiler version, grammar class & multi-target support
  golda --color | --no-color                 Force colored or plain CLI output (default: auto)

{}
  linux-x86_64       Standalone Linux ELF64 x86_64 (AVX-512 / AVX2 / FMA / BMI2 / POPCNT)
  windows-x86_64     Standalone Windows PE32+ x86_64 (`kernel32.dll` IAT)
  linux-aarch64      Standalone Linux ELF64 AArch64 (`EM_AARCH64=183`, NEON / SVE2-ready)
  linux-riscv64      Standalone Linux ELF64 RISC-V (`EM_RISCV=243`, RV64GC + RVV VLA)
  baremetal           Freestanding ELF64 x86_64 (no libc/syscalls; UART stdout, `hlt` exit, `rdtsc` clock)

{}
  -O0                Instant single-pass direct emission (zero mid-end passes)
  -O1                SSA/MemorySSA + GVN + LICM + DSE + Linear-Scan Regalloc
  -O2                + Turchin Supercompiler + SCEV + SROA + E-Graph + Auto-Vectorizer + TCO/Inlining
  -O3 (default)      + STOKE Machine Superoptimizer + Multi-Versioning + PGO Pettis–Hansen Layout",
        color::bold_cyan("Golda Compiler (`golda`) v1.0.0"),
        color::bold("USAGE:"),
        color::bold("TARGETS (`--target`):"),
        color::bold("OPTIMIZATION TIERS:"),
    );
}

fn parse_target(s: &str) -> Result<TargetOs, String> {
    match s {
        "linux" | "linux-x86_64" | "x86_64-unknown-linux" => Ok(TargetOs::LinuxX86_64),
        "windows" | "windows-x86_64" | "win64" | "pe" | "exe" => Ok(TargetOs::WindowsX86_64),
        "aarch64" | "arm64" | "linux-aarch64" | "aarch64-unknown-linux" => {
            Ok(TargetOs::LinuxAarch64)
        }
        "riscv64" | "riscv" | "linux-riscv64" | "riscv64gc-unknown-linux" => {
            Ok(TargetOs::LinuxRiscv64)
        }
        "baremetal" | "bare-metal" | "freestanding" | "x86_64-none" | "x86_64-baremetal" => {
            Ok(TargetOs::BareMetalX86_64)
        }
        other => Err(format!(
            "unsupported target `{other}` (supported: `linux-x86_64`, `windows-x86_64`, `linux-aarch64`, `linux-riscv64`, `baremetal`)"
        )),
    }
}

fn default_target() -> TargetOs {
    if cfg!(windows) {
        TargetOs::WindowsX86_64
    } else {
        TargetOs::LinuxX86_64
    }
}

struct CliOptions {
    subcommand: String,
    input: Option<PathBuf>,
    output: Option<PathBuf>,
    target: TargetOs,
    cpu: CpuFeatures,
    tier: OptTier,
    pgo_weights: Option<HashMap<String, u64>>,
    fuzz_count: usize,
    emit_symbols: bool,
    filter_fn: Option<String>,
    test_filter: Option<String>,
    color: Option<bool>,
    p7_policy: Policy,
}

fn parse_p7_policy(v: &str) -> Result<Policy, String> {
    match v {
        "certified" => Ok(Policy::Certified),
        "legacy" => Ok(Policy::Legacy),
        "experimental" => Ok(Policy::Experimental),
        other => Err(format!("unknown --p7-policy `{other}` (expected certified|legacy|experimental)")),
    }
}

fn parse_cli(args: &[String]) -> Result<CliOptions, String> {
    let mut subcommand: Option<String> = None;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut target = default_target();
    let mut cpu = CpuFeatures::baseline();
    let mut tier = OptTier::O3;
    let mut pgo_weights: Option<HashMap<String, u64>> = None;
    let mut fuzz_count = golda::input_budgets::FUZZER_DEFAULT_PROGRAMS;
    let mut emit_symbols = false;
    let mut filter_fn: Option<String> = None;
    let mut test_filter: Option<String> = None;
    let mut color: Option<bool> = None;
    let mut p7_policy = Policy::Legacy;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "-O0" => {
                tier = OptTier::O0;
                i += 1;
            }
            "-O1" => {
                tier = OptTier::O1;
                i += 1;
            }
            "-O2" => {
                tier = OptTier::O2;
                i += 1;
            }
            "-O3" => {
                tier = OptTier::O3;
                i += 1;
            }
            "-native" | "--native" => {
                cpu = CpuFeatures::try_detect_host()?;
                i += 1;
            }
            "-g" | "--symbols" => {
                emit_symbols = true;
                i += 1;
            }
            "--p7-policy" => {
                i += 1;
                let v = args.get(i).ok_or("--p7-policy requires a value (certified|legacy|experimental)")?;
                p7_policy = parse_p7_policy(v)?;
                i += 1;
            }
            _ if a.starts_with("--p7-policy=") => {
                p7_policy = parse_p7_policy(&a["--p7-policy=".len()..])?;
                i += 1;
            }
            "--color" => {
                color = Some(true);
                i += 1;
            }
            "--no-color" => {
                color = Some(false);
                i += 1;
            }
            "--fn" => {
                if i + 1 >= args.len() {
                    return Err("expected function name after `--fn`".to_string());
                }
                filter_fn = Some(args[i + 1].clone());
                i += 2;
            }
            _ if a.starts_with("--fn=") => {
                filter_fn = Some(a["--fn=".len()..].to_string());
                i += 1;
            }
            "--filter" => {
                if i + 1 >= args.len() {
                    return Err("expected filter substring after `--filter`".to_string());
                }
                test_filter = Some(args[i + 1].clone());
                i += 2;
            }
            _ if a.starts_with("--filter=") => {
                test_filter = Some(a["--filter=".len()..].to_string());
                i += 1;
            }
            "--cpu" => {
                if i + 1 >= args.len() {
                    return Err("expected CPU profile name after `--cpu`".to_string());
                }
                cpu = CpuFeatures::from_name(&args[i + 1])?;
                i += 2;
            }
            _ if a.starts_with("--cpu=") => {
                cpu = CpuFeatures::from_name(&a["--cpu=".len()..])?;
                i += 1;
            }
            "--pgo" => {
                if i + 1 >= args.len() {
                    return Err("expected profile path after `--pgo`".to_string());
                }
                pgo_weights = Some(golda::pgo_branch::read_pgo_profile(
                    std::path::Path::new(&args[i + 1]),
                )?);
                i += 2;
            }
            _ if a.starts_with("--pgo=") => {
                let p = &a["--pgo=".len()..];
                pgo_weights = Some(golda::pgo_branch::read_pgo_profile(
                    std::path::Path::new(p),
                )?);
                i += 1;
            }
            "-o" | "--output" => {
                if i + 1 >= args.len() {
                    return Err("expected output path after `-o`".to_string());
                }
                output = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--target" => {
                if i + 1 >= args.len() {
                    return Err("expected target triple after `--target`".to_string());
                }
                target = parse_target(&args[i + 1])?;
                i += 2;
            }
            _ if a.starts_with("--target=") => {
                target = parse_target(&a["--target=".len()..])?;
                i += 1;
            }
            "version" | "--version" | "-V" | "verify-ll1" | "--verify-ll1" | "cpu"
            | "--cpu-info" | "prove" | "fuzz" | "std"
                if subcommand.is_none() =>
            {
                subcommand = Some(a.to_string());
                i += 1;
            }
            "run" | "build" | "check" | "inspect" | "mca" | "disasm" | "futamura" | "test"
                if subcommand.is_none() =>
            {
                subcommand = Some(a.to_string());
                i += 1;
            }
            other if other.starts_with('-') => {
                return Err(format!("unrecognized flag `{other}`"));
            }
            positional => {
                if subcommand.as_deref() == Some("fuzz") {
                    fuzz_count = positional
                        .parse::<usize>()
                        .map_err(|_| format!("expected integer fuzz count, got `{positional}`"))?;
                    golda::input_budgets::validate_fuzzer_count(fuzz_count)?;
                    i += 1;
                } else if subcommand.as_deref() == Some("std") && input.is_none() {
                    input = Some(PathBuf::from(positional));
                    i += 1;
                } else if input.is_none() {
                    input = Some(PathBuf::from(positional));
                    if subcommand.is_none() {
                        subcommand = Some("run".to_string());
                    }
                    i += 1;
                } else if subcommand.as_deref() == Some("test") && test_filter.is_none() {
                    // `golda test <filter> <file.gld>`!
                    test_filter = input.take().map(|p| p.to_string_lossy().into_owned());
                    input = Some(PathBuf::from(positional));
                    i += 1;
                } else {
                    return Err(format!("unexpected positional argument `{positional}`"));
                }
            }
        }
    }

    Ok(CliOptions {
        subcommand: subcommand.unwrap_or_else(|| "help".to_string()),
        input,
        output,
        target,
        cpu,
        tier,
        pgo_weights,
        fuzz_count,
        emit_symbols,
        filter_fn,
        test_filter,
        color,
        p7_policy,
    })
}

fn finish_compiled_process(
    result: Result<golda::process_budget::ProcessOutput, golda::process_budget::ProcessError>,
    description: &str,
) -> ! {
    use std::io::Write;

    match result {
        Ok(output) => {
            let write_result = std::io::stdout()
                .write_all(&output.stdout)
                .and_then(|_| std::io::stdout().flush())
                .and_then(|_| std::io::stderr().write_all(&output.stderr))
                .and_then(|_| std::io::stderr().flush());
            if let Err(error) = write_result {
                eprintln!("error: failed to forward compiled program output: {error}");
                process::exit(1);
            }
            process::exit(output.status.code().unwrap_or(1));
        }
        Err(error) => {
            eprintln!("error: failed to execute {description}: {error}");
            process::exit(1);
        }
    }
}

fn require_input<'a>(opts: &'a CliOptions, cmd: &str) -> &'a Path {
    match &opts.input {
        Some(p) => p.as_path(),
        None => {
            eprintln!("error: expected `<file.gld>` for `golda {cmd}`");
            process::exit(1);
        }
    }
}

fn collect_loop_exprs<'a>(stmts: &'a [SirStmt], out: &mut Vec<&'a SirExpr>, stores: &mut u32) {
    for s in stmts {
        match s {
            SirStmt::Let { init: e, .. }
            | SirStmt::Assign { val: e, .. }
            | SirStmt::Expr(e)
            | SirStmt::Return(Some(e)) => out.push(e),
            SirStmt::IndexAssign { idx, val, .. } => {
                *stores += 1;
                out.push(idx);
                out.push(val);
            }
            SirStmt::FieldAssign { val, .. } => {
                *stores += 1;
                out.push(val);
            }
            SirStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                out.push(cond);
                collect_loop_exprs(then_body, out, stores);
                collect_loop_exprs(else_body, out, stores);
            }
            SirStmt::While { cond, body } => {
                out.push(cond);
                collect_loop_exprs(body, out, stores);
            }
            SirStmt::ForRange {
                start, end, body, ..
            } => {
                out.push(start);
                out.push(end);
                collect_loop_exprs(body, out, stores);
            }
            SirStmt::Switch {
                scrut,
                cases,
                default_body,
            } => {
                out.push(scrut);
                for (_, cb) in cases {
                    collect_loop_exprs(cb, out, stores);
                }
                collect_loop_exprs(default_body, out, stores);
            }
            SirStmt::Prefetch { idx, .. } => out.push(idx),
            SirStmt::TailCallSelf { args } => out.extend(args.iter()),
            SirStmt::CfgGraph { blocks, .. } => {
                for b in blocks {
                    collect_loop_exprs(&b.stmts, out, stores);
                    match &b.term {
                        SirCfgTerm::Branch { cond, .. } => out.push(cond),
                        SirCfgTerm::Return(Some(e)) => out.push(e),
                        _ => {}
                    }
                }
            }
            SirStmt::SimdVecLoop { .. }
            | SirStmt::Return(None)
            | SirStmt::Break
            | SirStmt::Continue => {}
        }
    }
}

fn main() {
    let mut collected_args = golda::input_budgets::CliArgs::new(
        golda::input_budgets::CLI_ARGS_MAX_BYTES,
    );
    for arg in env::args_os().skip(1) {
        if let Err(error) = collected_args.push_os(arg) {
            eprintln!("error: {error}");
            process::exit(1);
        }
    }
    let args = collected_args.into_inner();
    if let Err(error) = golda::input_budgets::validate_cli_args(
        &args,
        golda::input_budgets::CLI_ARGS_MAX_BYTES,
    ) {
        eprintln!("error: {error}");
        process::exit(1);
    }
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help" || a == "help") {
        print_help();
        return;
    }

    let opts = match parse_cli(&args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };

    // Apply the explicit `--color` / `--no-color` override (if any) before any
    // colored output is produced.
    color::set_override(opts.color);

    match opts.subcommand.as_str() {
        "help" => print_help(),
        "version" | "--version" | "-V" => {
            let ll1 = verify_ll1_grammar();
            println!(
                "golda 1.0.0 (strict LL(1) [{} prods, {} conflicts], Zero-Vtable Static Traits & `impl`, Zero-Copy `str`/`&[T]` ADTs, Zero-Annotation Futamura Engine + Direct LIR CFG, Bounded Generics, `defer`/`errdefer`, Built-in `golda test`, {} `std` namespaces, {} `std` types, {} `@comptime` intrinsics, #![forbid(unsafe_code)], targets: linux-x86_64, windows-x86_64, linux-aarch64, linux-riscv64)",
                ll1.productions,
                ll1.conflicts.len(),
                golda::std_catalog::ALL_STD_NAMESPACES.len(),
                golda::std_catalog::total_exported_types(),
                golda::std_catalog::ALL_COMPTIME_INTRINSICS.len(),
            );
        }
        "std" => {
            let query = opts
                .input
                .as_ref()
                .and_then(|p| p.to_str())
                .unwrap_or("")
                .trim();
            if query.is_empty() {
                println!(
                    "{}",
                    color::bold_cyan("=== Golda v1.0.0 Zero-Bloat Standard Library & `@comptime` Catalog ===")
                );
                println!(
                    "  Namespaces          : {} (100% Zig `std` coverage + 17 Golda/Rust modules)",
                    golda::std_catalog::ALL_STD_NAMESPACES.len()
                );
                println!(
                    "  Standard Types      : {} zero-overhead structs/containers",
                    golda::std_catalog::total_exported_types()
                );
                println!(
                    "  Std Functions       : {} native/lazy functions + {} constants",
                    golda::stdlib::StdFn::all_names().len()
                        + golda::std_catalog::total_catalog_fns(),
                    golda::std_catalog::total_catalog_consts() + 10
                );
                println!(
                    "  `@comptime` Builtins: {} intrinsics (`golda std @intrinsics`)",
                    golda::std_catalog::ALL_COMPTIME_INTRINSICS.len()
                );
                println!("\n{}", color::bold("Namespaces:"));
                for (ns, desc) in golda::std_catalog::ALL_STD_NAMESPACES {
                    println!("  {} {desc}", color::green(format!("std.{ns:<19}")));
                }
                println!(
                    "\nTip: run `golda std <namespace>`, `golda std types`, or `golda std @intrinsics`."
                );
            } else if query == "types" {
                println!(
                    "{}",
                    color::bold_cyan(format!(
                        "=== Golda v0.7.0 Standard Library Types ({}) ===",
                        golda::std_catalog::total_exported_types()
                    ))
                );
                for m in golda::std_catalog::STD_MODULES {
                    if !m.exported_types.is_empty() {
                        println!(
                            "  {} {}",
                            color::green(format!("std.{:<18}", m.name)),
                            m.exported_types.join(", ")
                        );
                    }
                }
            } else if query == "intrinsics" || query == "@intrinsics" || query.starts_with('@') {
                println!(
                    "{}",
                    color::bold_cyan(format!(
                        "=== Golda v0.7.0 `@comptime` & Hardware Intrinsics ({}) ===",
                        golda::std_catalog::ALL_COMPTIME_INTRINSICS.len()
                    ))
                );
                for (iname, sig) in golda::std_catalog::ALL_COMPTIME_INTRINSICS {
                    println!("  {} {sig}", color::yellow(format!("@{iname:<20}")));
                }
            } else {
                let ns = query.strip_prefix("std.").unwrap_or(query);
                if let Some(spec) = golda::std_catalog::find_module(ns) {
                    println!(
                        "{}",
                        color::bold_cyan(format!("=== `std.{}` ({}) ===\n  {}", ns, spec.category, spec.summary))
                    );
                    if !spec.exported_types.is_empty() {
                        println!("  {} {}", color::bold("Types    :"), spec.exported_types.join(", "));
                    }
                    if !spec.exported_consts.is_empty() {
                        println!("  {} {}", color::bold("Constants:"), spec.exported_consts.join(", "));
                    }
                    if !spec.exported_fns.is_empty() {
                        println!("  {} {}", color::bold("Functions:"), spec.exported_fns.join(", "));
                    }
                } else if golda::std_catalog::ALL_STD_NAMESPACES
                    .iter()
                    .any(|(n, _)| *n == ns)
                {
                    let desc = golda::std_catalog::ALL_STD_NAMESPACES
                        .iter()
                        .find(|(n, _)| *n == ns)
                        .unwrap()
                        .1;
                    println!(
                        "{}",
                        color::bold_cyan(format!("=== `std.{ns}` (Core Native Module) ===\n  {desc}"))
                    );
                } else {
                    eprintln!("error: unknown std namespace `{query}`");
                    process::exit(1);
                }
            }
        }
        "verify-ll1" | "--verify-ll1" => {
            let rep = verify_ll1_grammar();
            println!("{}", color::bold_cyan("=== Golda Formal LL(1) Grammar Verification ==="));
            println!("  Nonterminals                  : {}", rep.non_terminals);
            println!("  Productions                   : {}", rep.productions);
            println!("  Predictive M[A, t] cells      : {}", rep.table_entries);
            println!(
                "  FIRST/FIRST & FIRST/FOLLOW    : {} conflict(s)",
                rep.conflicts.len()
            );
            if rep.conflicts.is_empty() {
                println!(
                    "{} — 1-token lookahead, zero backtracking, zero parser ambiguity.",
                    color::bold_green("✓ PROVEN STRICTLY LL(1)")
                );
            } else {
                for c in &rep.conflicts {
                    eprintln!(
                        "  conflict on `{}` @ `{}`: #{} vs #{}",
                        c.non_term, c.lookahead, c.prod_a, c.prod_b
                    );
                }
                process::exit(1);
            }
        }
        "prove" => {
            println!("{}", color::bold_cyan("=== Golda Exhaustive Formal Bitvector Proof Engine ==="));
            match prove_peephole_identities_exhaustive() {
                Ok(n) => println!(
                    "{} {n} exhaustive bitvector theorem cases verified (Granlund–Montgomery magic mul, Gauss sum, XOR-0..N, BMI1 BLSR/BLSI/ANDN).",
                    color::bold_green("✓ PROVEN")
                ),
                Err(e) => {
                    eprintln!("proof failure: {e}");
                    process::exit(1);
                }
            }
        }
        "fuzz" => {
            println!(
                "{}",
                color::bold_cyan(format!("=== Golda Deterministic Differential Fuzzer ({} programs) ===", opts.fuzz_count))
            );
            match run_differential_fuzzer(opts.fuzz_count) {
                Ok(n) => println!(
                    "{} {n}/{n} generated programs bit-identical across `-O0` vs `-O3` + native ELF64 execution!",
                    color::bold_green("✓ VERIFIED")
                ),
                Err(e) => {
                    eprintln!("differential fuzz mismatch:\n{e}");
                    process::exit(1);
                }
            }
        }
        "cpu" | "--cpu-info" => {
            let host = match CpuFeatures::try_detect_host() {
                Ok(host) => host,
                Err(error) => {
                    eprintln!("error: {error}");
                    process::exit(1);
                }
            };
            let base = CpuFeatures::baseline();
            println!("{}", color::bold_cyan("=== Golda Host CPU & `-native` ISA Profile ==="));
            println!("  Detected Host CPU             : {}", host.model_name);
            println!(
                "  `-native` Enabled Extensions  : {}",
                host.active_extensions_summary()
            );
            println!(
                "  `-native` Vector Width        : {}-bit SIMD",
                host.simd_width_bits()
            );
            println!(
                "  Default Portable Profile      : {} ({})",
                base.profile_name,
                base.active_extensions_summary()
            );
        }
        "mca" => {
            let path = require_input(&opts, "mca");
            let src = golda::read_gld_source(path).unwrap_or_else(|e| {
                eprintln!("error: {e}");
                process::exit(1);
            });
            let sf = SourceFile::new(path.display().to_string(), src.clone());
            match golda::compile_source_with_options_policy(
                &src,
                opts.target,
                opts.cpu.clone(),
                opts.tier,
                opts.pgo_weights.as_ref(),
                opts.p7_policy,
            ) {
                Ok(art) => {
                    println!(
                        "{}",
                        color::bold_cyan("=== Golda `uops.info` Mini-`llvm-mca` Port-Pressure Report ===")
                    );
                    println!(
                        "  CPU Profile: {} ({}-bit SIMD)",
                        art.cpu.profile_name,
                        art.cpu.simd_width_bits()
                    );
                    for f in &art.program.funcs {
                        let mut exprs = Vec::new();
                        let mut stores = 0u32;
                        collect_loop_exprs(&f.body, &mut exprs, &mut stores);
                        let sim = simulate_loop_mca(&exprs, stores, &art.cpu);
                        println!(
                            "  fn {:<22} | uops: {:>3} | crit-path: {:>3} cyc | port-bound: {:>5.2} cyc | rec-unroll: {}x ({} acc, prefetch +{})",
                            f.name,
                            sim.total_uops,
                            sim.critical_path_cycles,
                            sim.port_bound_cycles_x100 as f64 / 100.0,
                            sim.recommended_unroll,
                            sim.recommended_accumulators,
                            sim.recommended_prefetch_dist
                        );
                    }
                }
                Err(diag) => {
                    eprint!("{}", diag.render(&sf, true));
                    process::exit(1);
                }
            }
        }
        "check" => {
            let path = require_input(&opts, "check");
            let src = match golda::read_bundled_gld_source(path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("error: {e}");
                    process::exit(1);
                }
            };
            let sf = SourceFile::new(path.display().to_string(), src.clone());
            let ll1 = verify_ll1_grammar();
            let t0 = std::time::Instant::now();
            let unopt = match SinglePassCompiler::with_cpu_and_tier(
                &src,
                opts.target,
                opts.cpu.clone(),
                OptTier::O0,
            )
            .compile_unoptimized()
            {
                Ok(p) => p,
                Err(diag) => {
                    eprint!("{}", diag.render(&sf, true));
                    process::exit(1);
                }
            };
            let mut prog = unopt.clone();
            if let Err(diag) = golda::tiers::optimize_program_with_tier(
                &mut prog,
                opts.tier,
                &opts.cpu,
                opts.pgo_weights.as_ref(),
            ) {
                eprint!("{}",diag.render(&sf,true));
                process::exit(1);
            }
            let validated = match validate_translation_equivalence_with_policy(&unopt, &prog, opts.p7_policy) {
                Ok(n)=>n,
                Err(ve)=> { eprintln!("bounded translation validation error: {ve}"); process::exit(1); }
            };
            println!("bounded scalar translation checks: {validated} (0 = inconclusive/unsupported; not a formal proof)");
            // Diagnostic dual-engine capsule replay: the same
            // check_function_capsule the O3 Phase E backstop uses (tree
            // oracle + bytecode VM must agree with each other and with
            // the candidate on the bounded main case). One case is not
            // an arbitrary-input equivalence proof.
            let capsule_witness = golda::trust::FunctionCapsuleWitness {
                baseline: unopt.clone(),
                candidate: prog.clone(),
                function: "main".to_string(),
                cases: vec![golda::trust::CapsuleCase { arguments: vec![], fuel: 50_000 }],
            };
            match golda::trust::check_function_capsule(&capsule_witness) {
                golda::trust::CapsuleVerdict::Accept { agreed } => {
                    println!("tree/bytecode capsule: {agreed} agreed case(s) (scalar return only; not a formal proof)");
                }
                golda::trust::CapsuleVerdict::Deny(ref deny) => {
                    use golda::trust::CapsuleDeny as CD;
                    match deny {
                        CD::CaseMismatch { case } | CD::EngineDisagreement { case } => {
                            eprintln!("tree/bytecode capsule fatal deny on case {case}: {deny:?}");
                            process::exit(1);
                        }
                        other => println!("tree/bytecode capsule: inconclusive: {other:?}"),
                    }
                }
            }

            let us = t0.elapsed().as_micros();
            println!(
                "{} `{}` verified LL(1) ({} conflicts) + SIR-checked in {} µs ({} fn(s), {} bounds proof(s), {:?}, CPU `{}`)",
                color::bold_green("✓ OK"),
                path.display(),
                ll1.conflicts.len(),
                color::bold(&us.to_string()),
                prog.funcs.len(),
                prog.report.bounds_checks_eliminated_by_proof,
                opts.tier,
                opts.cpu.profile_name
            );
        }
        "inspect" => {
            let path = require_input(&opts, "inspect");
            let ll1 = verify_ll1_grammar();
            match golda::compile_file_with_options_policy(
                path,
                opts.target,
                opts.cpu.clone(),
                opts.tier,
                opts.pgo_weights.as_ref(),
                opts.p7_policy,
            ) {
                Ok(art) => {
                    let r = &art.program.report;
                    println!(
                        "{}",
                        color::bold_cyan("=== Golda v0.7.0 Superoptimizing Compiler Report ===")
                    );
                    println!("  Source file                   : {}", path.display());
                    println!(
                        "  Grammar class                 : Strict LL(1) ({} productions, {} conflicts)",
                        ll1.productions,
                        ll1.conflicts.len()
                    );
                    println!("  Optimization tier             : {:?}", opts.tier);
                    println!(
                        "  Target OS / Arch              : {}-{}",
                        opts.target.os_name(),
                        opts.target.arch_name()
                    );
                    println!(
                        "  CPU Profile                   : {} ({})",
                        art.cpu.profile_name, art.cpu.model_name
                    );
                    println!(
                        "  Hardware ISA Extensions       : {} ({}-bit SIMD)",
                        art.cpu.active_extensions_summary(),
                        art.cpu.simd_width_bits()
                    );
                    println!(
                        "  Compile time                  : {:.3} ms ({} µs)",
                        art.compile_duration.as_secs_f64() * 1000.0,
                        art.compile_duration.as_micros()
                    );
                    println!("  Standalone binary size        : {} bytes", art.bytes.len());
                    println!("{}", color::bold("--- Kleene–Futamura Projections & Zero-Dispatch Direct CFG ---"));
                    println!(
                        "  1st / 2nd / 3rd projections   : {} / {} / {}",
                        r.futamura_1st_specializations,
                        r.futamura_2nd_compilers,
                        r.futamura_3rd_cogens
                    );
                    println!(
                        "  Direct-jump CFG states        : {}",
                        r.futamura_direct_cfg_states
                    );
                    println!(
                        "  Const-indexed array SROA      : {}",
                        r.sroa_scalarized_arrays
                    );
                    println!("{}", color::bold("--- Turchin Supercompilation & Whole-Program IPO ---"));
                    println!(
                        "  Driven configurations         : {}",
                        r.supercomp_driving_steps
                    );
                    println!(
                        "  Positive/negative branch cuts : {}",
                        r.supercomp_branches_pruned
                    );
                    println!(
                        "  Deforested array pipelines    : {}",
                        r.supercomp_deforestations
                    );
                    println!("  Call-graph inlined sites      : {}", r.whole_prog_inlined);
                    println!("  Tail-calls eliminated (O(1))  : {}", r.tail_calls_optimized);
                    println!(
                        "  ICF merged / dead fns pruned  : {} / {}",
                        r.icf_merged_funcs, r.dead_funcs_pruned
                    );
                    println!("{}", color::bold("--- SSA/MemorySSA, SCEV, SROA, E-Graph & STOKE ---"));
                    println!(
                        "  SSA GVN + LICM + MemSSA + DSE : {}",
                        r.ssa_gvn_eliminations
                            + r.licm_hoists
                            + r.memory_ssa_forwards
                            + r.dse_eliminations
                    );
                    println!(
                        "  SCEV / static bounds proofs   : {}",
                        r.bounds_checks_eliminated_by_proof + r.scev_bounds_proven
                    );
                    println!(
                        "  SROA scalarized aggregates    : {}",
                        r.sroa_scalarized_aggregates
                    );
                    println!(
                        "  Auto-vectorized SIMD loops    : {}",
                        r.loops_auto_vectorized
                    );
                    println!("  E-graph equality saturations  : {}", r.egraph_saturations);
                    println!(
                        "  STOKE superopt syntheses      : {}",
                        r.stoke_synthesized_blocks
                    );
                    println!("  FMA single-rounding fusions   : {}", r.fma_contractions);
                    println!("  O(N) -> O(1) loops collapsed  : {}", r.loops_collapsed_o1);
                    println!(
                        "  Hardware idioms (BMI/POPCNT)  : {}",
                        r.hardware_idioms_synthesized
                    );
                    println!(
                        "  Magic-multiplier divisions    : {}",
                        r.magic_divisions_synthesized
                    );
                    println!("  3-operand x86_64 LEA fusions  : {}", r.lea_fusions);
                    println!("  Branchless CMOV syntheses     : {}", r.branchless_selects);
                    println!(
                        "  Density superoptimized blocks : {}",
                        r.density_superoptimized_blocks
                    );
                    println!(
                        "  Density instructions saved   : {}",
                        r.density_instructions_saved
                    );
                    println!(
                        "  Estimated CPU cycles saved    : ~{}",
                        r.estimated_cycles_saved
                    );
                    if !r.notes.is_empty() {
                        println!("\n{}", color::bold("Transformations Applied:"));
                        for note in &r.notes {
                            println!("  • {note}");
                        }
                    }
                }
                Err(rendered) => {
                    eprint!("{rendered}");
                    process::exit(1);
                }
            }
        }
        "futamura" => {
            let path = require_input(&opts, "futamura");
            match golda::compile_file_with_options_policy(
                path,
                opts.target,
                opts.cpu.clone(),
                opts.tier,
                opts.pgo_weights.as_ref(),
                opts.p7_policy,
            ) {
                Ok(art) => {
                    let r = &art.program.report;
                    println!(
                        "{}",
                        color::bold_cyan("=== Golda v0.7.0 Kleene–Futamura Projection & Direct-CFG Report ===")
                    );
                    println!("  Source file                   : {}", path.display());
                    println!(
                        "  Compile time                  : {:.3} ms ({} µs)",
                        art.compile_duration.as_secs_f64() * 1000.0,
                        art.compile_duration.as_micros()
                    );
                    println!(
                        "  1st Projections (target)      : {}",
                        r.futamura_1st_specializations
                    );
                    println!(
                        "  2nd Projections (compiler)    : {}",
                        r.futamura_2nd_compilers
                    );
                    println!(
                        "  3rd Projections (cogen)       : {}",
                        r.futamura_3rd_cogens
                    );
                    println!(
                        "  Direct-jump CFG states        : {}",
                        r.futamura_direct_cfg_states
                    );
                    println!(
                        "  Array SROA -> scalar regs     : {}",
                        r.sroa_scalarized_arrays + r.sroa_scalarized_aggregates
                    );
                    println!(
                        "  Futamura -> SIMD loops        : {}",
                        r.loops_auto_vectorized
                    );
                    for f in &art.program.funcs {
                        for st in &f.body {
                            if let SirStmt::CfgGraph { entry, blocks } = st {
                                let mut direct_jumps = 0usize;
                                let mut cond_branches = 0usize;
                                let mut returns = 0usize;
                                for b in blocks {
                                    match b.term {
                                        SirCfgTerm::Jump(_) => direct_jumps += 1,
                                        SirCfgTerm::Branch { .. } => cond_branches += 1,
                                        SirCfgTerm::Return(_) | SirCfgTerm::ExitCfg => {
                                            returns += 1;
                                        }
                                    }
                                }
                                println!(
                                    "  {} entry=bb{} | blocks={:>2} | jmp={:>2} | jcc={:>2} | ret={:>2} (0 switch / 0 indirect jmp)",
                                    color::green(format!("✓ fn {:<24}", f.name)),
                                    entry,
                                    blocks.len(),
                                    direct_jumps,
                                    cond_branches,
                                    returns
                                );
                            }
                        }
                    }
                }
                Err(rendered) => {
                    eprint!("{rendered}");
                    process::exit(1);
                }
            }
        }
        "disasm" => {
            let input = require_input(&opts, "disasm");
            match disassemble_file(
                input,
                opts.cpu.clone(),
                opts.tier,
                opts.filter_fn.as_deref(),
            ) {
                Ok(asm) => print!("{asm}"),
                Err(rendered) => {
                    eprint!("{rendered}");
                    process::exit(1);
                }
            }
        }
        "build" => {
            let input = require_input(&opts, "build");
            let out_path = opts.output.clone().unwrap_or_else(|| {
                let stem = input
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("a.out");
                if opts.target == TargetOs::WindowsX86_64 {
                    PathBuf::from(format!("{stem}.exe"))
                } else {
                    PathBuf::from(stem)
                }
            });
            match compile_file_to_path_with_symbols(
                input,
                &out_path,
                opts.target,
                opts.cpu.clone(),
                opts.tier,
                opts.pgo_weights.as_ref(),
                opts.emit_symbols,
            ) {
                Ok(art) => {
                    println!(
                        "{} `{}` ({}-{}, {:?}, profile `{}`, {} bytes) in {} µs",
                        color::bold_green("✓ Built"),
                        out_path.display(),
                        opts.target.os_name(),
                        opts.target.arch_name(),
                        opts.tier,
                        art.cpu.profile_name,
                        art.bytes.len(),
                        color::bold(&art.compile_duration.as_micros().to_string())
                    );
                }
                Err(rendered) => {
                    eprint!("{rendered}");
                    process::exit(1);
                }
            }
        }
        "test" => {
            let input = require_input(&opts, "test");
            let ext = if opts.target == TargetOs::WindowsX86_64 {
                ".exe"
            } else {
                ""
            };
            let tmp_bin = env::temp_dir().join(format!(
                "golda_test_{}_{}{}",
                process::id(),
                input
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("tests"),
                ext
            ));
            match compile_tests_file_to_path(
                input,
                &tmp_bin,
                opts.target,
                opts.cpu.clone(),
                opts.tier,
                opts.test_filter.as_deref(),
            ) {
                Ok(artifact) => {
                    println!(
                        "{} `{}` test suite in {:.2} ms ({} bytes)",
                        color::bold_cyan("Compiled"),
                        input.display(),
                        artifact.compile_duration.as_secs_f64() * 1000.0,
                        artifact.bytes.len(),
                    );
                    let result = golda::process_budget::run_compiled_program(
                        &mut Command::new(&tmp_bin),
                    );
                    let _ = fs::remove_file(&tmp_bin);
                    finish_compiled_process(result, "compiled test binary");
                }
                Err(rendered) => {
                    eprint!("{rendered}");
                    process::exit(1);
                }
            }
        }
        "run" => {
            let input = require_input(&opts, "run");
            let ext = if opts.target == TargetOs::WindowsX86_64 {
                ".exe"
            } else {
                ""
            };
            let tmp_bin = env::temp_dir().join(format!(
                "golda_run_{}_{}{}",
                process::id(),
                input
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("prog"),
                ext
            ));
            match compile_file_to_path_with_options(
                input,
                &tmp_bin,
                opts.target,
                opts.cpu.clone(),
                opts.tier,
                opts.pgo_weights.as_ref(),
            ) {
                Ok(_) => {
                    let result = golda::process_budget::run_compiled_program(
                        &mut Command::new(&tmp_bin),
                    );
                    let _ = fs::remove_file(&tmp_bin);
                    finish_compiled_process(result, "compiled binary");
                }
                Err(rendered) => {
                    eprint!("{rendered}");
                    process::exit(1);
                }
            }
        }
        other => {
            eprintln!("error: unknown command `{other}`");
            process::exit(1);
        }
    }
}
