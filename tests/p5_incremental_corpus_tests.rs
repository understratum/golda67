//! P5 B2 corpus: "incremental == full" as observed from outside the crate.
//!
//! Full reference = a fresh child process of this test binary (cold optimizer
//! cache by construction). Incremental = the same compile inside the parent
//! process, after other compiles have filled the process-global caches
//! (`tiers::INCREMENTAL_FUNC_CACHE`, `stoke::STOKE_CACHE`, frontend futamura
//! cache). No seam in `src/` is needed for this comparison.
//!
//! Design: benchmarks/p5_incremental_design.md (sections 4 and 8).
//! I-21 (unwind leaks `CALL_DEPTH`): fixed in B4 by an RAII guard; see `p5_unwind_state_tests`.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::Command;

use golda::ast::{CompiledProgram, OptTier, SirExpr, SirFunc, SirStmt, TargetOs};
use golda::codegen_aarch64;
use golda::codegen_x86_64::CodegenX86_64;
use golda::cpu::CpuFeatures;
use golda::oracle_vm::{compare_call, PreparedProgram};
use golda::reference_eval::Comparison;
use golda::reference_eval;
use golda::trust::{self, Policy};
use golda::verified::VerifiedRevision;

const CHILD_ENV: &str = "GOLDA_P5_CHILD";

fn tier_of(i: u8) -> OptTier {
    match i {
        0 => OptTier::O0,
        1 => OptTier::O1,
        2 => OptTier::O2,
        _ => OptTier::O3,
    }
}

fn policy_of(s: &str) -> Policy {
    match s {
        "legacy" => Policy::Legacy,
        "certified" => Policy::Certified,
        other => panic!("unknown policy {other}"),
    }
}

/// Corpus: four O2 harness tasks from the repo plus inline programs that vary
/// declaration order (eager/lazy proxy), call depth, purity, and loops.
fn corpus() -> Vec<(String, String)> {
    let root = env!("CARGO_MANIFEST_DIR");
    let mut out = Vec::new();
    for t in ["fib", "sort", "search", "arx"] {
        let path = format!("{root}/benchmarks/o2_harness/tasks/{t}/golda.gld");
        let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        out.push((t.to_string(), src));
    }
    out.push((
        "chain".into(),
        "fn f2(n:int)->int{return n+2}\nfn f1(n:int)->int{return f2(n)+1}\nfn main()->int{return f1(3)}\n"
            .into(),
    ));
    out.push((
        "order_fwd".into(),
        "fn helper(x:int)->int{return x*3+1}\nfn main()->int{return helper(2)+helper(5)}\n".into(),
    ));
    out.push((
        "order_rev".into(),
        "fn main()->int{return helper(2)+helper(5)}\nfn helper(x:int)->int{return x*3+1}\n".into(),
    ));
    out.push((
        "pure_loop".into(),
        "pure fn sq(x:int)->int{return x*x}\nfn main()->int{\nlet mut s=0\nlet mut i=0\nwhile i<20 {\ns=s+sq(i)\ni=i+1\n}\nreturn s\n}\n"
            .into(),
    ));
    // Eager/lazy pair (coordinator decision, option A): a comptime `@fn`
    // specialised by an eagerly compiled caller and by a deferred scalar body,
    // in both declaration orders. Exercises the I-12 reuse path
    // (`capture_existing_typed_runtime_call`) that `order_rev` cannot reach.
    out.push((
        "ct_seed_then_lazy".into(),
        "@fn add(comptime n: int, x: int) -> int { return n + x }\nfn seed(x: int) -> int { return @add(2, x) }\nfn lazy(x: int) -> int { return @add(2, x) }\nfn main() -> int { return seed(3) * 100 + lazy(4) }\n"
            .into(),
    ));
    out.push((
        "ct_lazy_then_seed".into(),
        "@fn add(comptime n: int, x: int) -> int { return n + x }\nfn lazy(x: int) -> int { return @add(2, x) }\nfn seed(x: int) -> int { return @add(2, x) }\nfn main() -> int { return lazy(4) * 100 + seed(3) }\n"
            .into(),
    ));
    out
}

fn source_of(name: &str) -> Option<String> {
    corpus().into_iter().find(|(n, _)| n == name).map(|(_, s)| s)
}

