# P9 phase A: page_mapping exit=102 — diagnosis

Evidence level: **Unicorn emulation** (syscall-intercepting harness). Not QEMU,
not real hardware. The toolchain was not available in the sandbox, so every
compile and emulation ran on a GitHub Actions `ubuntu-latest` runner through
`.github/workflows/p9-page-mapping-probe.yml`; output is committed to
`benchmarks/p9_qemu/probe_out*.txt`.

## Symptom

`benchmarks/p9_qemu/page_mapping.gld` (same program as
`tests/page_mapping_runtime_tests.rs::aarch64_and_riscv64_emit_typed_page_mapping_elfs`,
expected exit 0) exits with **102** on linux-aarch64 and linux-riscv64 at
O0, O1, O2 and O3 (8 of 8 runs; `probe_out_baseline.txt`).

## Where 102 comes from

`102` is not a syscall, not a return value of `main`, and not a `cleanup_pages`
count (`cleanup_pages` returns `1 + …` only per failed unmap). It is a
**runtime invariant trap** in the page-mapping helpers:

- `runtime/linux_page_mapping_aarch64.S`: `.Lmap_bad_status`, `.Lprotect_bad_status`,
  `.Lunmap_bad_status` each do `mov x0,#102; mov x8,#94; svc #0`.
- `runtime/linux_page_mapping_riscv64.S`: the same with `li a0,102; li a7,94; ecall`.

They run when the status slice length is `< 1` (`x2` for map/unmap, `x3` for protect).

## Emulated syscall trace (baseline, all 8 runs identical)

```
mmap(0, 0x2000, 3, 0x22)            -> 0x400000000000
mprotect(0x400000001000, 0x1000, 3) -> 0
exit_group(102)                     <- no munmap: trap inside __rt_page_unmap
```

Registers at exit (AArch64, O0): `x1=0x7ffeffffefe8` (status pointer, valid stack
address), **`x2=0` (status length)**. The last 200 executed instructions end in
`cmp x2,#1; b.lt <bad_status>` at the entry of `__rt_page_unmap` (`0x4006bc`).

## Root cause (proven at SIR and machine level)

SIR at O0 (`probe_out_baseline.txt`, `FUNC unmap_wrapper`):

```
params = [mapping: MappedPages, status: Slice{mutable:true}, __sret]
body   = [ Let { slot: 3 /* __page_unmap_status: Slice, qword_count 2 */,
                 init: Var(1) /* status: Slice */ },
           Let { slot: 4, init: StdCall { UnmapPages, [Var(0), Var(3)] } }, ... ]
```

`SirStmt::Let`/`Assign` copies a slice local from a slice value. In the native
code generators the copy stores **only the first register**:

- `src/codegen_aarch64.rs:410-416`: `emit_expr(init)` (which loads `x0`=ptr and
  `x1`=len for a slice `Var`), then `emit_str_fp_off(0, off)` only.
- `src/codegen_riscv64.rs:388-394`: same with `a0` / `emit_sd_fp(10, off)`.

The disassembly of `unmap_wrapper` (0x400110) shows it: `str x0,[x29,#0x30]` and
no store to `[x29,#0x38]`, yet `ldr x1,[x29,#0x38]` then feeds the length into
`UnmapPages`. The length cell is never written, so `__rt_page_unmap` receives
`x2 = 0` and traps with 102.

Why it was not caught: the aarch64 and riscv64 tests in
`tests/page_mapping_runtime_tests.rs` only check ELF machine id and helper bytes
(`aarch64_and_riscv64_emit_typed_page_mapping_elfs`). No cross-target test
executes a slice `Let`. The x86-64 native path is correct (its own test passes).

## Linux numbers (generic table)

Runtime uses `mmap=222`, `mprotect=226`, `munmap=215` on both AArch64
(`mov x8,#…`) and RISC-V (`li a7,…`). These match the generic Linux table and the
harness. Exit is `exit_group=94` on both. The numbers are **not** the cause.

## Candidate fix (STOP: touches two files, so not committed)

`benchmarks/p9_qemu/candidate_let_slice_len.patch`: in both codegens, after the
first-register store in `Let`/`Assign`, also store the length register when the
slot is a slice:

```rust
if self.slot_is_slice.get(*slot).copied().unwrap_or(false) {
    self.emit_str_fp_off(1, off + 8);   // aarch64; riscv64: emit_sd_fp(11, off + 8)
}
```

Experiment (applied on the CI runner only, `src/` untouched in git): **8 of 8 runs
exit 0** with the trace `mmap → mprotect → munmap(0x400000000000, 0x2000) → exit(0)`
(`benchmarks/p9_qemu/probe_out.txt`).

## Why this is STOP, not a commit

The coordinator's rule: a fix that is wider than one file is a stop with a plan.
This fix needs both `codegen_aarch64.rs` and `codegen_riscv64.rs`, and it changes
every slice `Let`/`Assign` on both targets, so the blast radius is wider than a
page-mapping test. The plan, to be approved before any commit:

1. Apply the patch to `src/codegen_aarch64.rs` and `src/codegen_riscv64.rs`.
2. Add `page_mapping_runtime_tests` cases that execute the program under Unicorn
   (harness `benchmarks/p9_qemu/unicorn_linux_svc.py`) for both targets and O0..O3,
   with expected exit 0, plus a regression that the trap (102) is gone.
3. Re-run the full aarch64 and riscv64 suites (`aarch64_lea_subset_tests`,
   `riscv64_lea_subset_tests`, `page_mapping_runtime_tests`, the cross-target
   schema tests) and the full `cargo test --release --no-fail-fast`.
4. Check that the slice-`Let` change does not alter any x86-64 output (the patch
   does not touch x86).
5. QEMU run when available; until then, Unicorn is the strongest evidence.

## Limits (stated plainly)

- Unicorn emulation only. No QEMU or hardware run.
- The sandbox has no Rust toolchain (`static.rust-lang.org` is unreachable), so
  the compiler is built and run in CI only.
- The harness supports `mmap`, `mprotect`, `munmap`, `madvise`, `write`, `exit`,
  `exit_group`. Any other syscall returns `-ENOSYS` and is reported.
- The candidate fix is validated on the 4-syscall page-mapping program only. Other
  slice-`Let` shapes on AArch64 and RISC-V are not covered by the probe.
