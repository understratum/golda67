# Полная пофайловая ведомость rewrite

Дата: 2026-11-28. Все записи имеют статус **PLANNED**, не «реализовано».

Основной план: [GOLDA_FULL_REWRITE_PLAN.md](GOLDA_FULL_REWRITE_PLAN.md).
Hashes, physical line counts и machine-readable acceptance criteria:
[GOLDA_REWRITE_MANIFEST.json](GOLDA_REWRITE_MANIFEST.json).

Пути с `*` — семейство целевых Golda modules, а не разрешение пропустить исходный файл.
Phase range означает перенос частей/тестов по мере готовности; tests не ждут R10.
Runtime и oracles проверяются независимо от compiler transfer/encoding algorithms.

## Compiler: все 74 Rust modules

| Исходник | Этап | Golda destination / replacement |
|---|---|---|
| `src/adt_generics.rs` | R5 | `compiler/semantic/adt_generics.gld` |
| `src/ast.rs` | R3 | `compiler/ir/types.gld`; `compiler/ir/nodes.gld`; `compiler/ir/statements.gld`; `compiler/ir/program.gld`; `schemas/ir_nodes.gld` |
| `src/checked_arena.rs` | R2 | `compiler/core/checked_arena.gld` |
| `src/codegen_aarch64.rs` | R9 | `compiler/backend/aarch64/emit.gld` |
| `src/codegen_riscv64.rs` | R9 | `compiler/backend/riscv64/emit.gld` |
| `src/codegen_x86_64.rs` | R7 | `compiler/backend/x86_64/emit.gld` |
| `src/comptime_binary.rs` | R5 | `compiler/comptime/binary_codec.gld` |
| `src/comptime_mega.rs` | R5 | `compiler/comptime/intrinsics.gld` |
| `src/cost_model.rs` | R8 | `compiler/opt/cost_model.gld` |
| `src/cpu.rs` | R1 | `compiler/driver/cpu.gld` |
| `src/dependent.rs` | R5 | `compiler/semantic/dependent_kernel.gld` |
| `src/diag.rs` | R4 | `compiler/syntax/diagnostics.gld` |
| `src/egraph.rs` | R8 | `compiler/opt/egraph.gld` |
| `src/elf64.rs` | R7 | `compiler/format/elf64.gld` |
| `src/fp_policy.rs` | R7 | `runtime/fp_policy.gld` |
| `src/frontend.rs` | R4–R6 | `compiler/syntax/declarations.gld`; `compiler/syntax/expressions.gld`; `compiler/syntax/statements.gld`; `compiler/semantic/scopes.gld`; `compiler/semantic/check.gld`; `compiler/semantic/lowering.gld` |
| `src/frontend_dependent.rs` | R5 | `compiler/comptime/dependent_declarations.gld` |
| `src/frontend_v10.rs` | R5 | `compiler/comptime/user_comptime.gld` |
| `src/frontend_v10_intrinsics.rs` | R5 | `compiler/comptime/intrinsic_lowering.gld` |
| `src/futamura.rs` | R8 | `compiler/opt/futamura.gld` |
| `src/host_runtime_x86.rs` | R1–R7 | `runtime/host/linux_native.gld`; `compiler/backend/x86_64/host_primitives.gld` |
| `src/hw_safety.rs` | R6 | `compiler/verify/hw_safety.gld` |
| `src/intrinsic_contracts.rs` | R5–R6 | `schemas/intrinsics.gld`; `compiler/verify/intrinsics.gld`; `compiler/comptime/intrinsic_catalog.gld` |
| `src/lexer.rs` | R4 | `compiler/syntax/lexer.gld` |
| `src/lib.rs` | R1 | `compiler/driver/pipeline.gld`; `compiler/driver/api_protocol.gld` |
| `src/lir_x86_64.rs` | R3 | `compiler/ir/lir_x86_64.gld` |
| `src/ll1.rs` | R4 | `compiler/syntax/grammar.gld` |
| `src/loop_nest.rs` | R8 | `compiler/opt/loop_nest.gld` |
| `src/main.rs` | R1 | `compiler/main.gld`; `compiler/driver/cli.gld` |
| `src/memory_oracle.rs` | R10 | `oracles/concrete_memory.gld` |
| `src/multiversion.rs` | R8 | `compiler/opt/multiversion.gld` |
| `src/oracle_capsule.rs` | R10 | `oracles/capsule.gld` |
| `src/oracle_vm.rs` | R10 | `oracles/scalar_vm.gld` |
| `src/pe64.rs` | R7 | `compiler/format/pe64.gld` |
| `src/pgo_branch.rs` | R8 | `compiler/opt/pgo_branch.gld` |
| `src/reference_eval.rs` | R10 | `oracles/scalar_tree.gld` |
| `src/regalloc.rs` | R8 | `compiler/opt/regalloc.gld` |
| `src/scev.rs` | R8 | `compiler/opt/scev.gld` |
| `src/sir_byte_masks.rs` | R6 | `compiler/verify/byte_masks.gld` |
| `src/sir_descriptors.rs` | R6 | `compiler/verify/descriptors.gld` |
| `src/sir_effects.rs` | R6 | `compiler/verify/effects.gld` |
| `src/sir_init.rs` | R6 | `compiler/verify/init.gld` |
| `src/sir_layout.rs` | R6 | `compiler/verify/layout.gld` |
| `src/sir_lifetime.rs` | R6 | `compiler/verify/lifetime.gld` |
| `src/sir_loan_memory.rs` | R6 | `compiler/verify/loan_memory.gld` |
| `src/sir_memory_contracts.rs` | R6 | `compiler/verify/memory_contracts.gld` |
| `src/sir_param_contracts.rs` | R6 | `compiler/verify/param_contracts.gld` |
| `src/sir_physical_abi.rs` | R6 | `compiler/verify/physical_abi.gld` |
| `src/sir_ranges.rs` | R6 | `compiler/verify/ranges.gld` |
| `src/sir_regions.rs` | R6 | `compiler/verify/regions.gld` |
| `src/sir_simd.rs` | R6 | `compiler/verify/simd.gld` |
| `src/sir_types.rs` | R6 | `compiler/verify/types.gld` |
| `src/sir_verify.rs` | R6 | `compiler/verify/verify.gld` |
| `src/soft_fma_x86.rs` | R7 | `runtime/soft_fma.gld`; `compiler/backend/x86_64/soft_fma_image.gld`; `selfhost/tools/generate_runtime.gld` |
| `src/span.rs` | R4 | `compiler/syntax/span.gld` |
| `src/sroa_escape.rs` | R8 | `compiler/opt/sroa_escape.gld` |
| `src/ssa_opt.rs` | R8 | `compiler/opt/ssa_opt.gld` |
| `src/std_catalog.rs` | R5 | `stdlib/catalog.gld`; `stdlib/modules/*.gld`; `schemas/stdlib_catalog.gld` |
| `src/stdlib.rs` | R5 | `stdlib/intrinsic_semantics.gld` |
| `src/stoke.rs` | R8 | `compiler/opt/stoke.gld` |
| `src/supercompile.rs` | R8 | `compiler/opt/supercompile.gld` |
| `src/superopt.rs` | R8 | `compiler/opt/superopt.gld` |
| `src/tiers.rs` | R8 | `compiler/opt/tiers.gld` |
| `src/traits.rs` | R5 | `compiler/semantic/traits.gld` |
| `src/trust.rs` | R10 | `oracles/translation_and_properties.gld` |
| `src/vectorizer.rs` | R8 | `compiler/opt/vectorizer.gld` |
| `src/verified.rs` | R3 | `compiler/ir/verified_revision.gld` |
| `src/whole_prog.rs` | R8 | `compiler/opt/whole_prog.gld` |
| `src/windows_context_x86.rs` | R1–R7 | `runtime/host/windows_context.gld`; `compiler/backend/x86_64/windows_context.gld` |
| `src/windows_directory_x86.rs` | R1–R7 | `runtime/host/windows_directory.gld`; `compiler/backend/x86_64/windows_directory.gld` |
| `src/windows_file_x86.rs` | R1–R7 | `runtime/host/windows_file.gld`; `compiler/backend/x86_64/windows_file.gld` |
| `src/windows_memory_x86.rs` | R1–R7 | `runtime/host/windows_native.gld`; `compiler/backend/x86_64/windows_memory.gld` |
| `src/windows_metadata_x86.rs` | R1–R7 | `runtime/host/windows_metadata.gld`; `compiler/backend/x86_64/windows_metadata.gld` |
| `src/windows_path_x86.rs` | R1–R7 | `runtime/host/windows_path.gld`; `compiler/backend/x86_64/windows_path.gld` |