fn compile_bytes(src: &str, tier: OptTier, policy: Policy, cpu: &str, pgo: bool) -> Result<Vec<u8>, String> {
    let cpu = if cpu == "native" { CpuFeatures::native() } else { CpuFeatures::baseline() };
    let weights: HashMap<String, u64> = HashMap::from([("main".to_string(), 1000u64)]);
    let w = if pgo { Some(&weights) } else { None };
    golda::compile_source_with_options_policy(src, TargetOs::LinuxX86_64, cpu, tier, w, policy)
        .map(|a| a.bytes)
        .map_err(|d| format!("{d:?}").replace('\n', " "))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}

/// Cold reference: one compile in a fresh process.
fn cold(name: &str, tier: u8, policy: &str, cpu: &str, pgo: bool) -> Result<Vec<u8>, String> {
    let exe = std::env::current_exe().expect("current_exe");
    let cfg = format!("{name}|{tier}|{policy}|{cpu}|{}", u8::from(pgo));
    let out = Command::new(exe)
        .args(["--exact", "p5_child_compile", "--nocapture", "--test-threads=1"])
        .env(CHILD_ENV, cfg)
        .output()
        .expect("spawn child");
    let stdout = String::from_utf8_lossy(&out.stdout);
    // The libtest header ("test p5_child_compile ... ") precedes the marker on the same line.
    for line in stdout.lines() {
        if let Some(i) = line.find("P5RESULT ") {
            return Ok(unhex(line[i + "P5RESULT ".len()..].trim()));
        }
        if let Some(i) = line.find("P5ERR ") {
            return Err(line[i + "P5ERR ".len()..].to_string());
        }
    }
    panic!(
        "child {name} tier={tier} policy={policy} cpu={cpu} pgo={pgo} gave no result: status {:?}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Child entry point. Runs only when spawned by `cold()`.
#[test]
fn p5_child_compile() {
    let Ok(cfg) = std::env::var(CHILD_ENV) else {
        return;
    };
    let p: Vec<&str> = cfg.split('|').collect();
    let src = source_of(p[0]).unwrap_or_else(|| panic!("unknown program {}", p[0]));
    let tier: u8 = p[1].parse().unwrap();
    let res = compile_bytes(&src, tier_of(tier), policy_of(p[2]), p[3], p[4] == "1");
    match res {
        Ok(bytes) => println!("P5RESULT {}", hex(&bytes)),
        Err(e) => println!("P5ERR {e}"),
    }
}

/// Full matrix: program x tier x policy x cpu x pgo. Cold child vs in-process
/// compile twice (the second one is warm for sure).
#[test]
fn p5_cold_child_equals_in_process_warm_over_matrix() {
    let mut configs = 0usize;
    let (mut ok, mut err) = (0usize, 0usize);
    for (name, src) in corpus() {
        for tier in 0..4u8 {
            for policy in ["legacy", "certified"] {
                for cpu in ["baseline", "native"] {
                    for pgo in [false, true] {
                        let reference = cold(&name, tier, policy, cpu, pgo);
                        for pass in 0..2 {
                            let warm = compile_bytes(&src, tier_of(tier), policy_of(policy), cpu, pgo);
                            assert_eq!(
                                reference, warm,
                                "P5 mismatch: program={name} tier=O{tier} policy={policy} cpu={cpu} pgo={pgo} pass={pass}"
                            );
                        }
                        match &reference {
                            Ok(_) => ok += 1,
                            Err(e) => {
                                err += 1;
                                println!("P5DIAG err program={name} tier=O{tier} policy={policy} cpu={cpu} pgo={pgo}: {}", &e[..e.len().min(160)]);
                            }
                        }
                        configs += 1;
                    }
                }
            }
        }
    }
    println!("P5MATRIX configs={configs} ok={ok} err={err} (each: 1 cold child + 2 in-process compiles)");
    // Guard against a vacuous matrix: most configurations must produce bytes.
    assert!(ok * 2 > configs, "matrix is mostly diagnostics: ok={ok} err={err}");
    // Pinned counts. Shift history (measured, release, N=5 runs each identical):
    //   256/204/52 -> 320/268/52: the two eager/lazy `ct_*` programs add
    //   2 programs x 4 tiers x 2 policies x 2 cpus x 2 pgo = 64 configs, all of
    //   which produce bytes (+64 ok); `order_rev` (E0012, 32 err) is unchanged.
    assert_eq!((configs, ok, err), (320, 268, 52), "matrix pins moved: configs={configs} ok={ok} err={err}");
}

fn many_functions_source(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        s.push_str(&format!("fn g{i}(x:int)->int{{return x+{i}}}\n"));
    }
    s.push_str("fn main()->int{\nlet mut s=0\n");
    for i in 0..n {
        s.push_str(&format!("s=s+g{i}(1)\n"));
    }
    s.push_str("return s\n}\n");
    s
}

/// Eviction pressure: 2300 distinct functions exceed FUNCTION_CACHE_ENTRY_CAP (2048),
/// so the FIFO eviction path runs. Eviction itself is not observable from outside;
/// this test checks only that results after pressure equal the cold reference.
#[test]
fn p5_after_eviction_pressure_warm_equals_cold() {
    let big = many_functions_source(2300);
    compile_bytes(&big, OptTier::O2, Policy::Legacy, "baseline", false).expect("big program compiles");
    for name in ["fib", "chain", "order_rev"] {
        let src = source_of(name).unwrap();
        for tier in [2u8, 3] {
            for policy in ["legacy", "certified"] {
                let reference = cold(name, tier, policy, "baseline", false);
                let warm = compile_bytes(&src, tier_of(tier), policy_of(policy), "baseline", false);
                assert_eq!(reference, warm, "P5 eviction mismatch: {name} O{tier} {policy}");
            }
        }
    }
}

/// Stale-revision and target cases on the public verified API.
#[test]
fn p5_stale_revision_and_target_edit_matches_fresh_and_keeps_baseline() {
    let src = "fn main() -> int { return 41 }";
    let base: CompiledProgram = golda::compile_to_sir_with_tier_policy(src, OptTier::O0, Policy::Legacy).unwrap();

    fn bump_main(f: &mut golda::ast::SirFunc) {
        for s in f.body.iter_mut() {
            if let SirStmt::Return(Some(SirExpr::Int(v))) = s {
                *v += 1;
            }
        }
    }
    fn x86(rev: &VerifiedRevision) -> Vec<u8> {
        let tv = rev.borrowed().for_target(TargetOs::LinuxX86_64).expect("target");
        CodegenX86_64::emit_verified(&tv, &CpuFeatures::baseline(), false, false).expect("emit x86")
    }
    fn arm(rev: &VerifiedRevision) -> Vec<u8> {
        let tv = rev.borrowed().for_target(TargetOs::LinuxAarch64).expect("target");
        codegen_aarch64::emit_verified(&tv).expect("emit arm")
    }

    let rev0 = VerifiedRevision::new(base.clone()).expect("verify base");
    let before = x86(&rev0);

    let main_id = rev0.function_id("main").expect("main");
    let mut tx = rev0.edit();
    bump_main(tx.function_mut(&main_id).expect("main handle"));
    let rev1 = tx.commit().expect("commit edit");

    assert_eq!(x86(&rev0), before, "baseline revision changed after commit of an edit");
    let mut fresh_program = base.clone();
    bump_main(fresh_program.funcs.iter_mut().find(|f| f.name == "main").expect("main"));
    let fresh = VerifiedRevision::new(fresh_program).expect("verify fresh");
    assert_eq!(x86(&rev1), x86(&fresh), "committed edit differs from fresh edit (x86-64)");
    assert_eq!(arm(&rev1), arm(&fresh), "committed edit differs from fresh edit (aarch64)");
    assert!(!rev0.same_revision(&rev1));

    let untouched = rev0.edit().commit().expect("commit untouched");
    assert!(rev0.same_revision(&untouched), "untouched transaction must share the revision");
}

/// Fuel boundary: exhausted runs are never Agree, finished runs agree. Fuel is an
/// engine-internal unit (trust.rs comments), so k is computed per engine.
#[test]
fn p5_fuel_boundary_never_agrees_when_exhausted() {
    let src = "fn main() -> int {\nlet mut s = 0\nlet mut i = 0\nwhile i < 20 {\ns = s + i\ni = i + 1\n}\nreturn s\n}\n";
    let p = golda::compile_to_sir_with_tier_policy(src, OptTier::O0, Policy::Legacy).unwrap();

    // Tree oracle.
    let k_tree = (1..=100_000usize)
        .find(|&f| reference_eval::evaluate(&p, "main", &[], &mut { f }).is_ok())
        .expect("tree oracle finishes");
    let want = reference_eval::evaluate(&p, "main", &[], &mut { k_tree }).expect("finishes at k");
    assert!(reference_eval::evaluate(&p, "main", &[], &mut { k_tree - 1 }).is_err(), "k-1 must exhaust");
    assert_eq!(reference_eval::evaluate(&p, "main", &[], &mut { k_tree + 1 }).unwrap(), want);

    // Bytecode oracle: exhausted case must be Inconclusive, never AgreeOnCase.
    let vm = PreparedProgram::new(&p).unwrap();
    let vm2 = PreparedProgram::new(&p).unwrap();
    let k_vm = (1..=100_000usize)
        .find(|&f| matches!(compare_call(&vm, &vm2, "main", &[], f), Comparison::AgreeOnCase { .. }))
        .expect("bytecode oracle finishes");
    match compare_call(&vm, &vm2, "main", &[], k_vm - 1) {
        Comparison::Inconclusive { .. } => {}
        Comparison::AgreeOnCase { .. } => panic!("exhausted bytecode run reported Agree (k-1={})", k_vm - 1),
        Comparison::Mismatch { .. } => panic!("unexpected mismatch at k-1"),
    }
    assert!(matches!(compare_call(&vm, &vm2, "main", &[], k_vm + 1), Comparison::AgreeOnCase { .. }));

    // Trust interpreter: report the exact-finish boundary as a fact (I-23).
    let k_trust = (1..=100_000usize)
        .find(|&m| !trust::eval_sir_program(&p, m).halted_by_fuel)
        .expect("trust interpreter finishes");
    let at_k = trust::eval_sir_program(&p, k_trust + 1);
    assert!(!at_k.halted_by_fuel);
    let exact = trust::eval_sir_program(&p, k_trust);
    let short = trust::eval_sir_program(&p, k_trust - 1);
    println!(
        "P5FACT trust.halted_by_fuel: max=k-1 -> {} ; max=k (exact finish) -> {} (return_code {})",
        short.halted_by_fuel, exact.halted_by_fuel, exact.return_code
    );
    assert!(short.halted_by_fuel, "k-1 must report exhaustion");
    assert_eq!(exact.return_code, want_trust(&p), "exact-finish value must be the finished value");
}

fn want_trust(p: &CompiledProgram) -> i64 {
    trust::eval_sir_program(p, 1_000_000).return_code
}

/// Chain of `n` functions `g0 -> g1 -> ... -> g{n-1}`; the last returns its argument.
fn chain_program(n: usize, poison_last: bool) -> CompiledProgram {
    // Golda requires callees to be declared before use: emit from the leaf upwards.
    let mut s = String::new();
    s.push_str(&format!("fn g{}(n:int)->int{{return n}}\n", n - 1));
    for i in (0..n - 1).rev() {
        s.push_str(&format!("fn g{i}(n:int)->int{{return g{}(n)+1}}\n", i + 1));
    }
    s.push_str("fn main()->int{return g0(0)}\n");
    let mut p = golda::compile_to_sir_with_tier_policy(&s, OptTier::O0, Policy::Legacy).unwrap();
    if poison_last {
        // Out-of-range slot read: the tree interpreter indexes `slots[*s]` without a check.
        let last = p.funcs.iter_mut().find(|f| f.name == format!("g{}", n - 1)).unwrap();
        last.body = vec![SirStmt::Return(Some(SirExpr::Var(9999)))];
    }
    p
}

fn eval_chain(p: &CompiledProgram) -> Option<i64> {
    let map: HashMap<&str, &SirFunc> = p.funcs.iter().map(|f| (f.name.as_str(), f)).collect();
    let g0 = map["g0"];
    trust::eval_pure_sir_func(g0, &[0], &map, 1_000_000)
}

/// Control: no unwind, depth 20, must return 19 in this thread.
#[test]
fn p5_control_clean_chain_evaluates_without_unwind() {
    let clean = chain_program(20, false);
    assert_eq!(eval_chain(&clean), Some(19));
}

/// I-21 (known FAIL, recorded as a fact, not fixed in B2): a panic inside the
/// trust interpreter leaves `CALL_DEPTH` elevated for the thread. Afterwards a
/// clean evaluation of depth 20 must still return 19 but returns None, because
/// the leaked depth (~90) plus 20 exceeds the cap of 96.
/// Fixed in B4 by `CallDepthGuard` (RAII in `trust::eval_func`); now a passing test.
#[test]
fn p5_unwind_in_interpreter_does_not_poison_thread() {
    let poisoned = chain_program(90, true);
    let r = catch_unwind(AssertUnwindSafe(|| eval_chain(&poisoned)));
    assert!(r.is_err(), "poisoned chain must panic");
    let clean = chain_program(20, false);
    assert_eq!(eval_chain(&clean), Some(19), "clean evaluation after unwind must not be poisoned");
}
