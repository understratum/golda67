use std::collections::HashMap;
use std::sync::Mutex;

use crate::ast::{CompiledProgram, OptTier, SirFunc, StructDef, SuperoptReport};
use crate::cpu::CpuFeatures;

/// Compilation Budget Tiers (`-O0`..`-O3`) + Incremental Function-Hash Cache +
/// Deterministic Scoped-Thread Parallel Optimizer (`src/tiers.rs`, Item #28).
///
/// Optimization policy (latency is measured, not guaranteed):
/// - `-O0`: No mid-end passes; diagnostic codegen with mandatory validation.
/// - `-O1`: Fast local superoptimization + SSA/GVN/DCE + Linear-Scan RegAlloc.
/// - `-O2` (Default): Turchin Supercompiler + Whole-Program Inlining/TCO/ICF + SROA/Escape +
///   SCEV + Loop-Nest + Equality Saturation E-Graphs + Auto-Vectorizer + PGO/Switch.
/// - `-O3`: Full 28-pillar pipeline adding STOKE Bitvector Synthesis, Multi-Versioning, and bounded scalar differential validation.

// Hashes select buckets only. Exact inputs remain authoritative, including
// layouts and every CPU field. This cache contains candidates, not proof receipts.
// Bump policy: the cache lives only in process memory and is never written to
// disk, so a bump is not needed today. It IS required for any change to the key's
// field set or to pass semantics, and becomes critical once a persistent cache exists.
const CACHE_SCHEMA: u32 = 2;
#[derive(Default)]
struct FunctionCache {
    buckets: HashMap<u64, Vec<CacheEntry>>,
    entries: usize,
}
struct CacheEntry {
    input: SirFunc,
    structs: Vec<StructDef>,
    tier: OptTier,
    cpu: CpuFeatures,
    output: SirFunc,
    report: SuperoptReport,
}
impl FunctionCache {
    fn lookup(&self, hash:u64, input:&SirFunc, structs:&[StructDef], tier:OptTier, cpu:&CpuFeatures)
        -> Option<(SirFunc,SuperoptReport)> {
        self.buckets.get(&hash)?.iter().find(|e|
            e.tier==tier && e.cpu==*cpu && e.structs==structs && e.input==*input)
            .map(|e|(e.output.clone(),e.report.clone()))
    }
    /// Bounded at 2048 entries with no eviction. Past the bound, inserts are
    /// dropped silently: this costs only a future miss. The caller always
    /// returns the freshly computed function, so a refusal never changes output.
    fn insert(&mut self, hash:u64, entry:CacheEntry) {
        if self.entries>=2048 { return; }
        self.buckets.entry(hash).or_default().push(entry);
        self.entries+=1;
    }
}
static INCREMENTAL_FUNC_CACHE: Mutex<Option<FunctionCache>> = Mutex::new(None);

fn fnv1a_hash_func(func:&SirFunc, structs:&[StructDef], tier:OptTier, cpu:&CpuFeatures)->u64 {
    use std::hash::{Hash,Hasher};
    struct Fnv(u64);
    impl Hasher for Fnv {
        fn finish(&self)->u64 { self.0 }
        fn write(&mut self,bytes:&[u8]) {
            for b in bytes { self.0^=u64::from(*b); self.0=self.0.wrapping_mul(0x0100_0000_01b3); }
        }
    }
    let mut h=Fnv(0xcbf2_9ce4_8422_2325);
    CACHE_SCHEMA.hash(&mut h);
    func.hash(&mut h);
    structs.hash(&mut h);
    tier.hash(&mut h);
    cpu.hash(&mut h);
    h.finish()
}

// This is a second, independently bounded operation scan after mandatory SIR
// verification. It rejects nested reserved metadata and forged calls even
// without direct nominal metadata; it does not authorize any candidate or
// prove optimizer preservation.
fn reject_scoped_optimization(prog:&CompiledProgram)->Result<(),crate::diag::Diagnostic> {
    crate::sir_scope_confinement::reject_optimizer_operations(prog,
        crate::sir_verify::VerificationLimits::default().max_nodes)
}

