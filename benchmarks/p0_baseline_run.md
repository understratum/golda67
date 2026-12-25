# P9 baseline snapshot

## Окружение

Команда: `cargo --version; rustc --version` (первый запуск; команды не были найдены).

```text
/bin/bash: line 1: cargo: command not found
/bin/bash: line 1: rustc: command not found
```

После установки `rustc-bin` команда `cargo --version; rustc --version` выдала дословно:

```text
cargo 1.101.0 (6b5fa4792 2026-12-16)
rustc 1.101.0 (4fe83d837 2026-12-22)
```

## Дерево

Команды: `git branch --show-current; git status --short`. Полный вывод:

```text
arena/cfe3839c-golda67
?? benchmarks/p0_baseline_run.md
```

## Сборка

Команда: `cargo build --release`. Exit code: `101`. Полный вывод:

```text
   Compiling golda v1.0.0 (/home/user/golda67)
error: the self-contained linker was requested, but it wasn't found in the target's sysroot, or in rustc's sysroot

error: could not compile `golda` (bin "golda") due to 1 previous error
```

При ошибке self-contained линкера выполнена указанная fallback-команда:

`RUSTFLAGS="-C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd" cargo build --release`

Exit code: `0`. Полный вывод:

```text
   Compiling golda v1.0.0 (/home/user/golda67)
    Finished `release` profile [optimized] target(s) in 1m 33s
```

## Тесты

Команда: `cargo test --release --lib`. Exit code: `101`. Полный вывод:

```text
   Compiling golda v1.0.0 (/home/user/golda67)
error: the self-contained linker was requested, but it wasn't found in the target's sysroot, or in rustc's sysroot

error: could not compile `golda` (lib test) due to 1 previous error
```

Fallback с теми же linker-флагами:

`RUSTFLAGS="-C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd" cargo test --release --lib`

Exit code: `0`. Полный вывод, включая результат `passed/failed`:

```text
   Compiling golda v1.0.0 (/home/user/golda67)
    Finished `release` profile [optimized] target(s) in 1m 37s
     Running unittests src/lib.rs (target/release/build/golda/f10b900074bb6f26/out/golda-f10b900074bb6f26)

running 116 tests
test checked_arena::tests::arena_id_exhaustion_never_wraps ... ok
test checked_arena::tests::generation_exhaustion_retires_slot ... ok
test checked_arena::tests::concurrent_arena_ids_are_unique ... ok
test codegen_x86_64::function_size_tests::single_function_size_matches_full_program_emission ... ok
test codegen_x86_64::scoped_word_lowering_tests::internal_word_calls_marshal_and_execute_but_public_emission_rejects_forgery ... ok
test codegen_x86_64::scoped_word_lowering_tests::scoped_fixture_retries_transient_text_busy_and_replaces_live_image ... ok
test dependent::identity_tests::concurrent_identity_allocation_is_unique ... ok
test dependent::identity_tests::overflow_does_not_wrap_or_publish_an_identity ... ok
test egraph::bounded_extraction_tests::cyclic_selected_node_is_rejected ... ok
test frontend::ctfe_safety_regressions::invalid_ctfe_is_not_zero_and_short_circuit_is_lazy ... ok
test frontend::ctfe_safety_regressions::invalid_ctfe_writes_and_tail_calls_are_errors ... ok
test frontend::lazy_statement_template_recursion_tests::cycles_depth_and_shared_budget_use_eager_fallback ... ok
test frontend::lazy_statement_template_recursion_tests::synthetic_locals_do_not_resolve_to_imported_constants ... ok
test frontend::lazy_type_query_template_preflight_tests::graph_cycles_depth_budget_and_unsupported_queries_fall_back ... ok
test frontend::lazy_type_query_template_preflight_tests::leaf_template_preflight_rejects_user_intrinsics_and_limits_input ... ok
test host_runtime_x86::scoped_wait_tests::checked_owner_preserves_owner_on_injected_unmap_failure ... ok
test host_runtime_x86::scoped_wait_tests::clone_time_pidfd_preserves_child_identity_and_never_accepts_echild ... ok
test host_runtime_x86::scoped_wait_tests::exact_wait_preserves_other_children_and_retries_signal ... ok
test host_runtime_x86::scoped_wait_tests::exact_wait_rejects_substituted_pid_without_status_write ... ok
test codegen_x86_64::scoped_word_lowering_tests::private_structured_run_relocates_worker_and_joins_before_return ... ok
test host_runtime_x86::scoped_wait_tests::futex_wait_and_wake_use_shared_operations_and_do_not_retry_eintr ... ok
test host_runtime_x86::scoped_wait_tests::fixed_worker_start_registers_children_and_propagates_failure ... ok
test host_runtime_x86::scoped_wait_tests::internal_scope_helpers_are_not_source_intrinsics ... ok
test host_runtime_x86::scoped_wait_tests::joined_owner_is_released_only_after_successful_exact_joins ... ok
test host_runtime_x86::scoped_wait_tests::injected_join_failure_retains_pid_and_owner_for_retry ... ok
test host_runtime_x86::scoped_wait_tests::pidfd_faults_do_not_turn_unwritten_or_stale_status_into_join ... ok
test host_runtime_x86::scoped_wait_tests::pidfd_complete_scope_joins_closes_and_fail_stops_on_unknown_lifecycle ... ok
test host_runtime_x86::scoped_wait_tests::registered_fork_failure_leaves_no_phantom_child ... ok
test host_runtime_x86::scoped_wait_tests::registered_participants_share_wake_join_then_release ... ok
test host_runtime_x86::scoped_wait_tests::scoped_zero_address_mapping_requires_cleanup_or_fail_stop ... ok
test host_runtime_x86::scoped_wait_tests::shared_word_futex_helpers_work_across_processes ... ok
test host_runtime_x86::scoped_wait_tests::private_complete_scope_handles_lifecycle_and_fail_stops_on_uncertain_cleanup ... ok
test intrinsic_contracts::tests::all_intrinsics_reject_invalid_sir_arity_before_codegen ... ok
test intrinsic_contracts::tests::every_intrinsic_has_a_complete_operand_and_result_schema ... ok
test intrinsic_contracts::tests::every_unimplemented_runtime_variant_fails_the_x86_gate ... ok
test intrinsic_contracts::tests::scoped_futex_intrinsics_are_internal_typed_effectful_and_fail_closed ... ok
test intrinsic_contracts::tests::source_overloads_and_lowered_forms_are_distinct ... ok
test lazy_syntax::generic_syntax_tests::recognizes_explicit_generic_calls_without_resolving_them ... ok
test lazy_syntax::generic_syntax_tests::rejects_incomplete_explicit_generic_calls ... ok
test lazy_syntax::tests::recognizes_assignments_without_semantic_checks ... ok
test lazy_syntax::tests::recognizes_expressions_without_resolving_names ... ok
test lazy_syntax::tests::recognizes_nested_body_structure_without_semantics ... ok
test lazy_syntax::tests::rejects_incomplete_expression_syntax ... ok
test lazy_syntax::tests::rejects_invalid_body_structure ... ok
test lazy_syntax::tests::simple_statements_require_a_valid_terminator ... ok
test oracle_capsule::tests::oracle_disagreement_is_not_translation_evidence ... ok
test sir_byte_masks::tests::ambiguous_aliases_and_unknown_offsets_cannot_create_definite_bytes ... ok
test sir_byte_masks::tests::byte_mask_operations_match_independent_boolean_model ... ok
test sir_byte_masks::tests::selected_fact_replacement_matches_independent_object_bytes ... ok
test sir_descriptors::tests::overflowing_unknown_or_mismatched_extents_never_become_proof ... ok
test sir_descriptors::tests::proven_overlap_matches_independent_occupied_bytes ... ok
test sir_descriptors::tests::remapping_views_preserves_identity_generation_and_absolute_offset ... ok
test sir_descriptors::tests::repack_and_subslice_match_independent_byte_ranges ... ok
test sir_effects::tests::effect_classification_is_not_optimizer_purity ... ok
test sir_effects::tests::every_four_node_call_graph_matches_a_separate_closure ... ok
test sir_effects::tests::exhausted_effect_solver_is_not_readonly ... ok
test sir_effects::tests::host_external_buffer_writers_block_speculative_execution ... ok
test sir_effects::tests::missing_summary_and_exhausted_traversal_fail_closed ... ok
test sir_effects::tests::scoped_allocation_effects_propagate_through_callers ... ok
test sir_init::tests::compact_successors_preserve_order_and_mutable_label_resolution ... ok
test sir_init::tests::word_masks_match_independent_bit_by_bit_model ... ok
test sir_layout::scoped_futex_preflight_tests::reserved_scope_owner_and_participant_are_fail_closed_in_all_metadata ... ok
test sir_loan_memory::tests::differing_backing_shapes_forget_exact_lanes_symmetrically ... ok
test sir_loan_memory::tests::field_payload_transfers_match_an_independent_boolean_machine ... ok
test sir_loan_memory::tests::freeing_a_may_alias_preserves_other_possible_live_allocations ... ok
test sir_loan_memory::tests::nominal_backing_joins_do_not_depend_on_predecessor_order ... ok
test sir_loan_memory::tests::payload_joins_are_may_unions_and_retirement_is_sticky ... ok
test sir_memory_contracts::tests::adjacent_partition_proof_checks_shape_and_clamping ... ok
test sir_memory_contracts::tests::completion_cache_never_resurrects_an_earlier_generation ... ok
test sir_memory_contracts::tests::exhausted_graph_and_replay_budgets_do_not_publish_a_contract ... ok
test sir_memory_contracts::tests::expression_branches_merge_nominal_backing_in_both_orders ... ok
test sir_memory_contracts::tests::generation_replay_distinguishes_two_owners_and_rejects_retired_alias ... ok
test sir_memory_contracts::tests::immutable_field_snapshots_do_not_revive_after_object_recycling ... ok
test sir_memory_contracts::tests::lost_descriptor_on_a_merge_is_not_pointer_evidence ... ok
test sir_memory_contracts::tests::nominal_capability_join_cannot_fabricate_a_global_pointer ... ok
test sir_memory_contracts::tests::numeric_context_generalization_does_not_erase_memory_or_provenance ... ok
test sir_memory_contracts::tests::recursive_output_projection_preserves_alias_relations ... ok
test sir_memory_contracts::tests::unsupported_allocation_rolls_back_partial_generation_effects ... ok
test sir_param_contracts::tests::environment_and_pending_work_limits_retain_fallback ... ok
test sir_param_contracts::tests::extraction_exhaustion_and_unknown_syntax_are_not_empty_certificates ... ok
test sir_param_contracts::tests::recursion_and_exponential_composition_do_not_fabricate_certificates ... ok
test sir_param_contracts::tests::store_limit_never_returns_a_truncated_plan ... ok
test sir_ranges::tests::independent_machine_samples_are_contained_in_every_binary_transfer ... ok
test sir_ranges::tests::interval_intersection_never_removes_a_common_concrete_value ... ok
test sir_scope_confinement::tests::capability_preflight_applies_confinement_before_fail_closed_rejection ... ok
test sir_scope_confinement::tests::complete_scope_candidate_has_bounded_whole_program_syntactic_containment_only ... ok
test sir_scope_confinement::tests::complete_scope_site_binds_confined_worker_without_exposing_owner ... ok
test sir_scope_confinement::tests::internal_operations_are_rejected_without_any_reserved_type_metadata ... ok
test sir_scope_confinement::tests::optimizer_scan_rejects_nested_reserved_metadata_without_a_valid_program ... ok
test sir_scope_confinement::tests::optimizer_scan_rejects_reserved_operations_without_capability_metadata ... ok
test sir_scope_confinement::tests::ordinary_calls_cannot_enter_a_scoped_worker ... ok
test sir_scope_confinement::tests::rejects_parallel_and_async_nodes_and_work_exhaustion ... ok
test sir_scope_confinement::tests::rejects_untracked_scheduler_operations_even_in_other_unreachable_functions ... ok
test sir_scope_confinement::tests::run_site_preflight_uses_the_enclosing_function_even_in_unreachable_cfg ... ok
test sir_scope_confinement::tests::structured_run_candidate_binds_symbol_and_direct_nominal_owner_without_enabling_it ... ok
test sir_scope_confinement::tests::whole_program_preflight_charges_functions_and_all_parameters_globally ... ok
test sir_scope_confinement::tests::worker_loop_control_is_lexically_scoped_even_in_unreachable_code ... ok
test sir_scope_confinement::tests::worker_rejects_division_remainder_and_shifts_without_trusting_intervals ... ok
test sir_scope_confinement::tests::worker_requires_an_explicit_final_return_without_proving_progress ... ok
test sir_scope_confinement::tests::worker_scalar_reads_require_entry_initialization_not_may_writes ... ok
test sir_scope_confinement::tests::worker_subset_borrows_participant_only_for_atomic_operations ... ok
test sir_scope_confinement::tests::worker_subset_rejects_escape_forgery_calls_and_exhaustion ... ok
test sir_types::scoped_status_tests::participant_is_nominally_distinct_from_owner_and_integers ... ok
test sir_types::scoped_status_tests::status_requires_mutable_unrefined_int_storage ... ok
test ssa_opt::value_key_tests::commutative_keys_match_recursively_but_ordered_operations_do_not ... ok
test ssa_opt::value_key_tests::gvn_does_not_move_or_eliminate_effectful_operands ... ok
test ssa_opt::value_key_tests::gvn_reuses_commuted_expression_but_not_after_scalar_redefinition ... ok
test ssa_opt::value_key_tests::structural_order_is_total_and_consistent_with_equality_and_hashing ... ok
test ssa_opt::value_key_tests::versions_and_memory_objects_are_distinct_even_when_nested_in_commutative_keys ... ok
test tiers::cache_regressions::collisions_never_substitute_another_input ... ok
test tiers::cache_regressions::layouts_and_cpu_bits_are_exact_dependencies ... ok
test tiers::cache_regressions::scoped_functions_bypass_cache_and_function_optimization_at_every_tier ... ok
test tiers::cache_regressions::separate_scoped_optimizer_fence_rejects_before_any_mutation ... ok
test whole_prog::scoped_worker_guard_tests::programs_without_reserved_scope_metadata_still_run_whole_program_optimization ... ok
test whole_prog::scoped_worker_guard_tests::reserved_scope_metadata_blocks_whole_program_pruning_and_icf ... ok
test host_runtime_x86::scoped_wait_tests::wait_all_tracks_only_successful_exact_joins ... ok

test result: ok. 116 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.99s

```

