# Optimizer verification and bare-metal emulation

This is evidence for the tested inputs, not a proof of complete correctness.
The regression suite `tests/optimizer_differential_tests.rs` checks unoptimized
reference evaluation against O0–O3 optimized SIR for 4 programs, 30 input pairs
and Linux, Windows and bare-metal x86-64 targets (1,440 comparisons). It runs
`verify_program` and `verify_target` before and after optimization. The scalar
reference evaluator does not implement LEA, so the test lowers LEA into
wrapping arithmetic *only on a cloned oracle view* after verifying the original
optimized SIR; unsupported oracle nodes still fail the test. A second Rust test
checks the corrected bare-metal UART instruction encodings on all four tiers.

`tests/optimizer_baremetal_emulation.py` additionally executes compiled code
using Unicorn 2.1.4, with one native Linux execution, one bare-metal x86-64
emulation and one minimal PE32+ Windows instruction emulation for each of nine
programs, O0–O3, and both before/after compilers. Each after result is checked
against an explicit expected exit code and output; differences in the before
build are reported rather than hidden. It checks emitted ELF segments and
rejects a bare-metal syscall, supplies an emulated ready 16550 UART, checks
empty, one-byte and multi-byte UART calls directly (including a deliberately
unmapped pointer for zero length and callee-save/stack restoration), and
observes IRQ-shadow writes. PE execution implements only GetStdHandle,
WriteFile and ExitProcess. Example setup and run:

```sh
python3 -m pip install --target /tmp/golda-unicorn unicorn==2.1.4
PYTHONPATH=/tmp/golda-unicorn python3 tests/optimizer_baremetal_emulation.py \
  /absolute/path/to/before/golda /absolute/path/to/after/golda
```

The before compiler in the recorded comparison was the same worktree with the
original e-graph from commit `51cb52217092828dace4f85ff5f7d30210be6e47`,
the original Debug-string GVN ordering, and the original UART. All 36 after
case/tier combinations passed across the three executions; 14 before/after
case/tier differences were recorded:

* O2/O3 effectful termination and output: the original e-graph discarded the
  effect under multiplication by zero; the new one preserves it.
* Original bare-metal UART output faulted when executed. Corrected REX encodings
  preserve the stack, load from the intended pointer and use the proper length
  register; an additional zero-length guard avoids reading the pointer at all.

**Limits:** Unicorn is instruction-level emulation, not a real boot, firmware,
serial device, memory protection model, interrupt, driver or physical-hardware
test. The PE shim is not Windows or Wine and does not validate arbitrary Win32
APIs, OS loading or security properties. Both emulators model only the paths
used by these cases. In particular, the current x86 backend deliberately maps
IRQ controller operations to a BSS shadow, including on bare-metal, not actual
hardware MMIO; the shadow test does not establish hardware IRQ support. No
physical board or native Windows runtime was available in this environment.

## Full Linux test run

After the UART fix and new Rust regression tests, the sequential command
`cargo test --offline --no-fail-fast -- --test-threads=1` completed with
**1,720 passed and 9 failed** (including four passing doc tests). The nine failures
match the previously reproduced baseline set:

* `compiler_tests`: `test_all_seven_showcase_examples_compile_and_run_cleanly`,
  `test_io_poll_cross_compiles_to_windows_with_waitformultipleobjects`,
  `test_sched_and_channels_cross_compile_to_windows`, `test_std_io_expanded_module`,
  `test_v05_showcase_rejects_unimplemented_low_tiers_and_checks_native_parity`,
  `test_v05_zero_bloat_lazy_std_and_all_63_types`.
* `indirect_loan_tests::vector_copy_preserves_borrowed_payloads`.
* `project_driver_runtime_tests::native::allocator_failures_release_every_partial_owner_before_any_publication`.
* `recoverable_allocator_tests::native::actual_mmap_refusal_is_recoverable_and_empty_status_traps_before_mapping`.

The 1,720 count includes the four doc tests; these failures are not claimed to
be fixed by the optimizer work.