pub fn optimize_program_with_tier(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
) -> Result<SuperoptReport, crate::diag::Diagnostic> {
    optimize_program_with_tier_policy(prog, tier, cpu, pgo_weights, crate::trust::Policy::Legacy)
}

pub fn optimize_program_with_tier_policy(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
    policy: crate::trust::Policy,
) -> Result<SuperoptReport, crate::diag::Diagnostic> {
    crate::sir_verify::verify_program(prog)?;
    let mut total_report = std::mem::take(&mut prog.report);
    total_report.p7_policy = policy;
    // A program that passes mandatory verification but still trips the
    // independent scoped fence contains reserved metadata or operations.
    // Preserve it by identity at every tier: no transformation, cache
    // insert, inlining or string/symbol rewrite may touch the snapshot, so
    // worker binding and effect ordering survive by construction. Forged
    // SIR never reaches this branch — verification already rejected it.
    if reject_scoped_optimization(prog).is_err() {
        prog.report = total_report.clone();
        return Ok(total_report);
    }
    if tier == OptTier::O0 {
        prog.report = total_report.clone();
        return Ok(total_report);
    }

    // Snapshot unoptimized SIR at `-O3` for Alive2-style Translation Validation!
    let pre_opt_snapshot = if tier == OptTier::O3 {
        Some(prog.clone())
    } else {
        None
    };

    // Phase A.-1 (`O2`/`O3`): Zero-Annotation Automatic Futamura Projection for internal-const
    // `while`-loop VMs/DFAs (`fn exec_vm(a, b)` referencing `CONST_PROG` with zero annotations!).
    let mut futamura_changed = false;
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        let strings_before = prog.strings.clone();
        let external_writes:Vec<_>=prog.funcs.iter().map(|f|crate::host_runtime_x86::may_read_memory(&f.body,&prog.funcs)).collect();
        for (f,external_write) in prog.funcs.iter_mut().zip(external_writes) {
            if external_write {continue;}
            futamura_changed |= crate::futamura::try_auto_specialize_internal_const_vm(
                f,
                &mut prog.strings,
                &mut total_report,
            );
        }
        futamura_changed |= prog.strings != strings_before;
    }

    // This pass reports whether it replaced a function body; string-pool
    // changes are checked independently because a declined projection may
    // still have populated constants before returning.
    if futamura_changed {
        crate::sir_verify::verify_program(prog)?;
    }

    // Phase A.0 (`O2`/`O3`): Pre-Supercompile Straight-Line Array-SROA + Scalar Collapse.
    // Collapses loop-free Futamura-specialized stack/register VMs (`regs[0..K]`, `stack[0..K]`)
    // into pure 1-statement `Return(expr)` bodies BEFORE `supercompile` and `whole_prog` inline
    // them into outer loops — enabling `vectorizer` to emit 256-bit `AVX2` SIMD!
    let mut pre_supercompile_changed = false;
    if matches!(tier, OptTier::O2 | OptTier::O3) && prog.funcs.len() >= 2 {
        let structs_snap = prog.structs.clone();
        for f in &mut prog.funcs {
            if f.name != "main" && is_loop_free_straightline(&f.body) {
                let before = f.clone();
                crate::sroa_escape::run_escape_and_sroa(f, &structs_snap, &mut total_report);
                crate::ssa_opt::run_ssa_mem_licm_dce(f, &mut total_report);
                pre_supercompile_changed |= *f != before;
            }
        }
    }

    if pre_supercompile_changed {
        crate::sir_verify::verify_program(prog)?;
    }

    // Phase A (`O2`/`O3`): Turchin Supercompilation (Driving, Futamura, Deforestation, KMP, Homeomorphic Whistle)
    let mut supercompile_changed = false;
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        let mut completed: Vec<SirFunc> = Vec::with_capacity(prog.funcs.len());
        for mut f in std::mem::take(&mut prog.funcs) {
            let before = f.clone();
            crate::supercompile::supercompile_function(
                &mut f,
                &completed,
                &prog.strings,
                &mut total_report,
            );
            supercompile_changed |= f != before;
            completed.push(f);
        }
        prog.funcs = completed;
    }

    if supercompile_changed {
        crate::sir_verify::verify_program(prog)?;
    }

    // Phase B (`O2`/`O3`): Whole-Program Call-Graph TCO + ICF + Cost-Guided Inlining + Dead Function Pruning
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::whole_prog::run_whole_program_opt(prog, &mut total_report);
    }

    crate::sir_verify::verify_program(prog)?;

    // Phase C: bounded workers, deterministic reassembly. Never reserve one
    // 16 MiB thread stack for every input function. Spawn failure falls back to
    // the caller draining the same queue, without losing any work.
    let structs = prog.structs.clone();
    let funcs_snapshot = std::mem::take(&mut prog.funcs);
    let workers=if funcs_snapshot.len()>=4 {
        std::thread::available_parallelism().map_or(1,|n|n.get()).min(4)
    } else { 1 };
    let results: Vec<(SirFunc, SuperoptReport, bool)> = if workers>=2 && funcs_snapshot.len()>=4 {
        let queue=Mutex::new(funcs_snapshot.into_iter().enumerate());
        let run=|| {
            let mut results=Vec::new();
            loop {
                let next=queue.lock().unwrap_or_else(|e|e.into_inner()).next();
                let Some((index,f))=next else { break; };
                results.push((index,optimize_single_function_cached(f,&structs,tier,cpu,policy)));
            }
            results
        };
        std::thread::scope(|scope| {
            let mut handles=Vec::new();
            for _ in 1..workers {
                if let Ok(handle)=std::thread::Builder::new().stack_size(16*1024*1024).spawn_scoped(scope,&run) {
                    handles.push(handle);
                }
            }
            let mut results=run();
            for handle in handles { results.extend(handle.join().expect("optimizer worker panicked")); }
            results.sort_unstable_by_key(|(index,_)|*index);
            results.into_iter().map(|(_,r)|r).collect()
        })
    } else {
        funcs_snapshot.into_iter().map(|f|optimize_single_function_cached(f,&structs,tier,cpu,policy)).collect()
    };

    let mut new_funcs = Vec::with_capacity(results.len());
    for (opt_f, f_rep, cache_hit) in results {
        new_funcs.push(opt_f);
        merge_report(&mut total_report, f_rep);
        if cache_hit {
            total_report.incremental_cache_hits += 1;
        }
    }
    prog.funcs = new_funcs;

    crate::sir_verify::verify_program(prog)?;

    // Phase D (`O2`/`O3`): PGO / Ball–Larus Branch Layout, Switch Lowering & Pettis–Hansen `.text` Ordering
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::pgo_branch::run_pgo_layout_and_switch_opt(prog, pgo_weights, &mut total_report);
    }

    crate::sir_verify::verify_program(prog)?;

    // Phase E (`O3`): Multi-versioning analysis + Alive2-Style Translation Validation
    if tier == OptTier::O3 {
        let mv = crate::multiversion::find_multiversion_candidates(&prog.funcs, cpu);
        total_report.multiversioned_funcs += mv.len();
        if let Some(ref pre) = pre_opt_snapshot {
            match crate::trust::validate_translation_equivalence_with_policy(pre, prog, policy) {
                Ok(validated) => total_report.alive2_validated_rewrites += validated,
                Err(message) => return Err(crate::diag::Diagnostic::error(
                    "E0904",message,crate::span::Span::new(0,0),"optimizer changed the scalar reference result")
                    .with_fix("report the source and compile with -O0 until the optimizer bug is fixed")),
            }
        }
    }

    crate::sir_verify::verify_program(prog)?;
    prog.report = total_report.clone();
    Ok(total_report)
}