## Tests: все 50 Rust suites

| Исходник | Этап | Golda destination / replacement |
|---|---|---|
| `tests/aggregate_effect_order_tests.rs` | R3–R10 | `selfhost/tests/aggregate_effect_order_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/allocator_runtime_tests.rs` | R1–R10 | `selfhost/tests/allocator_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/artifact_runtime_tests.rs` | R1–R10 | `selfhost/tests/artifact_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/clock_runtime_tests.rs` | R1–R10 | `selfhost/tests/clock_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/compiler_tests.rs` | R4–R10 | `selfhost/tests/compiler_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/declaration_runtime_tests.rs` | R1–R10 | `selfhost/tests/declaration_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/dependent_type_tests.rs` | R4–R10 | `selfhost/tests/dependent_type_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/descriptor_byte_tests.rs` | R3–R10 | `selfhost/tests/descriptor_byte_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/directory_runtime_tests.rs` | R1–R10 | `selfhost/tests/directory_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/environment_runtime_tests.rs` | R1–R10 | `selfhost/tests/environment_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/fp_boundary_tests.rs` | R3–R10 | `selfhost/tests/fp_boundary_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/fp_contract_tests.rs` | R3–R10 | `selfhost/tests/fp_contract_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/fp_oracle_tests.rs` | R2–R10 | `selfhost/tests/fp_oracle_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/host_bulk_tests.rs` | R1–R10 | `selfhost/tests/host_bulk_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/host_runtime_tests.rs` | R1–R10 | `selfhost/tests/host_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/indirect_byte_mask_tests.rs` | R3–R10 | `selfhost/tests/indirect_byte_mask_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/indirect_loan_tests.rs` | R3–R10 | `selfhost/tests/indirect_loan_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/interprocedural_byte_contract_tests.rs` | R3–R10 | `selfhost/tests/interprocedural_byte_contract_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/interprocedural_owner_field_tests.rs` | R3–R10 | `selfhost/tests/interprocedural_owner_field_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/lifetime_tests.rs` | R3–R10 | `selfhost/tests/lifetime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/memory_effect_tests.rs` | R3–R10 | `selfhost/tests/memory_effect_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/memory_oracle_tests.rs` | R2–R10 | `selfhost/tests/memory_oracle_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/metadata_runtime_tests.rs` | R1–R10 | `selfhost/tests/metadata_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/oracle_vm_tests.rs` | R2–R10 | `selfhost/tests/oracle_vm_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/p4_verify_tests.rs` | R3–R10 | `selfhost/tests/p4_verify_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/packed_init_tests.rs` | R3–R10 | `selfhost/tests/packed_init_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/physical_abi_contract_tests.rs` | R3–R10 | `selfhost/tests/physical_abi_contract_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/process_runtime_tests.rs` | R1–R10 | `selfhost/tests/process_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/project_diagnostic_runtime_tests.rs` | R1–R10 | `selfhost/tests/project_diagnostic_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/project_driver_runtime_tests.rs` | R1–R10 | `selfhost/tests/project_driver_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/project_heap_runtime_tests.rs` | R1–R10 | `selfhost/tests/project_heap_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/project_loader_runtime_tests.rs` | R1–R10 | `selfhost/tests/project_loader_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/project_source_map_tests.rs` | R1–R10 | `selfhost/tests/project_source_map_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/publication_runtime_tests.rs` | R1–R10 | `selfhost/tests/publication_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/random_io_runtime_tests.rs` | R1–R10 | `selfhost/tests/random_io_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/range_contract_tests.rs` | R3–R10 | `selfhost/tests/range_contract_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/recoverable_allocator_tests.rs` | R1–R10 | `selfhost/tests/recoverable_allocator_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/revision_tests.rs` | R3–R10 | `selfhost/tests/revision_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/safety_tests.rs` | R3–R10 | `selfhost/tests/safety_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/shared_reference_tests.rs` | R3–R10 | `selfhost/tests/shared_reference_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/simd_contract_tests.rs` | R3–R10 | `selfhost/tests/simd_contract_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/source_io_runtime_tests.rs` | R1–R10 | `selfhost/tests/source_io_runtime_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/storage_contract_tests.rs` | R3–R10 | `selfhost/tests/storage_contract_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/typed_sret_contract_tests.rs` | R3–R10 | `selfhost/tests/typed_sret_contract_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/windows_context_tests.rs` | R1–R10 | `selfhost/tests/windows_context_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/windows_directory_tests.rs` | R1–R10 | `selfhost/tests/windows_directory_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/windows_file_tests.rs` | R1–R10 | `selfhost/tests/windows_file_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/windows_memory_tests.rs` | R1–R10 | `selfhost/tests/windows_memory_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/windows_metadata_tests.rs` | R1–R10 | `selfhost/tests/windows_metadata_tests.gld`; `selfhost/tools/test_driver.gld` |
| `tests/windows_path_tests.rs` | R1–R10 | `selfhost/tests/windows_path_tests.gld`; `selfhost/tools/test_driver.gld` |