## Бенч

Команда: `cargo run --release --quiet --example safety_pipeline_bench`. Exit code: `101`. Полный вывод:

```text
error: the self-contained linker was requested, but it wasn't found in the target's sysroot, or in rustc's sysroot

error: could not compile `golda` (example "safety_pipeline_bench") due to 1 previous error
```

Fallback с теми же linker-флагами:

`RUSTFLAGS="-C linker=cc -C link-self-contained=no -C link-arg=-fuse-ld=bfd" cargo run --release --quiet --example safety_pipeline_bench`

Exit code: `0`. Полный вывод без сокращений:

```text
revision,case,tier,state,round,iteration,pipeline_ns,process_peak_rss_kib,code_bytes,worker_wall_ns
candidate,tiny,O0,cold,0,0,228008,4212,832,2022876
candidate,tiny,O0,warm,0,0,30293,4252,832,2346049
candidate,tiny,O0,warm,0,1,31514,4252,832,2346049
candidate,tiny,O0,warm,0,2,34144,4252,832,2346049
candidate,tiny,O0,warm,0,3,28116,4252,832,2346049
candidate,tiny,O0,warm,0,4,30984,4252,832,2346049
candidate,tiny,O0,warm,0,5,28277,4252,832,2346049
candidate,tiny,O0,warm,0,6,31408,4252,832,2346049
candidate,tiny,O0,warm,0,7,28033,4252,832,2346049
candidate,tiny,O0,warm,0,8,27844,4252,832,2346049
candidate,tiny,O0,warm,0,9,29180,4252,832,2346049
candidate,tiny,O2,cold,0,0,223543,4240,832,1810272
candidate,tiny,O2,warm,0,0,43190,4268,832,2717694
candidate,tiny,O2,warm,0,1,42946,4268,832,2717694
candidate,tiny,O2,warm,0,2,41947,4268,832,2717694
candidate,tiny,O2,warm,0,3,43036,4268,832,2717694
candidate,tiny,O2,warm,0,4,42885,4268,832,2717694
candidate,tiny,O2,warm,0,5,54487,4268,832,2717694
candidate,tiny,O2,warm,0,6,43454,4268,832,2717694
candidate,tiny,O2,warm,0,7,130672,4268,832,2717694
candidate,tiny,O2,warm,0,8,44759,4268,832,2717694
candidate,tiny,O2,warm,0,9,64074,4268,832,2717694
candidate,linear128,O0,cold,0,0,2357047,6984,4256,4085327
candidate,linear128,O0,warm,0,0,2061956,7240,4256,25569621
candidate,linear128,O0,warm,0,1,2114619,7296,4256,25569621
candidate,linear128,O0,warm,0,2,2125354,7320,4256,25569621
candidate,linear128,O0,warm,0,3,2005762,7336,4256,25569621
candidate,linear128,O0,warm,0,4,2293322,7348,4256,25569621
candidate,linear128,O0,warm,0,5,2225289,7348,4256,25569621
candidate,linear128,O0,warm,0,6,2163865,7368,4256,25569621
candidate,linear128,O0,warm,0,7,2097834,7380,4256,25569621
candidate,linear128,O0,warm,0,8,1905058,7392,4256,25569621
candidate,linear128,O0,warm,0,9,1913787,7392,4256,25569621
candidate,linear128,O2,cold,0,0,7522356,7020,1376,9375055
candidate,linear128,O2,warm,0,0,6554150,8176,1376,69864537
candidate,linear128,O2,warm,0,1,5978736,8200,1376,69864537
candidate,linear128,O2,warm,0,2,5923071,8236,1376,69864537
candidate,linear128,O2,warm,0,3,5835041,8240,1376,69864537
candidate,linear128,O2,warm,0,4,5675400,8252,1376,69864537
candidate,linear128,O2,warm,0,5,5732191,8260,1376,69864537
candidate,linear128,O2,warm,0,6,5694561,8264,1376,69864537
candidate,linear128,O2,warm,0,7,5858740,8284,1376,69864537
candidate,linear128,O2,warm,0,8,5712803,8296,1376,69864537
candidate,linear128,O2,warm,0,9,6024737,8304,1376,69864537
candidate,calls32,O0,cold,0,0,1111455,5924,2880,2925847
candidate,calls32,O0,warm,0,0,765217,5688,2880,12027192
candidate,calls32,O0,warm,0,1,968233,5688,2880,12027192
candidate,calls32,O0,warm,0,2,917527,5688,2880,12027192
candidate,calls32,O0,warm,0,3,809603,5688,2880,12027192
candidate,calls32,O0,warm,0,4,891107,5688,2880,12027192
candidate,calls32,O0,warm,0,5,985145,5688,2880,12027192
candidate,calls32,O0,warm,0,6,812476,5688,2880,12027192
candidate,calls32,O0,warm,0,7,749857,5688,2880,12027192
candidate,calls32,O0,warm,0,8,761113,5688,2880,12027192
candidate,calls32,O0,warm,0,9,1128332,6320,2880,12027192
candidate,calls32,O2,cold,0,0,2133502,6400,1088,3996512
candidate,calls32,O2,warm,0,0,1073758,6400,1088,15414880
candidate,calls32,O2,warm,0,1,1272102,6400,1088,15414880
candidate,calls32,O2,warm,0,2,1108497,6900,1088,15414880
candidate,calls32,O2,warm,0,3,1443439,6900,1088,15414880
candidate,calls32,O2,warm,0,4,1165312,6900,1088,15414880
candidate,calls32,O2,warm,0,5,1135231,6900,1088,15414880
candidate,calls32,O2,warm,0,6,1307526,6900,1088,15414880
candidate,calls32,O2,warm,0,7,1148591,6900,1088,15414880
candidate,calls32,O2,warm,0,8,1220666,6900,1088,15414880
candidate,calls32,O2,warm,0,9,1079383,6900,1088,15414880
candidate,tiny,O0,cold,1,0,152560,4204,832,1767108
candidate,tiny,O0,warm,1,0,28807,4200,832,2155612
candidate,tiny,O0,warm,1,1,29307,4200,832,2155612
candidate,tiny,O0,warm,1,2,36177,4200,832,2155612
candidate,tiny,O0,warm,1,3,27471,4200,832,2155612
candidate,tiny,O0,warm,1,4,29532,4200,832,2155612
candidate,tiny,O0,warm,1,5,27803,4200,832,2155612
candidate,tiny,O0,warm,1,6,30278,4200,832,2155612
candidate,tiny,O0,warm,1,7,27423,4200,832,2155612
candidate,tiny,O0,warm,1,8,26889,4200,832,2155612
candidate,tiny,O0,warm,1,9,28607,4200,832,2155612
candidate,tiny,O2,cold,1,0,188085,4240,832,1705010
candidate,tiny,O2,warm,1,0,38410,4256,832,2263757
candidate,tiny,O2,warm,1,1,39116,4256,832,2263757
candidate,tiny,O2,warm,1,2,41641,4256,832,2263757
candidate,tiny,O2,warm,1,3,37992,4256,832,2263757
candidate,tiny,O2,warm,1,4,41297,4256,832,2263757
candidate,tiny,O2,warm,1,5,39493,4256,832,2263757
candidate,tiny,O2,warm,1,6,36589,4256,832,2263757
candidate,tiny,O2,warm,1,7,40761,4256,832,2263757
candidate,tiny,O2,warm,1,8,41082,4256,832,2263757
candidate,tiny,O2,warm,1,9,37236,4256,832,2263757
candidate,linear128,O0,cold,1,0,2210062,6768,4256,3770679
candidate,linear128,O0,warm,1,0,1847288,7332,4256,22821033
candidate,linear128,O0,warm,1,1,1840777,7420,4256,22821033
candidate,linear128,O0,warm,1,2,1886061,7432,4256,22821033
candidate,linear128,O0,warm,1,3,1838276,7448,4256,22821033
candidate,linear128,O0,warm,1,4,2358281,7464,4256,22821033
candidate,linear128,O0,warm,1,5,1680141,7476,4256,22821033
candidate,linear128,O0,warm,1,6,1750612,7496,4256,22821033
candidate,linear128,O0,warm,1,7,1673162,7500,4256,22821033
candidate,linear128,O0,warm,1,8,1947958,7512,4256,22821033
candidate,linear128,O0,warm,1,9,1695455,7516,4256,22821033
candidate,linear128,O2,cold,1,0,12002386,6884,1376,14484890
candidate,linear128,O2,warm,1,0,5872322,8228,1376,79649856
candidate,linear128,O2,warm,1,1,5812115,8256,1376,79649856
candidate,linear128,O2,warm,1,2,7937030,8260,1376,79649856
candidate,linear128,O2,warm,1,3,9211003,8288,1376,79649856
candidate,linear128,O2,warm,1,4,9460203,8300,1376,79649856
candidate,linear128,O2,warm,1,5,7257963,8312,1376,79649856
candidate,linear128,O2,warm,1,6,5921229,8324,1376,79649856
candidate,linear128,O2,warm,1,7,5777258,8324,1376,79649856
candidate,linear128,O2,warm,1,8,5816320,8332,1376,79649856
candidate,linear128,O2,warm,1,9,6338521,8344,1376,79649856
candidate,calls32,O0,cold,1,0,1039897,5888,2880,2858030
candidate,calls32,O0,warm,1,0,1357607,5892,2880,17647167
candidate,calls32,O0,warm,1,1,1246800,5892,2880,17647167
candidate,calls32,O0,warm,1,2,1314700,5892,2880,17647167
candidate,calls32,O0,warm,1,3,1339033,5892,2880,17647167
candidate,calls32,O0,warm,1,4,1316913,6460,2880,17647167
candidate,calls32,O0,warm,1,5,1280345,6460,2880,17647167
candidate,calls32,O0,warm,1,6,1312724,6460,2880,17647167
candidate,calls32,O0,warm,1,7,1260583,6460,2880,17647167
candidate,calls32,O0,warm,1,8,1270018,6460,2880,17647167
candidate,calls32,O0,warm,1,9,1340045,6460,2880,17647167
candidate,calls32,O2,cold,1,0,2432691,6332,1088,4667962
candidate,calls32,O2,warm,1,0,1818518,6364,1088,19976381
candidate,calls32,O2,warm,1,1,1830097,6364,1088,19976381
candidate,calls32,O2,warm,1,2,1744611,6924,1088,19976381
candidate,calls32,O2,warm,1,3,1830030,6924,1088,19976381
candidate,calls32,O2,warm,1,4,1718436,6924,1088,19976381
candidate,calls32,O2,warm,1,5,1811680,6924,1088,19976381
candidate,calls32,O2,warm,1,6,1070308,6924,1088,19976381
candidate,calls32,O2,warm,1,7,997815,6924,1088,19976381
candidate,calls32,O2,warm,1,8,1079204,6924,1088,19976381
candidate,calls32,O2,warm,1,9,1013905,6924,1088,19976381
candidate,tiny,O0,cold,2,0,163051,4332,832,1813265
candidate,tiny,O0,warm,2,0,28233,4236,832,2275064
candidate,tiny,O0,warm,2,1,35145,4236,832,2275064
candidate,tiny,O0,warm,2,2,33567,4236,832,2275064
candidate,tiny,O0,warm,2,3,28199,4236,832,2275064
candidate,tiny,O0,warm,2,4,33261,4236,832,2275064
candidate,tiny,O0,warm,2,5,28602,4236,832,2275064
candidate,tiny,O0,warm,2,6,29405,4236,832,2275064
candidate,tiny,O0,warm,2,7,29787,4236,832,2275064
candidate,tiny,O0,warm,2,8,28090,4236,832,2275064
candidate,tiny,O0,warm,2,9,29668,4236,832,2275064
candidate,tiny,O2,cold,2,0,194143,4280,832,1720352
candidate,tiny,O2,warm,2,0,45920,4228,832,2440208
candidate,tiny,O2,warm,2,1,40983,4228,832,2440208
candidate,tiny,O2,warm,2,2,42138,4228,832,2440208
candidate,tiny,O2,warm,2,3,40866,4228,832,2440208
candidate,tiny,O2,warm,2,4,41081,4228,832,2440208
candidate,tiny,O2,warm,2,5,40946,4228,832,2440208
candidate,tiny,O2,warm,2,6,40249,4228,832,2440208
candidate,tiny,O2,warm,2,7,38448,4228,832,2440208
candidate,tiny,O2,warm,2,8,38533,4228,832,2440208
candidate,tiny,O2,warm,2,9,40451,4228,832,2440208
candidate,linear128,O0,cold,2,0,2308960,6860,4256,3886489
candidate,linear128,O0,warm,2,0,1726768,7380,4256,23540126
candidate,linear128,O0,warm,2,1,2033347,7468,4256,23540126
candidate,linear128,O0,warm,2,2,1805955,7484,4256,23540126
candidate,linear128,O0,warm,2,3,2076901,7500,4256,23540126
candidate,linear128,O0,warm,2,4,1666453,7508,4256,23540126
candidate,linear128,O0,warm,2,5,1925833,7532,4256,23540126
candidate,linear128,O0,warm,2,6,1894455,7536,4256,23540126
candidate,linear128,O0,warm,2,7,2200453,7548,4256,23540126
candidate,linear128,O0,warm,2,8,1851196,7568,4256,23540126
candidate,linear128,O0,warm,2,9,1901960,7576,4256,23540126
candidate,linear128,O2,cold,2,0,7719647,6908,1376,9559318
candidate,linear128,O2,warm,2,0,6160118,8188,1376,70760888
candidate,linear128,O2,warm,2,1,6229969,8220,1376,70760888
candidate,linear128,O2,warm,2,2,5921132,8224,1376,70760888
candidate,linear128,O2,warm,2,3,5738237,8244,1376,70760888
candidate,linear128,O2,warm,2,4,5847323,8248,1376,70760888
candidate,linear128,O2,warm,2,5,6115064,8260,1376,70760888
candidate,linear128,O2,warm,2,6,5959999,8264,1376,70760888
candidate,linear128,O2,warm,2,7,5788982,8276,1376,70760888
candidate,linear128,O2,warm,2,8,5701462,8288,1376,70760888
candidate,linear128,O2,warm,2,9,5894536,8288,1376,70760888
candidate,calls32,O0,cold,2,0,1115258,5732,2880,2932079
candidate,calls32,O0,warm,2,0,832062,6400,2880,11428022
candidate,calls32,O0,warm,2,1,759603,6400,2880,11428022
candidate,calls32,O0,warm,2,2,836529,6400,2880,11428022
candidate,calls32,O0,warm,2,3,748011,6400,2880,11428022
candidate,calls32,O0,warm,2,4,803787,6484,2880,11428022
candidate,calls32,O0,warm,2,5,976908,6484,2880,11428022
candidate,calls32,O0,warm,2,6,768640,6484,2880,11428022
candidate,calls32,O0,warm,2,7,766222,6484,2880,11428022
candidate,calls32,O0,warm,2,8,870313,6484,2880,11428022
candidate,calls32,O0,warm,2,9,799713,6484,2880,11428022
candidate,calls32,O2,cold,2,0,1505649,5452,1088,3286150
candidate,calls32,O2,warm,2,0,1088431,6512,1088,14282551
candidate,calls32,O2,warm,2,1,1025946,6512,1088,14282551
candidate,calls32,O2,warm,2,2,1010763,6512,1088,14282551
candidate,calls32,O2,warm,2,3,1027963,7076,1088,14282551
candidate,calls32,O2,warm,2,4,1041978,7076,1088,14282551
candidate,calls32,O2,warm,2,5,1018470,7076,1088,14282551
candidate,calls32,O2,warm,2,6,1002520,7076,1088,14282551
candidate,calls32,O2,warm,2,7,1004847,7076,1088,14282551
candidate,calls32,O2,warm,2,8,1059332,7076,1088,14282551
candidate,calls32,O2,warm,2,9,1017832,7076,1088,14282551
candidate,tiny,O0,cold,3,0,161233,4240,832,1993797
candidate,tiny,O0,warm,3,0,30193,4204,832,2380820
candidate,tiny,O0,warm,3,1,31480,4204,832,2380820
candidate,tiny,O0,warm,3,2,33456,4204,832,2380820
candidate,tiny,O0,warm,3,3,30832,4204,832,2380820
candidate,tiny,O0,warm,3,4,37006,4204,832,2380820
candidate,tiny,O0,warm,3,5,29691,4204,832,2380820
candidate,tiny,O0,warm,3,6,31345,4204,832,2380820
candidate,tiny,O0,warm,3,7,28540,4204,832,2380820
candidate,tiny,O0,warm,3,8,28031,4204,832,2380820
candidate,tiny,O0,warm,3,9,30663,4204,832,2380820
candidate,tiny,O2,cold,3,0,260871,4256,832,1780918
candidate,tiny,O2,warm,3,0,35244,4220,832,2392079
candidate,tiny,O2,warm,3,1,37399,4220,832,2392079
candidate,tiny,O2,warm,3,2,44279,4220,832,2392079
candidate,tiny,O2,warm,3,3,40632,4220,832,2392079
candidate,tiny,O2,warm,3,4,61507,4220,832,2392079
candidate,tiny,O2,warm,3,5,37939,4220,832,2392079
candidate,tiny,O2,warm,3,6,40267,4220,832,2392079
candidate,tiny,O2,warm,3,7,36813,4220,832,2392079
candidate,tiny,O2,warm,3,8,37149,4220,832,2392079
candidate,tiny,O2,warm,3,9,36156,4220,832,2392079
candidate,linear128,O0,cold,3,0,2279880,6640,4256,3875401
candidate,linear128,O0,warm,3,0,1700248,7296,4256,23115699
candidate,linear128,O0,warm,3,1,1811451,7388,4256,23115699
candidate,linear128,O0,warm,3,2,1842183,7404,4256,23115699
candidate,linear128,O0,warm,3,3,2161497,7416,4256,23115699
candidate,linear128,O0,warm,3,4,1940707,7428,4256,23115699
candidate,linear128,O0,warm,3,5,1958224,7448,4256,23115699
candidate,linear128,O0,warm,3,6,1852017,7468,4256,23115699
candidate,linear128,O0,warm,3,7,1836862,7468,4256,23115699
candidate,linear128,O0,warm,3,8,1844549,7480,4256,23115699
candidate,linear128,O0,warm,3,9,1853887,7480,4256,23115699
candidate,linear128,O2,cold,3,0,7576539,7032,1376,9409742
candidate,linear128,O2,warm,3,0,5961027,8236,1376,69425170
candidate,linear128,O2,warm,3,1,5717666,8288,1376,69425170
candidate,linear128,O2,warm,3,2,5735332,8304,1376,69425170
candidate,linear128,O2,warm,3,3,5750147,8312,1376,69425170
candidate,linear128,O2,warm,3,4,5876477,8324,1376,69425170
candidate,linear128,O2,warm,3,5,6495178,8340,1376,69425170
candidate,linear128,O2,warm,3,6,5722656,8344,1376,69425170
candidate,linear128,O2,warm,3,7,6127057,8344,1376,69425170
candidate,linear128,O2,warm,3,8,6004073,8372,1376,69425170
candidate,linear128,O2,warm,3,9,5950872,8372,1376,69425170
candidate,calls32,O0,cold,3,0,1060340,5932,2880,2839226
candidate,calls32,O0,warm,3,0,803773,6260,2880,10811588
candidate,calls32,O0,warm,3,1,781649,6260,2880,10811588
candidate,calls32,O0,warm,3,2,856845,6260,2880,10811588
candidate,calls32,O0,warm,3,3,781106,6260,2880,10811588
candidate,calls32,O0,warm,3,4,741075,6260,2880,10811588
candidate,calls32,O0,warm,3,5,727265,6260,2880,10811588
candidate,calls32,O0,warm,3,6,730556,6260,2880,10811588
candidate,calls32,O0,warm,3,7,766780,6260,2880,10811588
candidate,calls32,O0,warm,3,8,740970,6260,2880,10811588
candidate,calls32,O0,warm,3,9,733205,6260,2880,10811588
candidate,calls32,O2,cold,3,0,1549634,6468,1088,3168498
candidate,calls32,O2,warm,3,0,1045975,6564,1088,13859208
candidate,calls32,O2,warm,3,1,1067570,7064,1088,13859208
candidate,calls32,O2,warm,3,2,1050331,7064,1088,13859208
candidate,calls32,O2,warm,3,3,1056427,7064,1088,13859208
candidate,calls32,O2,warm,3,4,1019544,7064,1088,13859208
candidate,calls32,O2,warm,3,5,982805,7064,1088,13859208
candidate,calls32,O2,warm,3,6,992950,7064,1088,13859208
candidate,calls32,O2,warm,3,7,1002757,7064,1088,13859208
candidate,calls32,O2,warm,3,8,1000818,7064,1088,13859208
candidate,calls32,O2,warm,3,9,992712,7064,1088,13859208
candidate,tiny,O0,cold,4,0,180184,4236,832,1852776
candidate,tiny,O0,warm,4,0,26439,4224,832,2186864
candidate,tiny,O0,warm,4,1,28531,4224,832,2186864
candidate,tiny,O0,warm,4,2,32032,4224,832,2186864
candidate,tiny,O0,warm,4,3,28108,4224,832,2186864
candidate,tiny,O0,warm,4,4,30594,4224,832,2186864
candidate,tiny,O0,warm,4,5,27835,4224,832,2186864
candidate,tiny,O0,warm,4,6,30227,4224,832,2186864
candidate,tiny,O0,warm,4,7,27445,4224,832,2186864
candidate,tiny,O0,warm,4,8,28630,4224,832,2186864
candidate,tiny,O0,warm,4,9,26509,4224,832,2186864
candidate,tiny,O2,cold,4,0,210424,4204,832,1726710
candidate,tiny,O2,warm,4,0,38490,4228,832,2305080
candidate,tiny,O2,warm,4,1,38861,4228,832,2305080
candidate,tiny,O2,warm,4,2,40575,4228,832,2305080
candidate,tiny,O2,warm,4,3,39769,4228,832,2305080
candidate,tiny,O2,warm,4,4,38363,4228,832,2305080
candidate,tiny,O2,warm,4,5,38840,4228,832,2305080
candidate,tiny,O2,warm,4,6,39243,4228,832,2305080
candidate,tiny,O2,warm,4,7,37214,4228,832,2305080
candidate,tiny,O2,warm,4,8,35974,4228,832,2305080
candidate,tiny,O2,warm,4,9,35779,4228,832,2305080
candidate,linear128,O0,cold,4,0,2207255,6844,4256,3766479
candidate,linear128,O0,warm,4,0,1733630,7228,4256,23756275
candidate,linear128,O0,warm,4,1,1648916,7336,4256,23756275
candidate,linear128,O0,warm,4,2,1646628,7364,4256,23756275
candidate,linear128,O0,warm,4,3,1950439,7380,4256,23756275
candidate,linear128,O0,warm,4,4,2129950,7380,4256,23756275
candidate,linear128,O0,warm,4,5,1728796,7392,4256,23756275
candidate,linear128,O0,warm,4,6,2484218,7392,4256,23756275
candidate,linear128,O0,warm,4,7,2251363,7408,4256,23756275
candidate,linear128,O0,warm,4,8,1892591,7416,4256,23756275
candidate,linear128,O0,warm,4,9,1917007,7428,4256,23756275
candidate,linear128,O2,cold,4,0,8027830,6960,1376,9981211
candidate,linear128,O2,warm,4,0,8271234,8024,1376,82684620
candidate,linear128,O2,warm,4,1,8858300,8136,1376,82684620
candidate,linear128,O2,warm,4,2,8430054,8156,1376,82684620
candidate,linear128,O2,warm,4,3,7740563,8156,1376,82684620
candidate,linear128,O2,warm,4,4,7539708,8168,1376,82684620
candidate,linear128,O2,warm,4,5,6082656,8172,1376,82684620
candidate,linear128,O2,warm,4,6,6286656,8184,1376,82684620
candidate,linear128,O2,warm,4,7,6024761,8192,1376,82684620
candidate,linear128,O2,warm,4,8,5809008,8208,1376,82684620
candidate,linear128,O2,warm,4,9,6486222,8208,1376,82684620
candidate,calls32,O0,cold,4,0,1113065,5976,2880,2984360
candidate,calls32,O0,warm,4,0,759631,6192,2880,11069126
candidate,calls32,O0,warm,4,1,764860,6192,2880,11069126
candidate,calls32,O0,warm,4,2,734818,6192,2880,11069126
candidate,calls32,O0,warm,4,3,795484,6192,2880,11069126
candidate,calls32,O0,warm,4,4,763799,6364,2880,11069126
candidate,calls32,O0,warm,4,5,773337,6364,2880,11069126
candidate,calls32,O0,warm,4,6,779822,6364,2880,11069126
candidate,calls32,O0,warm,4,7,835415,6364,2880,11069126
candidate,calls32,O0,warm,4,8,738952,6364,2880,11069126
candidate,calls32,O0,warm,4,9,761158,6364,2880,11069126
candidate,calls32,O2,cold,4,0,1488248,6268,1088,3175757
candidate,calls32,O2,warm,4,0,1065281,6284,1088,13763278
candidate,calls32,O2,warm,4,1,1072444,6872,1088,13763278
candidate,calls32,O2,warm,4,2,1002658,6872,1088,13763278
candidate,calls32,O2,warm,4,3,1043125,6872,1088,13763278
candidate,calls32,O2,warm,4,4,1089580,6872,1088,13763278
candidate,calls32,O2,warm,4,5,998614,6872,1088,13763278
candidate,calls32,O2,warm,4,6,991891,6872,1088,13763278
candidate,calls32,O2,warm,4,7,1073655,6872,1088,13763278
candidate,calls32,O2,warm,4,8,998324,6872,1088,13763278
candidate,calls32,O2,warm,4,9,993564,6872,1088,13763278
candidate,tiny,O0,cold,5,0,147842,4244,832,1781143
candidate,tiny,O0,warm,5,0,28440,4284,832,2187383
candidate,tiny,O0,warm,5,1,30186,4284,832,2187383
candidate,tiny,O0,warm,5,2,32329,4284,832,2187383
candidate,tiny,O0,warm,5,3,27816,4284,832,2187383
candidate,tiny,O0,warm,5,4,30310,4284,832,2187383
candidate,tiny,O0,warm,5,5,27905,4284,832,2187383
candidate,tiny,O0,warm,5,6,29629,4284,832,2187383
candidate,tiny,O0,warm,5,7,28450,4284,832,2187383
candidate,tiny,O0,warm,5,8,28068,4284,832,2187383
candidate,tiny,O0,warm,5,9,29530,4284,832,2187383
candidate,tiny,O2,cold,5,0,189323,4264,832,1733562
candidate,tiny,O2,warm,5,0,37423,4244,832,2292260
candidate,tiny,O2,warm,5,1,38650,4244,832,2292260
candidate,tiny,O2,warm,5,2,39059,4244,832,2292260
candidate,tiny,O2,warm,5,3,39693,4244,832,2292260
candidate,tiny,O2,warm,5,4,39440,4244,832,2292260
candidate,tiny,O2,warm,5,5,37535,4244,832,2292260
candidate,tiny,O2,warm,5,6,39352,4244,832,2292260
candidate,tiny,O2,warm,5,7,37086,4244,832,2292260
candidate,tiny,O2,warm,5,8,38143,4244,832,2292260
candidate,tiny,O2,warm,5,9,37082,4244,832,2292260
candidate,linear128,O0,cold,5,0,2239813,6964,4256,3852168
candidate,linear128,O0,warm,5,0,1817597,7356,4256,23119642
candidate,linear128,O0,warm,5,1,1844199,7376,4256,23119642
candidate,linear128,O0,warm,5,2,1996723,7404,4256,23119642
candidate,linear128,O0,warm,5,3,1860576,7416,4256,23119642
candidate,linear128,O0,warm,5,4,1957831,7436,4256,23119642
candidate,linear128,O0,warm,5,5,1920636,7436,4256,23119642
candidate,linear128,O0,warm,5,6,1872257,7444,4256,23119642
candidate,linear128,O0,warm,5,7,1820916,7452,4256,23119642
candidate,linear128,O0,warm,5,8,1805613,7472,4256,23119642
candidate,linear128,O0,warm,5,9,1663217,7488,4256,23119642
candidate,linear128,O2,cold,5,0,7598419,7068,1376,9354716
candidate,linear128,O2,warm,5,0,5843991,8300,1376,68493791
candidate,linear128,O2,warm,5,1,6233064,8320,1376,68493791
candidate,linear128,O2,warm,5,2,5942249,8344,1376,68493791
candidate,linear128,O2,warm,5,3,5811892,8360,1376,68493791
candidate,linear128,O2,warm,5,4,5866816,8360,1376,68493791
candidate,linear128,O2,warm,5,5,5833942,8388,1376,68493791
candidate,linear128,O2,warm,5,6,5745726,8388,1376,68493791
candidate,linear128,O2,warm,5,7,5832635,8400,1376,68493791
candidate,linear128,O2,warm,5,8,5847564,8400,1376,68493791
candidate,linear128,O2,warm,5,9,5704277,8400,1376,68493791
candidate,calls32,O0,cold,5,0,1058683,6072,2880,2937931
candidate,calls32,O0,warm,5,0,774033,6472,2880,11145472
candidate,calls32,O0,warm,5,1,727602,6472,2880,11145472
candidate,calls32,O0,warm,5,2,853437,6472,2880,11145472
candidate,calls32,O0,warm,5,3,785030,6472,2880,11145472
candidate,calls32,O0,warm,5,4,773319,6472,2880,11145472
candidate,calls32,O0,warm,5,5,864960,6472,2880,11145472
candidate,calls32,O0,warm,5,6,843180,6472,2880,11145472
candidate,calls32,O0,warm,5,7,802036,6472,2880,11145472
candidate,calls32,O0,warm,5,8,753034,6568,2880,11145472
candidate,calls32,O0,warm,5,9,691719,6568,2880,11145472
candidate,calls32,O2,cold,5,0,1575336,6420,1088,3263934
candidate,calls32,O2,warm,5,0,1063710,6464,1088,14438683
candidate,calls32,O2,warm,5,1,1102983,6464,1088,14438683
candidate,calls32,O2,warm,5,2,996209,6464,1088,14438683
candidate,calls32,O2,warm,5,3,1067856,7040,1088,14438683
candidate,calls32,O2,warm,5,4,1013726,7040,1088,14438683
candidate,calls32,O2,warm,5,5,1161906,7040,1088,14438683
candidate,calls32,O2,warm,5,6,1449365,7040,1088,14438683
candidate,calls32,O2,warm,5,7,1059926,7040,1088,14438683
candidate,calls32,O2,warm,5,8,1007422,7040,1088,14438683
candidate,calls32,O2,warm,5,9,992157,7040,1088,14438683
candidate,tiny,O0,cold,6,0,170431,4196,832,1948718
candidate,tiny,O0,warm,6,0,26924,4240,832,2384025
candidate,tiny,O0,warm,6,1,29486,4240,832,2384025
candidate,tiny,O0,warm,6,2,33119,4240,832,2384025
candidate,tiny,O0,warm,6,3,27419,4240,832,2384025
candidate,tiny,O0,warm,6,4,29508,4240,832,2384025
candidate,tiny,O0,warm,6,5,29955,4240,832,2384025
candidate,tiny,O0,warm,6,6,31128,4240,832,2384025
candidate,tiny,O0,warm,6,7,27666,4240,832,2384025
candidate,tiny,O0,warm,6,8,27280,4240,832,2384025
candidate,tiny,O0,warm,6,9,29805,4240,832,2384025
candidate,tiny,O2,cold,6,0,192726,4192,832,1710868
candidate,tiny,O2,warm,6,0,37022,4272,832,2445527
candidate,tiny,O2,warm,6,1,39394,4272,832,2445527
candidate,tiny,O2,warm,6,2,40277,4272,832,2445527
candidate,tiny,O2,warm,6,3,39570,4272,832,2445527
candidate,tiny,O2,warm,6,4,37950,4272,832,2445527
candidate,tiny,O2,warm,6,5,41106,4272,832,2445527
candidate,tiny,O2,warm,6,6,39923,4272,832,2445527
candidate,tiny,O2,warm,6,7,36768,4272,832,2445527
candidate,tiny,O2,warm,6,8,93425,4272,832,2445527
candidate,tiny,O2,warm,6,9,38548,4272,832,2445527
candidate,linear128,O0,cold,6,0,2333409,6828,4256,3915586
candidate,linear128,O0,warm,6,0,1810574,7148,4256,23246199
candidate,linear128,O0,warm,6,1,1840095,7240,4256,23246199
candidate,linear128,O0,warm,6,2,2175609,7248,4256,23246199
candidate,linear128,O0,warm,6,3,1802839,7268,4256,23246199
candidate,linear128,O0,warm,6,4,1914204,7296,4256,23246199
candidate,linear128,O0,warm,6,5,1859282,7300,4256,23246199
candidate,linear128,O0,warm,6,6,1842058,7316,4256,23246199
candidate,linear128,O0,warm,6,7,1908452,7332,4256,23246199
candidate,linear128,O0,warm,6,8,1954739,7336,4256,23246199
candidate,linear128,O0,warm,6,9,1916710,7340,4256,23246199
candidate,linear128,O2,cold,6,0,7866118,6996,1376,9980286
candidate,linear128,O2,warm,6,0,5961784,8236,1376,70428013
candidate,linear128,O2,warm,6,1,5813246,8272,1376,70428013
candidate,linear128,O2,warm,6,2,6708539,8328,1376,70428013
candidate,linear128,O2,warm,6,3,6351341,8328,1376,70428013
candidate,linear128,O2,warm,6,4,6026874,8340,1376,70428013
candidate,linear128,O2,warm,6,5,5815867,8340,1376,70428013
candidate,linear128,O2,warm,6,6,6083257,8340,1376,70428013
candidate,linear128,O2,warm,6,7,5709629,8344,1376,70428013
candidate,linear128,O2,warm,6,8,5829729,8364,1376,70428013
candidate,linear128,O2,warm,6,9,6106743,8364,1376,70428013
candidate,calls32,O0,cold,6,0,1248270,5728,2880,3135167
candidate,calls32,O0,warm,6,0,777515,6240,2880,12267252
candidate,calls32,O0,warm,6,1,796340,6240,2880,12267252
candidate,calls32,O0,warm,6,2,901821,6240,2880,12267252
candidate,calls32,O0,warm,6,3,949317,6240,2880,12267252
candidate,calls32,O0,warm,6,4,903478,6240,2880,12267252
candidate,calls32,O0,warm,6,5,883690,6240,2880,12267252
candidate,calls32,O0,warm,6,6,1069991,6408,2880,12267252
candidate,calls32,O0,warm,6,7,814040,6408,2880,12267252
candidate,calls32,O0,warm,6,8,886107,6408,2880,12267252
candidate,calls32,O0,warm,6,9,843212,6408,2880,12267252
candidate,calls32,O2,cold,6,0,1731532,6328,1088,3643867
candidate,calls32,O2,warm,6,0,1226934,6328,1088,16199963
candidate,calls32,O2,warm,6,1,1264924,6764,1088,16199963
candidate,calls32,O2,warm,6,2,1158079,6764,1088,16199963
candidate,calls32,O2,warm,6,3,1322080,6764,1088,16199963
candidate,calls32,O2,warm,6,4,1168844,6764,1088,16199963
candidate,calls32,O2,warm,6,5,1180428,6764,1088,16199963
candidate,calls32,O2,warm,6,6,1141955,6764,1088,16199963
candidate,calls32,O2,warm,6,7,1276904,6764,1088,16199963
candidate,calls32,O2,warm,6,8,1209022,6764,1088,16199963
candidate,calls32,O2,warm,6,9,1221515,6764,1088,16199963
candidate,tiny,O0,cold,7,0,197797,4196,832,2088934
candidate,tiny,O0,warm,7,0,28427,4264,832,2583114
candidate,tiny,O0,warm,7,1,34230,4264,832,2583114
candidate,tiny,O0,warm,7,2,44802,4264,832,2583114
candidate,tiny,O0,warm,7,3,38061,4264,832,2583114
candidate,tiny,O0,warm,7,4,41205,4264,832,2583114
candidate,tiny,O0,warm,7,5,42500,4264,832,2583114
candidate,tiny,O0,warm,7,6,37382,4264,832,2583114
candidate,tiny,O0,warm,7,7,31003,4264,832,2583114
candidate,tiny,O0,warm,7,8,29160,4264,832,2583114
candidate,tiny,O0,warm,7,9,26956,4264,832,2583114
candidate,tiny,O2,cold,7,0,205887,4228,832,1952103
candidate,tiny,O2,warm,7,0,68519,4248,832,2795155
candidate,tiny,O2,warm,7,1,68524,4248,832,2795155
candidate,tiny,O2,warm,7,2,49074,4248,832,2795155
candidate,tiny,O2,warm,7,3,45412,4248,832,2795155
candidate,tiny,O2,warm,7,4,38552,4248,832,2795155
candidate,tiny,O2,warm,7,5,42806,4248,832,2795155
candidate,tiny,O2,warm,7,6,40383,4248,832,2795155
candidate,tiny,O2,warm,7,7,45418,4248,832,2795155
candidate,tiny,O2,warm,7,8,57059,4248,832,2795155
candidate,tiny,O2,warm,7,9,42530,4248,832,2795155
candidate,linear128,O0,cold,7,0,2508294,6792,4256,4252833
candidate,linear128,O0,warm,7,0,1833478,7508,4256,24427148
candidate,linear128,O0,warm,7,1,2034820,7520,4256,24427148
candidate,linear128,O0,warm,7,2,1682473,7548,4256,24427148
candidate,linear128,O0,warm,7,3,1900229,7560,4256,24427148
candidate,linear128,O0,warm,7,4,1733069,7572,4256,24427148
candidate,linear128,O0,warm,7,5,1953072,7588,4256,24427148
candidate,linear128,O0,warm,7,6,1816868,7600,4256,24427148
candidate,linear128,O0,warm,7,7,2100336,7608,4256,24427148
candidate,linear128,O0,warm,7,8,2152119,7624,4256,24427148
candidate,linear128,O0,warm,7,9,2294678,7628,4256,24427148
candidate,linear128,O2,cold,7,0,8359496,6840,1376,10418841
candidate,linear128,O2,warm,7,0,5971351,8252,1376,69791581
candidate,linear128,O2,warm,7,1,5852150,8268,1376,69791581
candidate,linear128,O2,warm,7,2,5784009,8300,1376,69791581
candidate,linear128,O2,warm,7,3,5787130,8316,1376,69791581
candidate,linear128,O2,warm,7,4,5896673,8332,1376,69791581
candidate,linear128,O2,warm,7,5,5926528,8344,1376,69791581
candidate,linear128,O2,warm,7,6,5797379,8364,1376,69791581
candidate,linear128,O2,warm,7,7,5918463,8364,1376,69791581
candidate,linear128,O2,warm,7,8,6303196,8368,1376,69791581
candidate,linear128,O2,warm,7,9,5915517,8372,1376,69791581
candidate,calls32,O0,cold,7,0,1090054,5208,2880,2875307
candidate,calls32,O0,warm,7,0,724889,6380,2880,12012298
candidate,calls32,O0,warm,7,1,973384,6380,2880,12012298
candidate,calls32,O0,warm,7,2,897417,6380,2880,12012298
candidate,calls32,O0,warm,7,3,857842,6380,2880,12012298
candidate,calls32,O0,warm,7,4,869756,6380,2880,12012298
candidate,calls32,O0,warm,7,5,945516,6380,2880,12012298
candidate,calls32,O0,warm,7,6,744861,6380,2880,12012298
candidate,calls32,O0,warm,7,7,817889,6380,2880,12012298
candidate,calls32,O0,warm,7,8,909101,6500,2880,12012298
candidate,calls32,O0,warm,7,9,943675,6500,2880,12012298
candidate,calls32,O2,cold,7,0,1778554,6396,1088,3591632
candidate,calls32,O2,warm,7,0,1343468,6468,1088,15968910
candidate,calls32,O2,warm,7,1,1245954,6964,1088,15968910
candidate,calls32,O2,warm,7,2,1183541,6964,1088,15968910
candidate,calls32,O2,warm,7,3,1239161,6964,1088,15968910
candidate,calls32,O2,warm,7,4,1122071,6964,1088,15968910
candidate,calls32,O2,warm,7,5,1097714,6964,1088,15968910
candidate,calls32,O2,warm,7,6,1263921,6964,1088,15968910
candidate,calls32,O2,warm,7,7,1119100,6964,1088,15968910
candidate,calls32,O2,warm,7,8,1185586,6964,1088,15968910
candidate,calls32,O2,warm,7,9,1376887,6964,1088,15968910
candidate,tiny,O0,cold,8,0,170177,4248,832,2099740
candidate,tiny,O0,warm,8,0,28143,4268,832,2500169
candidate,tiny,O0,warm,8,1,30271,4268,832,2500169
candidate,tiny,O0,warm,8,2,31321,4268,832,2500169
candidate,tiny,O0,warm,8,3,29797,4268,832,2500169
candidate,tiny,O0,warm,8,4,29973,4268,832,2500169
candidate,tiny,O0,warm,8,5,28710,4268,832,2500169
candidate,tiny,O0,warm,8,6,29868,4268,832,2500169
candidate,tiny,O0,warm,8,7,29222,4268,832,2500169
candidate,tiny,O0,warm,8,8,32492,4268,832,2500169
candidate,tiny,O0,warm,8,9,27268,4268,832,2500169
candidate,tiny,O2,cold,8,0,192401,4156,832,1789719
candidate,tiny,O2,warm,8,0,37139,4208,832,2663052
candidate,tiny,O2,warm,8,1,39965,4208,832,2663052
candidate,tiny,O2,warm,8,2,40736,4208,832,2663052
candidate,tiny,O2,warm,8,3,50483,4208,832,2663052
candidate,tiny,O2,warm,8,4,60622,4208,832,2663052
candidate,tiny,O2,warm,8,5,73087,4208,832,2663052
candidate,tiny,O2,warm,8,6,40241,4208,832,2663052
candidate,tiny,O2,warm,8,7,38167,4208,832,2663052
candidate,tiny,O2,warm,8,8,42274,4208,832,2663052
candidate,tiny,O2,warm,8,9,36900,4208,832,2663052
candidate,linear128,O0,cold,8,0,2664975,6852,4256,4344717
candidate,linear128,O0,warm,8,0,2050739,7192,4256,24215371
candidate,linear128,O0,warm,8,1,2022016,7292,4256,24215371
candidate,linear128,O0,warm,8,2,1963529,7316,4256,24215371
candidate,linear128,O0,warm,8,3,1860542,7332,4256,24215371
candidate,linear128,O0,warm,8,4,1874607,7340,4256,24215371
candidate,linear128,O0,warm,8,5,1667842,7372,4256,24215371
candidate,linear128,O0,warm,8,6,1670574,7372,4256,24215371
candidate,linear128,O0,warm,8,7,2172323,7372,4256,24215371
candidate,linear128,O0,warm,8,8,1927943,7380,4256,24215371
candidate,linear128,O0,warm,8,9,1977465,7380,4256,24215371
candidate,linear128,O2,cold,8,0,7633573,7080,1376,9399157
candidate,linear128,O2,warm,8,0,5857789,8032,1376,69781237
candidate,linear128,O2,warm,8,1,5919616,8140,1376,69781237
candidate,linear128,O2,warm,8,2,5847190,8160,1376,69781237
candidate,linear128,O2,warm,8,3,5949295,8160,1376,69781237
candidate,linear128,O2,warm,8,4,5969347,8180,1376,69781237
candidate,linear128,O2,warm,8,5,6160104,8196,1376,69781237
candidate,linear128,O2,warm,8,6,5881503,8196,1376,69781237
candidate,linear128,O2,warm,8,7,5822150,8204,1376,69781237
candidate,linear128,O2,warm,8,8,5953132,8204,1376,69781237
candidate,linear128,O2,warm,8,9,6128139,8212,1376,69781237
candidate,calls32,O0,cold,8,0,1212718,5792,2880,3426757
candidate,calls32,O0,warm,8,0,862634,5680,2880,11472650
candidate,calls32,O0,warm,8,1,752477,5680,2880,11472650
candidate,calls32,O0,warm,8,2,712300,5680,2880,11472650
candidate,calls32,O0,warm,8,3,745507,5680,2880,11472650
candidate,calls32,O0,warm,8,4,754355,5680,2880,11472650
candidate,calls32,O0,warm,8,5,981198,5680,2880,11472650
candidate,calls32,O0,warm,8,6,851327,5680,2880,11472650
candidate,calls32,O0,warm,8,7,777953,5680,2880,11472650
candidate,calls32,O0,warm,8,8,859274,5680,2880,11472650
candidate,calls32,O0,warm,8,9,720954,5680,2880,11472650
candidate,calls32,O2,cold,8,0,1611999,6332,1088,3426654
candidate,calls32,O2,warm,8,0,1049787,6416,1088,14547763
candidate,calls32,O2,warm,8,1,1138049,6416,1088,14547763
candidate,calls32,O2,warm,8,2,1092944,6868,1088,14547763
candidate,calls32,O2,warm,8,3,1008662,6868,1088,14547763
candidate,calls32,O2,warm,8,4,1074880,6868,1088,14547763
candidate,calls32,O2,warm,8,5,1108637,6868,1088,14547763
candidate,calls32,O2,warm,8,6,1013852,6868,1088,14547763
candidate,calls32,O2,warm,8,7,1003016,6868,1088,14547763
candidate,calls32,O2,warm,8,8,1167710,6868,1088,14547763
candidate,calls32,O2,warm,8,9,1015679,6868,1088,14547763
candidate,tiny,O0,cold,9,0,305404,4220,832,2051092
candidate,tiny,O0,warm,9,0,48950,4204,832,2414666
candidate,tiny,O0,warm,9,1,33367,4204,832,2414666
candidate,tiny,O0,warm,9,2,33708,4204,832,2414666
candidate,tiny,O0,warm,9,3,28665,4204,832,2414666
candidate,tiny,O0,warm,9,4,29979,4204,832,2414666
candidate,tiny,O0,warm,9,5,28823,4204,832,2414666
candidate,tiny,O0,warm,9,6,45061,4204,832,2414666
candidate,tiny,O0,warm,9,7,34802,4204,832,2414666
candidate,tiny,O0,warm,9,8,28518,4204,832,2414666
candidate,tiny,O0,warm,9,9,29448,4204,832,2414666
candidate,tiny,O2,cold,9,0,244864,4328,832,1890724
candidate,tiny,O2,warm,9,0,36300,4276,832,2474348
candidate,tiny,O2,warm,9,1,39001,4276,832,2474348
candidate,tiny,O2,warm,9,2,40042,4276,832,2474348
candidate,tiny,O2,warm,9,3,41254,4276,832,2474348
candidate,tiny,O2,warm,9,4,36408,4276,832,2474348
candidate,tiny,O2,warm,9,5,54188,4276,832,2474348
candidate,tiny,O2,warm,9,6,41379,4276,832,2474348
candidate,tiny,O2,warm,9,7,38181,4276,832,2474348
candidate,tiny,O2,warm,9,8,36867,4276,832,2474348
candidate,tiny,O2,warm,9,9,44352,4276,832,2474348
candidate,linear128,O0,cold,9,0,3051648,6652,4256,4680627
candidate,linear128,O0,warm,9,0,2740140,7408,4256,26517946
candidate,linear128,O0,warm,9,1,2434044,7484,4256,26517946
candidate,linear128,O0,warm,9,2,2411096,7484,4256,26517946
candidate,linear128,O0,warm,9,3,2068784,7512,4256,26517946
candidate,linear128,O0,warm,9,4,2110588,7528,4256,26517946
candidate,linear128,O0,warm,9,5,1874070,7544,4256,26517946
candidate,linear128,O0,warm,9,6,1783985,7548,4256,26517946
candidate,linear128,O0,warm,9,7,1681279,7556,4256,26517946
candidate,linear128,O0,warm,9,8,1731398,7564,4256,26517946
candidate,linear128,O0,warm,9,9,1796238,7572,4256,26517946
candidate,linear128,O2,cold,9,0,7775918,6912,1376,9932788
candidate,linear128,O2,warm,9,0,6023750,8028,1376,70054177
candidate,linear128,O2,warm,9,1,6007752,8132,1376,70054177
candidate,linear128,O2,warm,9,2,5878466,8136,1376,70054177
candidate,linear128,O2,warm,9,3,5921552,8148,1376,70054177
candidate,linear128,O2,warm,9,4,6363459,8164,1376,70054177
candidate,linear128,O2,warm,9,5,6077778,8164,1376,70054177
candidate,linear128,O2,warm,9,6,5992067,8176,1376,70054177
candidate,linear128,O2,warm,9,7,5732714,8196,1376,70054177
candidate,linear128,O2,warm,9,8,5846208,8208,1376,70054177
candidate,linear128,O2,warm,9,9,5854306,8212,1376,70054177
candidate,calls32,O0,cold,9,0,1077342,5804,2880,2936915
candidate,calls32,O0,warm,9,0,904932,6416,2880,11054690
candidate,calls32,O0,warm,9,1,738025,6416,2880,11054690
candidate,calls32,O0,warm,9,2,741354,6416,2880,11054690
candidate,calls32,O0,warm,9,3,741538,6416,2880,11054690
candidate,calls32,O0,warm,9,4,791389,6416,2880,11054690
candidate,calls32,O0,warm,9,5,724564,6416,2880,11054690
candidate,calls32,O0,warm,9,6,736164,6516,2880,11054690
candidate,calls32,O0,warm,9,7,735872,6516,2880,11054690
candidate,calls32,O0,warm,9,8,722895,6516,2880,11054690
candidate,calls32,O0,warm,9,9,771746,6516,2880,11054690
candidate,calls32,O2,cold,9,0,1540492,6492,1088,3316902
candidate,calls32,O2,warm,9,0,1072726,6296,1088,14010051
candidate,calls32,O2,warm,9,1,1038171,6296,1088,14010051
candidate,calls32,O2,warm,9,2,1003369,6296,1088,14010051
candidate,calls32,O2,warm,9,3,1025998,6812,1088,14010051
candidate,calls32,O2,warm,9,4,1037947,6812,1088,14010051
candidate,calls32,O2,warm,9,5,1009870,6812,1088,14010051
candidate,calls32,O2,warm,9,6,985012,6812,1088,14010051
candidate,calls32,O2,warm,9,7,990294,6812,1088,14010051
candidate,calls32,O2,warm,9,8,1060905,6812,1088,14010051
candidate,calls32,O2,warm,9,9,999214,6812,1088,14010051
candidate,tiny,O0,cold,10,0,156028,4348,832,1762469
candidate,tiny,O0,warm,10,0,27145,4212,832,2367712
candidate,tiny,O0,warm,10,1,31446,4212,832,2367712
candidate,tiny,O0,warm,10,2,29480,4212,832,2367712
candidate,tiny,O0,warm,10,3,27877,4212,832,2367712
candidate,tiny,O0,warm,10,4,41880,4212,832,2367712
candidate,tiny,O0,warm,10,5,41152,4212,832,2367712
candidate,tiny,O0,warm,10,6,27822,4212,832,2367712
candidate,tiny,O0,warm,10,7,38461,4212,832,2367712
candidate,tiny,O0,warm,10,8,41068,4212,832,2367712
candidate,tiny,O0,warm,10,9,40206,4212,832,2367712
candidate,tiny,O2,cold,10,0,189091,4240,832,1702339
candidate,tiny,O2,warm,10,0,37157,4232,832,2616892
candidate,tiny,O2,warm,10,1,76660,4232,832,2616892
candidate,tiny,O2,warm,10,2,47924,4232,832,2616892
candidate,tiny,O2,warm,10,3,43190,4232,832,2616892
candidate,tiny,O2,warm,10,4,36592,4232,832,2616892
candidate,tiny,O2,warm,10,5,40624,4232,832,2616892
candidate,tiny,O2,warm,10,6,61102,4232,832,2616892
candidate,tiny,O2,warm,10,7,39252,4232,832,2616892
candidate,tiny,O2,warm,10,8,38152,4232,832,2616892
candidate,tiny,O2,warm,10,9,41844,4232,832,2616892
candidate,linear128,O0,cold,10,0,2721508,6912,4256,4371968
candidate,linear128,O0,warm,10,0,2164453,7420,4256,25432335
candidate,linear128,O0,warm,10,1,2115246,7452,4256,25432335
candidate,linear128,O0,warm,10,2,2016262,7476,4256,25432335
candidate,linear128,O0,warm,10,3,1936889,7496,4256,25432335
candidate,linear128,O0,warm,10,4,1917256,7504,4256,25432335
candidate,linear128,O0,warm,10,5,2226754,7516,4256,25432335
candidate,linear128,O0,warm,10,6,1980293,7528,4256,25432335
candidate,linear128,O0,warm,10,7,1965373,7536,4256,25432335
candidate,linear128,O0,warm,10,8,2377131,7552,4256,25432335
candidate,linear128,O0,warm,10,9,1994559,7552,4256,25432335
candidate,linear128,O2,cold,10,0,7744156,6728,1376,9720124
candidate,linear128,O2,warm,10,0,6007659,8228,1376,73176414
candidate,linear128,O2,warm,10,1,5765734,8284,1376,73176414
candidate,linear128,O2,warm,10,2,7554223,8308,1376,73176414
candidate,linear128,O2,warm,10,3,7654476,8340,1376,73176414
candidate,linear128,O2,warm,10,4,5951534,8344,1376,73176414
candidate,linear128,O2,warm,10,5,5827426,8344,1376,73176414
candidate,linear128,O2,warm,10,6,5929498,8348,1376,73176414
candidate,linear128,O2,warm,10,7,5938950,8368,1376,73176414
candidate,linear128,O2,warm,10,8,5856622,8380,1376,73176414
candidate,linear128,O2,warm,10,9,5764272,8380,1376,73176414
candidate,calls32,O0,cold,10,0,1036598,6072,2880,2905455
candidate,calls32,O0,warm,10,0,751314,6488,2880,11097027
candidate,calls32,O0,warm,10,1,761690,6488,2880,11097027
candidate,calls32,O0,warm,10,2,736555,6488,2880,11097027
candidate,calls32,O0,warm,10,3,718581,6488,2880,11097027
candidate,calls32,O0,warm,10,4,1014498,6488,2880,11097027
candidate,calls32,O0,warm,10,5,793527,6576,2880,11097027
candidate,calls32,O0,warm,10,6,763604,6576,2880,11097027
candidate,calls32,O0,warm,10,7,757440,6576,2880,11097027
candidate,calls32,O0,warm,10,8,810350,6576,2880,11097027
candidate,calls32,O0,warm,10,9,735797,6576,2880,11097027
candidate,calls32,O2,cold,10,0,1904655,6424,1088,3752252
candidate,calls32,O2,warm,10,0,1116162,6464,1088,13742525
candidate,calls32,O2,warm,10,1,1043897,6464,1088,13742525
candidate,calls32,O2,warm,10,2,1037274,6964,1088,13742525
candidate,calls32,O2,warm,10,3,1059386,6964,1088,13742525
candidate,calls32,O2,warm,10,4,1004486,6964,1088,13742525
candidate,calls32,O2,warm,10,5,987041,6964,1088,13742525
candidate,calls32,O2,warm,10,6,1008350,6964,1088,13742525
candidate,calls32,O2,warm,10,7,1020778,6964,1088,13742525
candidate,calls32,O2,warm,10,8,1007414,6964,1088,13742525
candidate,calls32,O2,warm,10,9,973674,6964,1088,13742525
```

## Аномалии

Первый запуск toolchain-команд выдал дословно:

```text
/bin/bash: line 1: cargo: command not found
/bin/bash: line 1: rustc: command not found
```

При установке `python3 -m pip install --user --break-system-packages rustc-bin` напечатано дословно:

```text
  WARNING: The scripts cargo, rustc and rustdoc are installed in '/home/user/.local/bin' which is not on PATH.
  Consider adding this directory to PATH or, if you prefer to suppress this warning, use --no-warn-script-location.
```

Сборка, тесты и бенч без linker override упали с ошибкой self-contained linker; их полные дословные выводы приведены в соответствующих разделах. Fallback-команды завершились с exit code `0`.