fn optimize_single_function_cached(
    mut func: SirFunc,
    structs: &[StructDef],
    tier: OptTier,
    cpu: &CpuFeatures,
    policy: crate::trust::Policy,
) -> (SirFunc, SuperoptReport, bool) {
    // Neither cache identity nor the function passes model a symbolic scoped
    // worker binding and its program-wide lifetime. Preserve a direct owner or
    // participant function without looking it up, transforming it, or
    // caching it. This is defense in depth, not an enabling verifier; earlier
    // and later program-wide phases remain outside this guard.
    if crate::sir_scope_confinement::has_direct_capability(&func) {
        return (func,SuperoptReport::default(),false);
    }
    let key = fnv1a_hash_func(&func, structs, tier, cpu);
    // P7 admission policy changes which rewrites may be applied (see
    // superopt Mul-zero gate): a cached Legacy optimization must never
    // be served to a Certified build. Split the cache space by
    // certified-ness (lookup still compares the function itself).
    let key = if policy.is_certified() { key ^ 0x9E37_79B9_7F4A_7C15 } else { key };
    if let Ok(guard) = INCREMENTAL_FUNC_CACHE.lock() {
        if let Some(map) = guard.as_ref() {
            if let Some((cached_f,cached_rep)) = map.lookup(key,&func,structs,tier,cpu) {
                return (cached_f,cached_rep,true);
            }
        }
    }

    // Preserve the actual pre-transform input, never the optimized output as key.
    let original=func.clone();
    let mut rep = SuperoptReport::default();
    rep.p7_policy = policy;

    // 1. Escape Analysis + SROA + Small `OwnedBuf` Stack Promotion (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::sroa_escape::run_escape_and_sroa(&mut func, structs, &mut rep);
    }

    // 2. Scalar Evolution (`SCEV`) over Refinement Lattice -> Trip counts + 2D Bounds Check Elimination (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::scev::run_scev_bounds_and_trip_pass(&mut func, &mut rep);
    }

    // 3. Loop-Nest Unswitching, Interchange & Software Prefetching (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::loop_nest::run_loop_nest_and_prefetch(&mut func, cpu, &mut rep);
    }

    // 4. SSA-Lite + MemorySSA Store-to-Load Forwarding + DSE + GVN + LICM + Runtime Magic Div Hoist (`O1`..`O3`)
    crate::ssa_opt::run_ssa_mem_licm_dce(&mut func, &mut rep);

    // 5. Algebraic / Closed-Form / Granlund–Montgomery Constant Superoptimizer (`O1`..`O3`)
    crate::superopt::superoptimize_function(&mut func, &[], &mut rep);

    // 5b. Phase-5 across-await superoptimizer: folds `.await` / `poll` / `value`
    //     on scheduler futures whose resolved value is statically known and
    //     provably ready, eliminating the `__rt_sched_value` round-trip.
    crate::across_await::run_across_await(&mut func, &mut rep);

    // 6. Cranelift-Style Equality Saturation E-Graph + Machine-Cost DP Extraction (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::egraph::saturate_function_egraph(&mut func, cpu, &mut rep);
    }

    // 7. STOKE-Inspired Bounded Machine Superoptimizer + 64-Bit Bitvector Equivalence Checker (`O3`)
    if tier == OptTier::O3 {
        crate::stoke::run_stoke_pass(&mut func, cpu, &mut rep);
    }

    // 8. Post-Superopt / Post-EGraph SSA Copy-Propagation, LICM & Dead-Store Cleanup (`O2`/`O3`):
    //    eliminates dead stores (e.g. `x = 0` after Kernighan `popcnt` collapse) and forwards copies!
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::ssa_opt::run_ssa_mem_licm_dce(&mut func, &mut rep);
    }

    // 9. General Auto-Vectorizer + Non-Temporal Streaming Stores (`O2`/`O3`)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::vectorizer::run_auto_vectorizer(&mut func, cpu, &mut rep);
    }

    // 10. Post-EGraph Scalar Codegen Prep: stamp proven non-negative loop induction intervals
    //    (surviving E-Graph/STOKE extraction) + reassociate `(acc + a) + b -> acc + (a + b)`!
    crate::ssa_opt::finalize_scalar_codegen_prep(&mut func);

    // 11. Post-Mid-End Direct CFG Promotion (`O2`/`O3`): lowers `while + switch(pc)` state machines
    //    into zero-`pc`, zero-`switch` `SirStmt::CfgGraph` basic blocks right before `regalloc`!
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::futamura::promote_switch_loops_to_direct_cfg(&mut func, &mut rep);
    }

    if let Ok(mut guard) = INCREMENTAL_FUNC_CACHE.lock() {
        let map = guard.get_or_insert_with(FunctionCache::default);
        map.insert(key,CacheEntry { input:original,structs:structs.to_vec(),tier,
            cpu:cpu.clone(),output:func.clone(),report:rep.clone() });
    }

    (func, rep, false)
}

