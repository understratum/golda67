# P1 Phase 2: E0902 at -O2/-O3 for cross targets (`SirExpr::Lea`)

## Symptom

`golda build <prog> --target linux-aarch64` at `-O2`/`-O3` fails with
`E0902 unsupported SIR expression`; at `-O0` it passes. The report names
`cross_add_mul.gld` (`add_mul`), which is not in this tree (see Notes).

## Node introduced by the optimizer

`SirExpr::Lea { base, index, scale, disp }`. The e-graph (O2+, `tiers.rs` step 6)
rewrites small multiplies and shifts into it:

| source expression | introduced node |
|---|---|
| `a * 3`, `a * 5`, `a * 9` | `Lea` (`a + a*2`, `a + a*4`, `a + a*8`) |
| `a << 1`, `a << 2`, `a + a`, `a + b*4` | `Lea` |

Nothing in the source names `Lea`; it is the optimizer's output. Reproduced:

| probe | O0 aarch64 | O2/O3 aarch64 | O2/O3 riscv64 |
|---|---|---|---|
| `a*5 + b` (`/tmp/p2/mul5.gld`) | OK | E0902 in `add_mul` | not measured |
| `(a<<2) + a` (`/tmp/p2/lea.gld`) | OK | E0902 in `f` | E0902 in `f` |
| `a*b + a - b` (`/tmp/p2/cross_add_mul.gld`, recreated) | OK | OK | not measured |

The recreated `cross_add_mul` passes at every level, so its exact body is
different from the reported program. The `Lea` cause is shown by the probes above.

## Where it is cut

`src/sir_verify.rs`, `verify_target`, the per-target `supported` list (~L579). `Lea`
was missing from it for `LinuxAarch64` and `LinuxRiscv64`.

## Backend evidence

- `src/codegen_aarch64.rs` `emit_expr`, `SirExpr::Lea` (~L851): emits base + index
  shifted by `log2(scale)` for scales 1/2/4/8. Any other scale is emitted as a shift
  of 0, which is a silent miscompile. The verifier must therefore reject them.
- `src/codegen_riscv64.rs`: no `Lea` arm (grep is empty). The node is not emitted.
- `src/codegen_x86_64.rs`: emits `Lea` (~L1939, ~L2092). x86 was never rejected.

## Decision

1. **AArch64: fix.** Accept `Lea` only for `scale in {1,2,4,8}`. This matches the
   emitter and the only scales the optimizer produces. Other scales stay E0902.
2. **RISC-V64: no fix.** The node is not emitted, so the verifier keeps rejecting it.
   Enabling it needs a RISC-V `Lea` emitter first. That is a separate change, and it
   is recommended as the follow-up. Until then, `linux-riscv64 -O2/-O3` on such
   programs stays fail-closed with E0902.

## Phase 4 addendum (RISC-V admitted)

Decision 2 above is superseded by P1 phase 4: `codegen_riscv64.rs` now emits `SirExpr::Lea`
(SLLI + ADD, scales 1/2/4/8), and `sir_verify.rs` admits `Lea` for `linux-riscv64` under the
same scale rule. The O2 riscv64 build of the Lea program is no longer E0902. Tests:
`tests/riscv64_lea_subset_tests.rs`. Execution evidence: `benchmarks/p1_riscv64_lea_execution.md`.

## Tests (phase 2 state, historical)

`tests/aarch64_lea_subset_tests.rs` (5 tests; the RISC-V-reject tests were moved to
`riscv64_lea_subset_tests.rs` in phase 4):
- positive: the optimizer's `Lea` forms compile for `linux-aarch64` at O2 and O3, with
  a premise check that `Lea` appears in SIR;
- positive: scales 1/2/4/8 are accepted by `verify_target` for aarch64;
- negative: scale 3 is E0902 for aarch64;
- negative: scales 1/2/4/8 are E0902 for riscv64;
- negative: the O2 riscv64 build of the optimizer's `Lea` program stays E0902.

## Execution check (partial, stated plainly)

No `qemu-aarch64` is installed. I used a Unicorn AArch64 emulator with a small ELF
loader and exit-syscall hook (`/tmp/p2/emu/`, not in the repo).

- 96 cases (8 `Lea` forms × 4 argument pairs × O0/O2/O3) build and print the expected
  values, including negative inputs. Script: `/tmp/p2/emu/matrix.py`.
- **Gap:** at O2/O3 the optimizer constant-folds these programs. The disassembly of
  the O2 `mul5` binary shows `f` as `mov x0, #-8`, so the emitted `Lea` code never ran
  on runtime data. The `Lea` emitter's machine code is therefore **not** execution
  verified. The backend evidence above is by code reading only.
- Closing this gap needs a way to pass non-constant inputs to the optimized code
  (for example argv or stdin, which the language does not expose in this form), or a
  test-only way to call a non-folded function. It is an open item.

## Notes

- `benchmarks/p9_qemu/cross_add_mul.gld` is not in the working tree, `origin/main`,
  git history, or the filesystem. The probes are recreated under `/tmp/p2/`, so the
  exact reported program could not be run.
- Phase 2 does not claim the reported program is fixed. It claims the `Lea` cause
  behind the E0902 class, and that the reported program is not reproduced.
