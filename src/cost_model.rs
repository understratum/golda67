use crate::ast::{BinOp, SirExpr, UnaryOp};
use crate::cpu::CpuFeatures;

/// `uops.info`-calibrated Microarchitectural Cost Model & Mini `llvm-mca` Port Simulator.
///
/// Models:
/// - Execution port pressure (`P0, P1, P5, P6` ALU/SIMD, `P2/P3` Load, `P4` Store),
/// - Instruction latency (critical-path cycles) & reciprocal throughput (`uops`),
/// - Microarchitectural hazard blacklists:
///   * Skylake/CascadeLake/IceLake 512-bit `ZMM` frequency-license downclocking on tiny loops,
///   * AMD Zen1/Zen2 microcoded `PDEP`/`PEXT` (~18 cycles vs 3 cycles on BMI2 hardware).
#[derive(Debug, Clone, Copy)]
pub struct OpProfile {
    pub latency: u32,
    pub rthroughput_x100: u32, // e.g. 25 = 0.25 cycles/iter (4/cycle), 50 = 0.50, 100 = 1.00
    pub alu_uops: u32,
    pub mem_load_uops: u32,
    pub mem_store_uops: u32,
    pub code_bytes: u32,
}

#[derive(Debug, Clone)]
pub struct McaSimulation {
    pub total_uops: u32,
    pub critical_path_cycles: u32,
    pub port_bound_cycles_x100: u32,
    pub recommended_unroll: usize,
    pub recommended_accumulators: usize,
    pub recommended_prefetch_dist: usize,
}

impl CpuFeatures {
    /// Returns true if `PDEP`/`PEXT` is microcoded on this microarchitecture (Zen1 / Zen2 blacklist).
    pub fn has_slow_microcoded_pdep(&self) -> bool {
        let m = self.model_name.to_ascii_lowercase();
        m.contains("zen1") || m.contains("zen2") || m.contains("epyc 7") && !self.avx512f
    }

    /// Returns true if 512-bit ZMM vectors incur license downclocking on short trip counts.
    pub fn has_zmm_downclock_penalty(&self) -> bool {
        if !self.avx512f {
            return false;
        }
        let m = self.model_name.to_ascii_lowercase();
        !m.contains("zen4") && !m.contains("zen5")
    }

    /// Selects optimal SIMD width (128, 256, or 512 bits) for a loop with known or estimated trip count!
    pub fn optimal_simd_bits_for_trip_count(&self, trip_count: Option<usize>) -> usize {
        if self.avx512f {
            match trip_count {
                // Avoid waking 512-bit ZMM upper lanes for tiny loops (< 32 elements) on Intel Xeon
                Some(n) if n < 32 && self.has_zmm_downclock_penalty() => {
                    if self.avx2 { 256 } else { 128 }
                }
                _ => 512,
            }
        } else if self.avx2 {
            256
        } else {
            128
        }
    }
}