pub fn merge_report(dst: &mut SuperoptReport, src: SuperoptReport) {
    dst.p7_admitted += src.p7_admitted;
    dst.p7_rejected_unknown_rule += src.p7_rejected_unknown_rule;
    dst.p7_rejected_pattern_mismatch += src.p7_rejected_pattern_mismatch;
    dst.p7_rejected_operand_type += src.p7_rejected_operand_type;
    dst.p7_rejected_dropped_effect += src.p7_rejected_dropped_effect;
    dst.p7_rejected_dropped_trap += src.p7_rejected_dropped_trap;
    dst.p7_capsule_admitted += src.p7_capsule_admitted;
    dst.p7_capsule_rejected += src.p7_capsule_rejected;
    dst.loops_collapsed_o1 += src.loops_collapsed_o1;
    dst.hardware_idioms_synthesized += src.hardware_idioms_synthesized;
    dst.magic_divisions_synthesized += src.magic_divisions_synthesized;
    dst.lea_fusions += src.lea_fusions;
    dst.branchless_selects += src.branchless_selects;
    dst.algebraic_rewrites += src.algebraic_rewrites;
    dst.bounds_checks_eliminated_by_proof += src.bounds_checks_eliminated_by_proof;
    dst.comptime_folds += src.comptime_folds;
    dst.supercomp_driving_steps += src.supercomp_driving_steps;
    dst.supercomp_branches_pruned += src.supercomp_branches_pruned;
    dst.supercomp_deforestations += src.supercomp_deforestations;
    dst.supercomp_futamura_projections += src.supercomp_futamura_projections;
    dst.supercomp_kmp_automata += src.supercomp_kmp_automata;
    dst.supercomp_whistle_generalizations += src.supercomp_whistle_generalizations;
    dst.egraph_saturations += src.egraph_saturations;
    dst.ssa_gvn_eliminations += src.ssa_gvn_eliminations;
    dst.licm_hoists += src.licm_hoists;
    dst.dce_eliminations += src.dce_eliminations;
    dst.memory_ssa_forwards += src.memory_ssa_forwards;
    dst.dse_eliminations += src.dse_eliminations;
    dst.sroa_scalarized_aggregates += src.sroa_scalarized_aggregates;
    dst.escape_stack_promotions += src.escape_stack_promotions;
    dst.scev_bounds_proven += src.scev_bounds_proven;
    dst.scev_trip_counts += src.scev_trip_counts;
    dst.loop_nests_transformed += src.loop_nests_transformed;
    dst.modulo_scheduled_loops += src.modulo_scheduled_loops;
    dst.loops_auto_vectorized += src.loops_auto_vectorized;
    dst.runtime_invariants_hoisted += src.runtime_invariants_hoisted;
    dst.tail_calls_optimized += src.tail_calls_optimized;
    dst.whole_prog_inlined += src.whole_prog_inlined;
    dst.icf_merged_funcs += src.icf_merged_funcs;
    dst.dead_funcs_pruned += src.dead_funcs_pruned;
    dst.switches_optimized += src.switches_optimized;
    dst.regalloc_coalesced_moves += src.regalloc_coalesced_moves;
    dst.regalloc_colored_slots += src.regalloc_colored_slots;
    dst.shrink_wrapped_funcs += src.shrink_wrapped_funcs;
    dst.fma_contractions += src.fma_contractions;
    dst.multiversioned_funcs += src.multiversioned_funcs;
    dst.stoke_synthesized_blocks += src.stoke_synthesized_blocks;
    dst.alive2_validated_rewrites += src.alive2_validated_rewrites;
    dst.incremental_cache_hits += src.incremental_cache_hits;
    dst.futamura_1st_specializations += src.futamura_1st_specializations;
    dst.futamura_2nd_compilers += src.futamura_2nd_compilers;
    dst.futamura_3rd_cogens += src.futamura_3rd_cogens;
    dst.futamura_direct_cfg_states += src.futamura_direct_cfg_states;
    dst.sroa_scalarized_arrays += src.sroa_scalarized_arrays;
    dst.density_superoptimized_blocks += src.density_superoptimized_blocks;
    dst.density_instructions_saved += src.density_instructions_saved;
    dst.await_folds += src.await_folds;
    dst.estimated_cycles_saved += src.estimated_cycles_saved;
    for n in src.notes {
        if !dst.notes.contains(&n) {
            dst.notes.push(n);
        }
    }
}

