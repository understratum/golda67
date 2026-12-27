#![forbid(unsafe_code)]
//! P9: `benchmarks/p9_qemu/page_mapping.gld` (round trip: map, protect, write,
//! read, unmap through `&mut [int]` status slices) must compile to a valid ELF
//! for linux-aarch64 and linux-riscv64 at every tier.
//!
//! This is ELF-level evidence only. Execution is checked by the Unicorn matrix
//! `benchmarks/p9_qemu/run_page_mapping_matrix.py`, which exits 0 on every
//! target and tier. Before the slice-`Let` fix in `codegen_aarch64.rs` /
//! `codegen_riscv64.rs`, the same program exited with 102 (length of the status
//! slice never stored).

use golda::{ast::{OptTier, TargetOs}, cpu::CpuFeatures};

const PAGE_MAPPING: &str = include_str!("../benchmarks/p9_qemu/page_mapping.gld");
const TIERS: [OptTier; 4] = [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3];

#[test]
fn page_mapping_gld_compiles_to_elf_for_aarch64_and_riscv64_at_every_tier() {
    let targets = [(TargetOs::LinuxAarch64, 183u16), (TargetOs::LinuxRiscv64, 243u16)];
    for (target, machine) in targets {
        for tier in TIERS {
            let artifact = golda::compile_source_with_options(PAGE_MAPPING, target, CpuFeatures::baseline(), tier, None)
                .unwrap_or_else(|d| panic!("{target:?} {tier:?}: {} ({})", d.title, d.code));
            assert_eq!(&artifact.bytes[0..4], b"\x7fELF", "{target:?} {tier:?}: not an ELF");
            assert_eq!(
                u16::from_le_bytes([artifact.bytes[18], artifact.bytes[19]]),
                machine,
                "{target:?} {tier:?}: wrong e_machine"
            );
        }
    }
}
