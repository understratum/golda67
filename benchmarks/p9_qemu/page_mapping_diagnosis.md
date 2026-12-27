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

## Status

**Fix in `main` through this branch's PR** (not yet merged when this line was
written; see the PR for the merge state). The fix is the slice-`Let` store in
`src/codegen_aarch64.rs` and `src/codegen_riscv64.rs`: when the destination
slot is a slice, the length register is stored at `off + 8` as well as the
pointer at `off`. The layout matches the `SirExpr::Var` load on both targets.
Scalar paths are unchanged. x86-64 already stores both words in
`emit_store_expr_into_slot` and is the reference for this change.

Checks:

- `tests/p9_page_mapping_elf_tests.rs`: `page_mapping.gld` compiles to a valid
  ELF for linux-aarch64 and linux-riscv64 at O0..O3 (ELF level).
- `benchmarks/p9_qemu/run_page_mapping_matrix.py`: builds the same 8 cases and runs
  them in the Unicorn harness; every case must exit 0. Before the fix: 8 of 8
  exit 102 (`probe_out_baseline.txt`, in git history at `00b3582`; removed from the tree by `0b56095`); with
  the fix: 8 of 8 exit 0 (candidate experiment on the runner).

## Limits (stated plainly)

- Unicorn emulation only. No QEMU or hardware run.
- The sandbox has no Rust toolchain (`static.rust-lang.org` is unreachable), so
  the compiler is built and run in CI only.
- The harness supports `mmap`, `mprotect`, `munmap`, `madvise`, `write`, `exit`,
  `exit_group`. Any other syscall returns `-ENOSYS` and is reported.
- The fix is validated on the 4-syscall page-mapping program only. Other
  slice-`Let` shapes on AArch64 and RISC-V are not covered by the probe.
