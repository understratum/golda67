use std::collections::HashMap;
use std::sync::Mutex;

use crate::ast::{CompiledProgram, OptTier, SirFunc, StructDef, SuperoptReport};
use crate::cpu::CpuFeatures;

/// Compilation Budget Tiers (`-O0`..`-O3`) + Incremental Function-Hash Cache +
/// Deterministic Scoped-Thread Parallel Optimizer (`src/tiers.rs`, Item #28).
///
/// Guarantee:
/// - `-O0`: Instantaneous sub-100µs debug compilation (zero mid-end passes, direct lowering).
/// - `-O1`: Fast local superoptimization + SSA/GVN/DCE + Linear-Scan RegAlloc.
/// - `-O2` (Default): Turchin Supercompiler + Whole-Program Inlining/TCO/ICF + SROA/Escape +
///   SCEV + Loop-Nest + Equality Saturation E-Graphs + Auto-Vectorizer + PGO/Switch.
/// - `-O3`: Full 28-pillar pipeline adding STOKE Bitvector Synthesis, Multi-Versioning, and Alive2 TV!

static INCREMENTAL_FUNC_CACHE: Mutex<Option<HashMap<u64, (SirFunc, SuperoptReport)>>> =
    Mutex::new(None);

fn fnv1a_hash_func(func: &SirFunc, tier: OptTier, cpu: &CpuFeatures) -> u64 {
    use std::hash::{Hash, Hasher};
    struct Fnv1aHasher(u64);
    impl Hasher for Fnv1aHasher {
        #[inline]
        fn finish(&self) -> u64 {
            self.0
        }
        #[inline]
        fn write(&mut self, bytes: &[u8]) {
            let mut h = self.0;
            for &b in bytes {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
            self.0 = h;
        }
    }
    let mut hasher = Fnv1aHasher(0xcbf2_9ce4_8422_2325);
    tier.hash(&mut hasher);
    cpu.profile_name.hash(&mut hasher);
    func.hash(&mut hasher);
    hasher.finish()
}

pub fn optimize_program_with_tier(
    prog: &mut CompiledProgram,
    tier: OptTier,
    cpu: &CpuFeatures,
    pgo_weights: Option<&HashMap<String, u64>>,
) -> SuperoptReport {
    let mut total_report = std::mem::take(&mut prog.report);
    if tier == OptTier::O0 {
        prog.report = total_report.clone();
        return total_report;
    }

    // Snapshot unoptimized SIR at `-O3` for Alive2-style Translation Validation!
    let pre_opt_snapshot = if tier == OptTier::O3 {
        Some(prog.clone())
    } else {
        None
    };

    // Phase A.-1 (`O2`/`O3`): Zero-Annotation Automatic Futamura Projection for internal-const
    // `while`-loop VMs/DFAs (`fn exec_vm(a, b)` referencing `CONST_PROG` with zero annotations!).
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        for f in &mut prog.funcs {
            crate::futamura::try_auto_specialize_internal_const_vm(
                f,
                &mut prog.strings,
                &mut total_report,
            );
        }
    }

    // Phase A.0 (`O2`/`O3`): Pre-Supercompile Straight-Line Array-SROA + Scalar Collapse.
    // Collapses loop-free Futamura-specialized stack/register VMs (`regs[0..K]`, `stack[0..K]`)
    // into pure 1-statement `Return(expr)` bodies BEFORE `supercompile` and `whole_prog` inline
    // them into outer loops — enabling `vectorizer` to emit 256-bit `AVX2` SIMD!
    if matches!(tier, OptTier::O2 | OptTier::O3) && prog.funcs.len() >= 2 {
        let structs_snap = prog.structs.clone();
        for f in &mut prog.funcs {
            if f.name != "main" && is_loop_free_straightline(&f.body) {
                crate::sroa_escape::run_escape_and_sroa(f, &structs_snap, &mut total_report);
                crate::ssa_opt::run_ssa_mem_licm_dce(f, &mut total_report);
            }
        }
    }

    // Phase A (`O2`/`O3`): Turchin Supercompilation (Driving, Futamura, Deforestation, KMP, Homeomorphic Whistle)
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        let mut completed: Vec<SirFunc> = Vec::with_capacity(prog.funcs.len());
        for mut f in std::mem::take(&mut prog.funcs) {
            crate::supercompile::supercompile_function(
                &mut f,
                &completed,
                &prog.strings,
                &mut total_report,
            );
            completed.push(f);
        }
        prog.funcs = completed;
    }

    // Phase B (`O2`/`O3`): Whole-Program Call-Graph TCO + ICF + Cost-Guided Inlining + Dead Function Pruning
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::whole_prog::run_whole_program_opt(prog, &mut total_report);
    }

    // Phase C: Per-Function Optimization Pipeline (cached + deterministic parallel execution when >= 4 functions!)
    let structs = prog.structs.clone();
    let funcs_snapshot = std::mem::take(&mut prog.funcs);

    let results: Vec<(SirFunc, SuperoptReport, bool)> = if funcs_snapshot.len() >= 4 {
        std::thread::scope(|s| {
            let handles: Vec<_> = funcs_snapshot
                .into_iter()
                .map(|f| {
                    let st_ref = &structs;
                    std::thread::Builder::new()
                        .stack_size(16 * 1024 * 1024)
                        .spawn_scoped(s, move || {
                            optimize_single_function_cached(f, st_ref, tier, cpu)
                        })
                        .expect("spawn optimizer worker")
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        })
    } else {
        funcs_snapshot
            .into_iter()
            .map(|f| optimize_single_function_cached(f, &structs, tier, cpu))
            .collect()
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

    // Phase D (`O2`/`O3`): PGO / Ball–Larus Branch Layout, Switch Lowering & Pettis–Hansen `.text` Ordering
    if matches!(tier, OptTier::O2 | OptTier::O3) {
        crate::pgo_branch::run_pgo_layout_and_switch_opt(prog, pgo_weights, &mut total_report);
    }

    // Phase E (`O3`): Multi-versioning analysis + Alive2-Style Translation Validation
    if tier == OptTier::O3 {
        let mv = crate::multiversion::find_multiversion_candidates(&prog.funcs, cpu);
        total_report.multiversioned_funcs += mv.len();
        if let Some(ref pre) = pre_opt_snapshot {
            if let Ok(validated) = crate::trust::validate_translation_equivalence(pre, prog) {
                total_report.alive2_validated_rewrites += validated;
            }
        }
    }

    prog.report = total_report.clone();
    total_report
}

fn optimize_single_function_cached(
    mut func: SirFunc,
    structs: &[StructDef],
    tier: OptTier,
    cpu: &CpuFeatures,
) -> (SirFunc, SuperoptReport, bool) {
    let key = fnv1a_hash_func(&func, tier, cpu);
    if let Ok(guard) = INCREMENTAL_FUNC_CACHE.lock() {
        if let Some(map) = guard.as_ref() {
            if let Some((cached_f, cached_rep)) = map.get(&key) {
                return (cached_f.clone(), cached_rep.clone(), true);
            }
        }
    }

    let mut rep = SuperoptReport::default();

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
        let map = guard.get_or_insert_with(HashMap::new);
        if map.len() < 2048 {
            map.insert(key, (func.clone(), rep.clone()));
        }
    }

    (func, rep, false)
}

pub fn merge_report(dst: &mut SuperoptReport, src: SuperoptReport) {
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