/// `uops.info` latency & throughput table for SIR operations on `cpu`.
pub fn profile_sir_expr(expr: &SirExpr, cpu: &CpuFeatures) -> OpProfile {
    match expr {
        SirExpr::Int(_) | SirExpr::Bool(_) | SirExpr::FloatBits(_) | SirExpr::StrId(_) => {
            OpProfile {
                latency: 0,
                rthroughput_x100: 25,
                alu_uops: 1,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 5,
            }
        }
        SirExpr::Var(_) => OpProfile {
            latency: 1,
            rthroughput_x100: 25,
            alu_uops: 0,
            mem_load_uops: 0,
            mem_store_uops: 0,
            code_bytes: 3,
        },
        SirExpr::Lea { .. } => OpProfile {
            latency: 1, // 1-cycle 3-operand LEA on P1/P5!
            rthroughput_x100: 50,
            alu_uops: 1,
            mem_load_uops: 0,
            mem_store_uops: 0,
            code_bytes: 4,
        },
        SirExpr::AndNot(_, _) | SirExpr::Blsr(_) | SirExpr::Blsi(_) => {
            if cpu.bmi1 {
                OpProfile {
                    latency: 1,
                    rthroughput_x100: 50,
                    alu_uops: 1,
                    mem_load_uops: 0,
                    mem_store_uops: 0,
                    code_bytes: 5,
                }
            } else {
                OpProfile {
                    latency: 2,
                    rthroughput_x100: 50,
                    alu_uops: 2,
                    mem_load_uops: 0,
                    mem_store_uops: 0,
                    code_bytes: 6,
                }
            }
        }
        SirExpr::Popcnt(_) => {
            if cpu.popcnt {
                OpProfile {
                    latency: 3,
                    rthroughput_x100: 100, // Port 1 on Intel/AMD
                    alu_uops: 1,
                    mem_load_uops: 0,
                    mem_store_uops: 0,
                    code_bytes: 5,
                }
            } else {
                OpProfile {
                    latency: 12,
                    rthroughput_x100: 400,
                    alu_uops: 12,
                    mem_load_uops: 0,
                    mem_store_uops: 0,
                    code_bytes: 48,
                }
            }
        }
        SirExpr::Tzcnt(_) | SirExpr::Lzcnt(_) => {
            if cpu.bmi1 && cpu.lzcnt {
                OpProfile {
                    latency: 3,
                    rthroughput_x100: 100,
                    alu_uops: 1,
                    mem_load_uops: 0,
                    mem_store_uops: 0,
                    code_bytes: 5,
                }
            } else {
                OpProfile {
                    latency: 4,
                    rthroughput_x100: 150,
                    alu_uops: 3,
                    mem_load_uops: 0,
                    mem_store_uops: 0,
                    code_bytes: 14,
                }
            }
        }
        SirExpr::Fma { .. } => OpProfile {
            latency: 4, // vfmadd213sd on P0/P1
            rthroughput_x100: 50,
            alu_uops: 1,
            mem_load_uops: 0,
            mem_store_uops: 0,
            code_bytes: 5,
        },
        SirExpr::RuntimeDivMagic { .. } => OpProfile {
            latency: 4, // mul rdx + shr (vs 35-cycle idiv!)
            rthroughput_x100: 100,
            alu_uops: 2,
            mem_load_uops: 0,
            mem_store_uops: 0,
            code_bytes: 9,
        },
        SirExpr::Unary { op, .. } => match op {
            UnaryOp::Neg | UnaryOp::BitNot | UnaryOp::Not => OpProfile {
                latency: 1,
                rthroughput_x100: 25,
                alu_uops: 1,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 3,
            },
        },
        SirExpr::Binary { op, .. } => match op {
            BinOp::Add | BinOp::Sub | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor => OpProfile {
                latency: 1,
                rthroughput_x100: 25,
                alu_uops: 1,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 3,
            },
            BinOp::Shl | BinOp::Shr => {
                if cpu.bmi2 {
                    OpProfile {
                        latency: 1,
                        rthroughput_x100: 50, // shlx/sarx: 1 uop vs 3 uops for `shl rax, cl` on Intel!
                        alu_uops: 1,
                        mem_load_uops: 0,
                        mem_store_uops: 0,
                        code_bytes: 5,
                    }
                } else {
                    OpProfile {
                        latency: 1,
                        rthroughput_x100: 150,
                        alu_uops: 2,
                        mem_load_uops: 0,
                        mem_store_uops: 0,
                        code_bytes: 3,
                    }
                }
            }
            BinOp::Mul => OpProfile {
                latency: 3,
                rthroughput_x100: 100,
                alu_uops: 1,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 4,
            },
            BinOp::Div | BinOp::Rem | BinOp::SafeDiv => OpProfile {
                latency: 35,
                rthroughput_x100: 1200,
                alu_uops: 10,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 12,
            },
            _ => OpProfile {
                latency: 1,
                rthroughput_x100: 50,
                alu_uops: 1,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 6,
            },
        },
        SirExpr::FloatBin { op, .. } => match op {
            BinOp::Add | BinOp::Sub => OpProfile {
                latency: 4,
                rthroughput_x100: 50,
                alu_uops: 1,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 4,
            },
            BinOp::Mul => OpProfile {
                latency: 4,
                rthroughput_x100: 50,
                alu_uops: 1,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 4,
            },
            BinOp::Div => OpProfile {
                latency: 14,
                rthroughput_x100: 400,
                alu_uops: 1,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 4,
            },
            _ => OpProfile {
                latency: 3,
                rthroughput_x100: 100,
                alu_uops: 1,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 5,
            },
        },
        SirExpr::Index { .. } | SirExpr::FieldLoad { .. } => OpProfile {
            latency: 5, // L1D load-to-use latency
            rthroughput_x100: 50,
            alu_uops: 0,
            mem_load_uops: 1,
            mem_store_uops: 0,
            code_bytes: 5,
        },
        SirExpr::Select { .. } | SirExpr::Min(_, _) | SirExpr::Max(_, _) | SirExpr::Abs(_) => {
            OpProfile {
                latency: 2,
                rthroughput_x100: 50,
                alu_uops: 2,
                mem_load_uops: 0,
                mem_store_uops: 0,
                code_bytes: 7,
            }
        }
        _ => OpProfile {
            latency: 4,
            rthroughput_x100: 100,
            alu_uops: 2,
            mem_load_uops: 0,
            mem_store_uops: 0,
            code_bytes: 8,
        },
    }
}