fn is_loop_free_straightline(stmts: &[crate::ast::SirStmt]) -> bool {
    stmts.iter().all(|st| match st {
        crate::ast::SirStmt::Let { .. }
        | crate::ast::SirStmt::Assign { .. }
        | crate::ast::SirStmt::IndexAssign { .. }
        | crate::ast::SirStmt::FieldAssign { .. }
        | crate::ast::SirStmt::Return(_) => true,
        crate::ast::SirStmt::If {
            then_body,
            else_body,
            ..
        } => is_loop_free_straightline(then_body) && is_loop_free_straightline(else_body),
        _ => false,
    })
}

#[cfg(test)]
mod cache_regressions {
    use super::*;
    fn input()->SirFunc {
        crate::compile_to_sir_with_tier("fn main() -> int { return 7 }",OptTier::O0).unwrap().funcs.remove(0)
    }
    fn entry(f:&SirFunc, structs:&[StructDef], cpu:&CpuFeatures)->CacheEntry {
        CacheEntry { input:f.clone(),structs:structs.to_vec(),tier:OptTier::O2,
            cpu:cpu.clone(),output:f.clone(),report:SuperoptReport::default() }
    }
    #[test]
    fn separate_scoped_optimizer_fence_rejects_before_any_mutation() {
        let mut p=crate::compile_to_sir_with_tier("fn main()->int{return 7}",OptTier::O0).unwrap();
        p.funcs[0].locals.push(crate::ast::LocalSlot {name:"owner".into(),
            ty:crate::ast::Type::ScopedFutexWord,qword_count:1});
        let before=p.funcs.clone();
        // The independent optimizer fence still rejects the reserved type;
        // mandatory verification now admits the inert owner local (bounded
        // owner form), so optimization succeeds only as the identity
        // preservation path — never by mutating the snapshot.
        assert_eq!(reject_scoped_optimization(&p).unwrap_err().code,"E0901");
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let mut candidate=p.clone();
            optimize_program_with_tier(&mut candidate,tier,&CpuFeatures::baseline(),None)
                .unwrap_or_else(|e|panic!("{tier:?}: reserved metadata must take the identity path: {e:?}"));
            assert_eq!(candidate.funcs,before);
        }
        p.funcs[0].locals.pop();
        assert!(reject_scoped_optimization(&p).is_ok());
        // Even forged nested metadata with no direct capability is stopped by
        // the separate fence, independently of mandatory layout rejection.
        p.funcs[0].locals.push(crate::ast::LocalSlot {name:"nested".into(),
            ty:crate::ast::Type::Array(Box::new(crate::ast::Type::ScopedFutexParticipant),1),qword_count:1});
        assert_eq!(reject_scoped_optimization(&p).unwrap_err().code,"E0901");
        let before=p.funcs.clone();
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let mut candidate=p.clone();
            assert_eq!(optimize_program_with_tier(&mut candidate,tier,&CpuFeatures::baseline(),None).unwrap_err().code,"E0901");
            assert_eq!(candidate.funcs,before);
        }
        p.funcs[0].locals.pop();
        // The independent fence also catches malformed operation-only SIR,
        // rather than relying on a worker or owner type to be present.
        p.funcs[0].body=vec![crate::ast::SirStmt::Return(Some(crate::ast::SirExpr::StdCall {
            func:crate::stdlib::StdFn::ScopedExecute {worker:0},args:vec![]}))];
        let before=p.funcs.clone();
        assert_eq!(reject_scoped_optimization(&p).unwrap_err().code,"E0901");
        for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
            let mut candidate=p.clone();
            assert_eq!(optimize_program_with_tier(&mut candidate,tier,&CpuFeatures::baseline(),None).unwrap_err().code,"E0901");
            assert_eq!(candidate.funcs,before);
        }
    }
    #[test]
    fn scoped_functions_bypass_cache_and_function_optimization_at_every_tier() {
        use crate::ast::{LocalSlot,SirExpr,SirStmt,Type};
        let cpu=CpuFeatures::baseline();
        for (case,ty) in [(0,Type::ScopedFutexWord),(1,Type::ScopedFutexParticipant),(2,Type::ScopedFutexParticipant)] {
            let mut f=input();f.name=format!("scoped_cache_guard_{case}");
            match case {
                0=>f.locals.push(LocalSlot {name:"owner".into(),ty,qword_count:1}),
                1=>f.params.push(("participant".into(),ty,0)),
                _=>f.ret_ty=ty,
            }
            for tier in [OptTier::O0,OptTier::O1,OptTier::O2,OptTier::O3] {
                // Even a pre-existing cache entry with an incorrect output may
                // not be consulted for a scoped function.
                let mut stale=entry(&f,&[],&cpu);stale.tier=tier;
                stale.output.body=vec![SirStmt::Return(Some(SirExpr::Int(19)))];
                let key=fnv1a_hash_func(&f,&[],tier,&cpu);
                {
                    let mut guard=INCREMENTAL_FUNC_CACHE.lock().unwrap();
                    guard.get_or_insert_with(FunctionCache::default).insert(key,stale);
                }
                for _ in 0..2 {
                    let (out,_,hit)=optimize_single_function_cached(f.clone(),&[],tier,&cpu,crate::trust::Policy::Legacy);
                    assert!(!hit,"case={case} tier={tier:?}");
                    assert_eq!(out,f,"case={case} tier={tier:?}");
                }
            }
        }
    }
    #[test]
    fn collisions_never_substitute_another_input() {
        let a=input(); let mut b=a.clone();
        b.body=vec![crate::ast::SirStmt::Return(Some(crate::ast::SirExpr::Int(19)))];
        let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        // Force equal bucket hashes, independently of the production hasher.
        cache.insert(7,entry(&a,&[],&cpu)); cache.insert(7,entry(&b,&[],&cpu));
        assert_eq!(cache.lookup(7,&a,&[],OptTier::O2,&cpu).unwrap().0,a);
        assert_eq!(cache.lookup(7,&b,&[],OptTier::O2,&cpu).unwrap().0,b);
        b.name="other".into();
        assert!(cache.lookup(7,&b,&[],OptTier::O2,&cpu).is_none());
        assert!(cache.lookup(7,&a,&[],OptTier::O3,&cpu).is_none());
    }
    #[test]
    fn layouts_and_cpu_bits_are_exact_dependencies() {
        let f=input(); let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        let layout=StructDef { name:"Pair".into(),fields:vec![("a".into(),crate::ast::Type::int())],span:crate::span::Span::new(0,0) };
        cache.insert(1,entry(&f,&[layout.clone()],&cpu));
        let mut changed=layout.clone(); changed.fields.push(("b".into(),crate::ast::Type::Bool));
        assert!(cache.lookup(1,&f,&[changed],OptTier::O2,&cpu).is_none());
        assert!(cache.lookup(1,&f,&[],OptTier::O2,&cpu).is_none());
        macro_rules! check_bits { ($($field:ident),*)=> { $(
            let mut other=cpu.clone(); other.$field=!other.$field;
            assert_eq!(other.profile_name,cpu.profile_name);
            assert!(cache.lookup(1,&f,&[layout.clone()],OptTier::O2,&other).is_none(),stringify!($field));
            assert_ne!(fnv1a_hash_func(&f,&[layout.clone()],OptTier::O2,&cpu),fnv1a_hash_func(&f,&[layout.clone()],OptTier::O2,&other));
        )* }; }
        check_bits!(is_native,sse4_2,popcnt,lzcnt,bmi1,bmi2,avx2,fma,avx512f,
            avx512vl,avx512dq,avx512bw,avx512_vpopcntdq,movbe,adx,erms);
        assert!(cache.lookup(1,&f,&[layout],OptTier::O2,&cpu).is_some());
    }
    #[test]
    fn string_cpu_fields_are_exact_dependencies() {
        let f=input(); let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        cache.insert(1,entry(&f,&[],&cpu));
        assert!(cache.lookup(1,&f,&[],OptTier::O2,&cpu).is_some());
        // Each string field flipped alone: exact lookup and key hash must both see it.
        let mut p=cpu.clone(); p.profile_name.push('!');
        let mut m=cpu.clone(); m.model_name.push('!');
        let mut v=cpu.clone(); v.vendor.push('!');
        // Boundary shift: one byte moved from profile_name into model_name must still differ.
        let mut s=cpu.clone(); let c=s.profile_name.pop().unwrap(); s.model_name.insert(0,c);
        for (label,other) in [("profile_name",p),("model_name",m),("vendor",v),("boundary_shift",s)] {
            assert!(cache.lookup(1,&f,&[],OptTier::O2,&other).is_none(),"{label}");
            assert_ne!(fnv1a_hash_func(&f,&[],OptTier::O2,&cpu),fnv1a_hash_func(&f,&[],OptTier::O2,&other),"{label}");
        }
    }
    #[test]
    fn span_is_a_conservative_key_component() {
        // Span is part of SirFunc's derived Hash and PartialEq. A span-only change is a
        // false miss (recomputed), never a wrong hit.
        let f=input(); let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        cache.insert(1,entry(&f,&[],&cpu));
        let mut moved=f.clone(); moved.span=crate::span::Span::new(5,9);
        assert_ne!(f.span,moved.span);
        assert!(cache.lookup(1,&moved,&[],OptTier::O2,&cpu).is_none());
        assert_ne!(fnv1a_hash_func(&f,&[],OptTier::O2,&cpu),fnv1a_hash_func(&moved,&[],OptTier::O2,&cpu));
    }
    #[test]
    fn insert_is_bounded_and_refusal_is_only_a_miss() {
        let f=input(); let cpu=CpuFeatures::baseline(); let mut cache=FunctionCache::default();
        for i in 0..2048u64 { cache.insert(i,entry(&f,&[],&cpu)); }
        assert_eq!(cache.entries,2048);
        let mut extra=f.clone(); extra.name="overflow".into();
        cache.insert(9999,entry(&extra,&[],&cpu));
        assert_eq!(cache.entries,2048);
        assert!(cache.lookup(9999,&extra,&[],OptTier::O2,&cpu).is_none());
        assert!(cache.lookup(0,&f,&[],OptTier::O2,&cpu).is_some());
    }
}

/// Owned-revision adapter for legacy mutable passes. The entire candidate and
/// environment are invalidated and rechecked; no per-pass preservation claims,
/// caller-set dirty flags or incremental fast path are trusted here. Baseline
/// remains usable on Result::Err. Cloning cost is explicit and currently whole-
/// program, so this is not substituted silently for the latency-sensitive API.
pub fn optimize_revision_with_tier(
    baseline:&crate::verified::VerifiedRevision,
    tier:OptTier,
    cpu:&CpuFeatures,
    pgo_weights:Option<&HashMap<String,u64>>,
)->Result<(crate::verified::VerifiedRevision,SuperoptReport),crate::diag::Diagnostic> {
    let mut transaction=baseline.edit();
    let report=optimize_program_with_tier(transaction.program_mut(),tier,cpu,pgo_weights)?;
    let candidate=transaction.commit()?;
    Ok((candidate,report))
}
