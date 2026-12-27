# P1 phase 4: RISC-V `Lea` execution evidence

Scope: `SirExpr::Lea` for `linux-riscv64`, scales 1/2/4/8 (emitter `src/codegen_riscv64.rs`,
admission `src/sir_verify.rs`). Tests: `tests/riscv64_lea_subset_tests.rs`.

## Caveat: constant folding

`main` calls the Lea-bearing function with constants, and O2/O3 fold those calls. The
program's own execution therefore never runs the emitted `Lea` on a live input. The matrix
below does the following instead:

1. builds each program with `golda build --target linux-riscv64 -O2/-O3`;
2. finds the callee `f` in the ELF: the nearest `addi sp, sp, -N` before the first
   `slli a0, a0, N` that feeds `add a0, a0, a1` (checked with capstone);
3. runs `f` directly in a Unicorn `UC_ARCH_RISCV / UC_MODE_RISCV64` emulator with
   arbitrary `a0`/`a1`, comparing `a0` at `exit_group` against a Python reference.

Disassembly of the O2 `shl2_plus_a`/`mul5_plus_b` callee shows the emitted shape, for example
`slli a0,a0,2`, `addi sp,sp,-0x10`, `sd a0,0(sp)`, `ld a1,0(sp)`, `add a0,a0,a1`.

## Result (verbatim, `python3 benchmarks/p1_riscv64_lea_matrix.py O2 O3`)

```
shl1         O2 fn@0x100c8 cases=10 fails=0 []
shl2_plus_a  O2 fn@0x100c8 cases=10 fails=0 []
mul3         O2 fn@0x100c8 cases=10 fails=0 []
mul5_plus_b  O2 fn@0x100c8 cases=10 fails=0 []
mul9         O2 fn@0x100c8 cases=10 fails=0 []
mul8         O2 fn@0x100c8 cases=10 fails=0 []
shl1         O3 fn@0x100c8 cases=10 fails=0 []
shl2_plus_a  O3 fn@0x100c8 cases=10 fails=0 []
mul3         O3 fn@0x100c8 cases=10 fails=0 []
mul5_plus_b  O3 fn@0x100c8 cases=10 fails=0 []
mul9         O3 fn@0x100c8 cases=10 fails=0 []
mul8         O3 fn@0x100c8 cases=10 fails=0 []
TOTAL cases=120 fails=0
```

Inputs per program: (0,0), (1,0), (2,3), (7,-5), (-3,11), (1000,-1), (2^31-1,1), (-2^31,2),
(2^40+3,-7), (-2^40,123456789). Values are 64-bit wrapped.

O0 is a control: no `Lea` is emitted at O0, so the script reports `NO_LEA_BODY_FOUND`
(not a failure of the emitter).

## Not covered (stated plainly)

- `disp != 0` and `base: Some` with a non-zero displacement are checked only at the verifier
  (`lea_with_displacement_is_accepted_for_riscv64`), not executed. The optimizer does not
  produce a displacement, so it does not appear in the matrix.
- Scale 3 is rejected (E0902), so there is no execution case for it.
- No mutation test was run to show the matrix catches a wrong shift. The exact-value check
  over 10 inputs per program is the argument that it would.
- No real RISC-V hardware or qemu-riscv64 was used. Unicorn is the only executor.