/// Recursive total machine cost (weighted latency * 10 + uops * 4 + code_bytes) used by the E-graph extractor!
pub fn expr_machine_cost(expr: &SirExpr, cpu: &CpuFeatures) -> u64 {
    let p = profile_sir_expr(expr, cpu);
    let self_cost = u64::from(p.latency) * 10 + u64::from(p.alu_uops) * 4 + u64::from(p.code_bytes);
    let child_cost = match expr {
        SirExpr::Unary { expr: a, .. }
        | SirExpr::Popcnt(a)
        | SirExpr::Tzcnt(a)
        | SirExpr::Lzcnt(a)
        | SirExpr::Bswap(a)
        | SirExpr::Blsr(a)
        | SirExpr::Blsi(a)
        | SirExpr::Abs(a) => expr_machine_cost(a, cpu),
        SirExpr::Binary { lhs, rhs, .. }
        | SirExpr::FloatBin { lhs, rhs, .. }
        | SirExpr::Rotl(lhs, rhs)
        | SirExpr::Rotr(lhs, rhs)
        | SirExpr::AndNot(lhs, rhs)
        | SirExpr::Min(lhs, rhs)
        | SirExpr::Max(lhs, rhs) => expr_machine_cost(lhs, cpu) + expr_machine_cost(rhs, cpu),
        SirExpr::Fma { a, b, c }
        | SirExpr::Clamp(a, b, c)
        | SirExpr::Select {
            cond: a,
            then_val: b,
            else_val: c,
        } => expr_machine_cost(a, cpu) + expr_machine_cost(b, cpu) + expr_machine_cost(c, cpu),
        SirExpr::Lea { base, index, .. } => {
            base.as_ref().map_or(0, |b| expr_machine_cost(b, cpu)) + expr_machine_cost(index, cpu)
        }
        SirExpr::RuntimeDivMagic { dividend, .. } => expr_machine_cost(dividend, cpu),
        SirExpr::Index { idx, .. } => expr_machine_cost(idx, cpu),
        _ => 0,
    };
    self_cost + child_cost
}