## Rust benchmark examples

| Исходник | Этап | Golda destination / replacement |
|---|---|---|
| `examples/lifetime_bench.rs` | R10 | `selfhost/benchmarks/lifetime_bench.gld` |
| `examples/oracle_bench.rs` | R10 | `selfhost/benchmarks/oracle_bench.gld` |
| `examples/safety_bench.rs` | R10 | `selfhost/benchmarks/safety_bench.gld` |
| `examples/safety_pipeline_bench.rs` | R10 | `selfhost/benchmarks/safety_pipeline_bench.gld` |

## Runtime, tooling и build retirement

| Исходник | Этап | Golda destination / replacement |
|---|---|---|
| `runtime/host/windows_directory_x86.s` | R1–R7 | `compiler/backend/x86_64/windows_directory.gld` |
| `tests/support/windows_directory_emulate.py` | R1–R10 | `selfhost/tests/windows_directory_abi.gld` |
| `runtime/host/windows_path_x86.s` | R1–R7 | `compiler/backend/x86_64/windows_path.gld` |
| `tests/support/windows_path_emulate.py` | R1–R10 | `selfhost/tests/windows_path_abi.gld` |
| `runtime/host/windows_metadata_x86.s` | R1–R7 | `compiler/backend/x86_64/windows_metadata.gld` |
| `tests/support/windows_metadata_emulate.py` | R1–R10 | `selfhost/tests/windows_metadata_abi.gld` |
| `runtime/host/windows_context_x86.s` | R1–R7 | `compiler/backend/x86_64/windows_context.gld` |
| `tests/support/windows_context_emulate.py` | R1–R10 | `selfhost/tests/windows_context_abi.gld` |
| `runtime/host/windows_file_x86.s` | R1–R7 | `compiler/backend/x86_64/windows_file.gld` |
| `tests/support/windows_pe.rs` | R1–R10 | `selfhost/tests/windows_pe.gld` |
| `tests/support/windows_file_emulate.py` | R1–R10 | `selfhost/tests/windows_file_abi.gld` |
| `tests/support/windows_memory_emulate.py` | R1–R10 | `selfhost/tests/windows_memory_abi.gld`; `selfhost/tools/test_driver.gld` |
| `.github/workflows/windows-memory.yml` | R10 | `selfhost/tools/windows_native_gate.gld` |
| `tests/support/linux_syscall_fault.py` | R1–R10 | `selfhost/tests/allocator_faults.gld`; `selfhost/tools/test_driver.gld` |
| `runtime/soft_fma.c` | R7 | `runtime/soft_fma.gld` |
| `runtime/check_soft_fma.c` | R7–R10 | `selfhost/tests/soft_fma_reference.gld` |
| `runtime/generate_soft_fma.py` | R7 | `selfhost/tools/generate_runtime.gld` |
| `benchmarks/c_baseline.c` | R10 | `selfhost/benchmarks/baseline_kernels.gld` |
| `benchmarks/safety_pipeline_report.py` | R10 | `selfhost/tools/safety_pipeline_report.gld` |
| `benchmarks/test_verifier_ab.py` | R10 | `selfhost/tests/verifier_ab_tests.gld` |
| `benchmarks/verifier_ab.py` | R10 | `selfhost/tools/verifier_ab.gld` |
| `benchmarks/run_benchmarks.sh` | R10 | `selfhost/tools/bench_driver.gld` |
| `benchmarks/run_v07_futamura_vs_c_cpp_rust.sh` | R10 | `selfhost/tools/futamura_bench.gld` |
| `benchmarks/run_v07_windows.ps1` | R10 | `selfhost/tools/futamura_bench.gld`; `runtime/host/windows.gld` |
| `Cargo.toml` | R11 | `selfhost/project.json`; `selfhost/tools/build.gld` |
| `Cargo.lock` | R11 | `selfhost/project.json`; `bootstrap/seed_manifest.json` |
| `.cargo/config.toml` | R11 | `selfhost/tools/test_driver.gld`; `selfhost/project.json` |
| `benchmarks/asm_01_series.s` | R10 | `selfhost/benchmarks/asm_01_series.gld` |
| `benchmarks/asm_02_popcnt.s` | R10 | `selfhost/benchmarks/asm_02_popcnt.gld` |
| `benchmarks/asm_03_div_branch.s` | R10 | `selfhost/benchmarks/asm_03_div_branch.gld` |
| `benchmarks/asm_04_array_sum.s` | R10 | `selfhost/benchmarks/asm_04_array_sum.gld` |
| `selfhost/tools/generate_windows_context.py` | R10–R11 | `selfhost/tools/generate_windows_context.gld` |
| `selfhost/tools/generate_windows_directory.py` | R10–R11 | `selfhost/tools/generate_windows_directory.gld` |
| `selfhost/tools/generate_windows_file.py` | R10–R11 | `selfhost/tools/generate_windows_file.gld` |
| `selfhost/tools/generate_windows_metadata.py` | R10–R11 | `selfhost/tools/generate_windows_metadata.gld` |
| `selfhost/tools/generate_windows_path.py` | R10–R11 | `selfhost/tools/generate_windows_path.gld` |
| `selfhost/tools/r0_baseline.py` | R10–R11 | `selfhost/tools/r0_baseline.gld` |
| `selfhost/tools/r0_verify.py` | R10–R11 | `selfhost/tools/r0_verify.gld` |
| `selfhost/tools/rewrite_inventory.py` | R10–R11 | `selfhost/tools/rewrite_inventory.gld` |
| `selfhost/tools/test_r0_tools.py` | R10–R11 | `selfhost/tools/test_r0_tools.gld` |
| `selfhost/tools/test_windows_context_gate.py` | R10–R11 | `selfhost/tools/test_windows_context_gate.gld` |
| `selfhost/tools/test_windows_directory_gate.py` | R10–R11 | `selfhost/tools/test_windows_directory_gate.gld` |
| `selfhost/tools/test_windows_file_gate.py` | R10–R11 | `selfhost/tools/test_windows_file_gate.gld` |
| `selfhost/tools/test_windows_memory_gate.py` | R10–R11 | `selfhost/tools/test_windows_memory_gate.gld` |
| `selfhost/tools/test_windows_metadata_gate.py` | R10–R11 | `selfhost/tools/test_windows_metadata_gate.gld` |
| `selfhost/tools/test_windows_path_gate.py` | R10–R11 | `selfhost/tools/test_windows_path_gate.gld` |
| `selfhost/tools/windows_context_native_gate.py` | R10–R11 | `selfhost/tools/windows_context_native_gate.gld` |
| `selfhost/tools/windows_directory_native_gate.py` | R10–R11 | `selfhost/tools/windows_directory_native_gate.gld` |
| `selfhost/tools/windows_file_native_gate.py` | R10–R11 | `selfhost/tools/windows_file_native_gate.gld` |
| `selfhost/tools/windows_memory_native_gate.py` | R10–R11 | `selfhost/tools/windows_memory_native_gate.gld` |
| `selfhost/tools/windows_metadata_native_gate.py` | R10–R11 | `selfhost/tools/windows_metadata_native_gate.gld` |
| `selfhost/tools/windows_path_native_gate.py` | R10–R11 | `selfhost/tools/windows_path_native_gate.gld` |

## Дополнительные обязательства

- Существующие `.gld` examples и benchmark kernels сохраняются, а не переписываются ради счётчика файлов.
- Новые host/runtime/language primitives, временно добавленные в Rust B0, сразу получают отдельные ledger rows и Golda destinations.
- Rust test helpers, inline fixtures, cfg-specific branches и embedded Rust/C source внутри scripts входят в перенос поведения, даже если не имеют отдельного файла.
- Generated Rust FMA bytes не становятся opaque вечным blob: переносятся algorithm, generator, relocation checks и provenance.
- Cargo files удаляются только после R11; JSON/spec/LICENSE остаются декларативными данными.
- Python/sh/PowerShell/C/asm обязательная логика заменяется Golda; optional внешние comparisons не включают bundled host-language implementation.
- На последнем gate сканируются также новые файлы, встроенные source strings, subprocess invocations и скрытые binary helpers.

Всего начальных записей: **180**. Это coverage ledger, не процент готовности.