/// Mini `llvm-mca` loop body analyzer: computes port-bound reciprocal throughput, critical path,
/// optimal multi-accumulator count (`latency / throughput`), unroll factor, and prefetch distance!
pub fn simulate_loop_mca(body_exprs: &[&SirExpr], stores: u32, cpu: &CpuFeatures) -> McaSimulation {
    let mut alu_uops = 0u32;
    let mut load_uops = 0u32;
    let mut crit_lat = 1u32;

    fn accumulate(e: &SirExpr, cpu: &CpuFeatures, alu: &mut u32, ld: &mut u32) -> u32 {
        let p = profile_sir_expr(e, cpu);
        *alu += p.alu_uops;
        *ld += p.mem_load_uops;
        let sub = match e {
            SirExpr::Unary { expr: a, .. }
            | SirExpr::Popcnt(a)
            | SirExpr::Blsr(a)
            | SirExpr::Blsi(a)
            | SirExpr::Abs(a) => accumulate(a, cpu, alu, ld),
            SirExpr::Binary { lhs, rhs, .. }
            | SirExpr::FloatBin { lhs, rhs, .. }
            | SirExpr::AndNot(lhs, rhs) => {
                accumulate(lhs, cpu, alu, ld).max(accumulate(rhs, cpu, alu, ld))
            }
            SirExpr::Fma { a, b, c } => accumulate(a, cpu, alu, ld)
                .max(accumulate(b, cpu, alu, ld))
                .max(accumulate(c, cpu, alu, ld)),
            SirExpr::Index { idx, .. } => accumulate(idx, cpu, alu, ld),
            _ => 0,
        };
        p.latency + sub
    }

    for e in body_exprs {
        crit_lat = crit_lat.max(accumulate(e, cpu, &mut alu_uops, &mut load_uops));
    }

    // Modern x86-64 (Ice Lake / Zen4): 4 ALU ports, 2 Load ports, 1–2 Store ports
    let alu_cycles_x100 = (alu_uops * 100) / 4;
    let load_cycles_x100 = (load_uops * 100) / 2;
    let store_cycles_x100 = stores * 100;
    let port_bound_x100 = alu_cycles_x100
        .max(load_cycles_x100)
        .max(store_cycles_x100)
        .max(25);

    // Little's Law for multi-accumulator ILP: `accumulators = ceil(crit_lat / port_bound)`
    let needed_acc = ((crit_lat * 100 + port_bound_x100 - 1) / port_bound_x100)
        .clamp(1, 4) as usize;
    let recommended_unroll = if alu_uops + load_uops <= 8 { 4 } else { 2 };
    // L2 latency ~14 cycles, L3/DRAM ~60 cycles -> prefetch 8..16 cache lines ahead
    let ii_cycles = (port_bound_x100.max(100) / 100).max(1) as usize;
    let recommended_prefetch_dist = (64 / ii_cycles).clamp(8, 32);

    McaSimulation {
        total_uops: alu_uops + load_uops + stores,
        critical_path_cycles: crit_lat,
        port_bound_cycles_x100: port_bound_x100,
        recommended_unroll,
        recommended_accumulators: needed_acc,
        recommended_prefetch_dist,
    }
}

/// Cost-oracle decision for `cmov` vs branch (`uops.info`: unpredictable branch mispredict ~16 cycles).
pub fn should_select_use_cmov(
    then_expr: &SirExpr,
    else_expr: &SirExpr,
    branch_is_biased: bool,
    cpu: &CpuFeatures,
) -> bool {
    let tc = expr_machine_cost(then_expr, cpu);
    let ec = expr_machine_cost(else_expr, cpu);
    let cmov_cost = tc + ec + 18;
    // Biased branch (e.g. error check) pays ~1 cycle predicted; unbiased pays ~80 cost units mispredict!
    let branch_expected_cost = if branch_is_biased {
        tc.min(ec) + 12
    } else {
        (tc + ec) / 2 + 85
    };
    cmov_cost <= branch_expected_cost
}
