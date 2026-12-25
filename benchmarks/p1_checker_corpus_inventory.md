# P1: инвентарь тестов верификатора (reference-vs-fast checker corpus)

Метод: только grep-подтверждённые имена (`grep -n "fn "` по `src/sir_verify.rs`
и `tests/`), без выдуманных тестов. Дата среза: 2026-12-25, ветка агента 4
после интеграции P0 (`BuildArtifact.verification_stats`).

## Ключевой факт

В самом `src/sir_verify.rs` **нет** `#[cfg(test)]`-модуля и unit-тестов
(`grep -c "#\[test\]" src/sir_verify.rs` → 0). Всё покрытие верификатора живёт
интеграционными тестами в `tests/`, сконцентрировано в `tests/safety_tests.rs`
и `tests/p4_verify_tests.rs`. Мутации поверх публичного API
(`compile_to_sir_with_tier` → клон → изменить SIR → `verify_program*`) уже
являются принятым паттерном в `safety_tests.rs` (`simple()` + клоны).

## Инвентарь: инвариант × существующий тест × пробел

| Инвариант верификатора | Существующий тест (имя дословно, файл) | Пробел |
|---|---|---|
| Var slot вне диапазона; StrId вне пула | `verifier_rejects_corrupt_representation_before_emission` (`tests/safety_tests.rs`) | покрыто |
| Вызов несуществующей функции; arity вызова | `verifier_rejects_corrupt_representation_before_emission` | покрыто |
| Param slot = `usize::MAX` | `verifier_rejects_corrupt_representation_before_emission` | покрыто |
| Local `qword_count = usize::MAX` | `verifier_rejects_corrupt_representation_before_emission` | покрыто |
| `Break` вне цикла | `verifier_rejects_corrupt_representation_before_emission` | покрыто |
| `Return(None)` stmt в int-функции | `verifier_rejects_corrupt_representation_before_emission` | покрыто |
| Висячий `Jump(1)` в одно-блочном CfgGraph | `verifier_rejects_corrupt_representation_before_emission` | висячий `Branch.else_bb` — пробел (P1 батч 1) |
| Visit budget `max_nodes=1` отклоняет валидную программу | `iterative_verifier_enforces_depth_width_and_visit_budgets` (`tests/safety_tests.rs`) | function-count preflight и local-count preflight как отдельные заголовки ошибок — пробелы (P1 батч 1) |
| Depth: Unary-цепочка ×300 > default `max_depth=256` | `iterative_verifier_enforces_depth_width_and_visit_budgets` | глубина вложения *statement* (If-цепочка) и Binary-цепочка — пробелы (P1 батч 1) |
| Width: 100 Expr-stmt при `max_nodes=20` | `iterative_verifier_enforces_depth_width_and_visit_budgets` | pending-work потолок (`tasks > 3*max_nodes`) как отдельный заголовок — пробел: в батче 1 установлено, что для списков стейтментов он затенён width pre-check'ами (см. находки ниже); metadata-depth future/channel покрыт в `p4_verify_tests.rs` (ниже) |
| CFG return ABI: `Return(None)` в int-функции | `iterative_verifier_checks_cfg_return_abi_not_only_edges` (`tests/safety_tests.rs`) | обратное направление (presence `Some` в void-функции) — пробел (P1 батч 1) |
| CFG return ABI: `Return(FloatBits)` в int-функции | `iterative_verifier_checks_cfg_return_abi_not_only_edges` | `Return(StrId)` в int-функции (Str class mismatch) — пробел (P1 батч 1) |
| CFG block/body count limits | — | пробел целиком (P1 батч 1) |
| CFG плотные block id == индексы; entry < blocks.len(); Branch cond класса Bool | `cfg_backedges_diamonds_and_unreachable_blocks` (`tests/p4_verify_tests.rs`) — про достижимость/backedges, не про эти заголовки | три заголовка — пробелы (P1 батч 1) |
| Metadata depth при кастомных лимитах (future) | `future_result_metadata_obeys_layout_limits_and_linear_field_guards` (`tests/p4_verify_tests.rs`) | покрыто |
| Metadata depth при кастомных лимитах (channel) | `channel_payload_metadata_is_checked_and_bounded` (`tests/p4_verify_tests.rs`) | покрыто |
| Циклы/неизвестные типы/ширины/overflow в метаданных | `metadata_cycles_unknown_types_widths_and_overflow_fail_closed` (`tests/p4_verify_tests.rs`) | покрыто |
| Definite initialization (locals/arrays/structs/loops/diamonds) | `initialization_is_not_inferred_from_local_metadata`, `diamond_meets_and_terminated_predecessors`, `loops_do_not_initialize_the_zero_iteration_path`, `struct_words_are_initialized_independently`, `array_words_and_dynamic_stores`, `partial_vector_loop_does_not_initialize_unwritten_storage` (`tests/p4_verify_tests.rs`) | покрыто |
| Scalar kinds различны; nominal call ABI/мутабельность; two-word ABI источника | `all_known_scalar_kinds_are_distinct`, `call_abi_keeps_nominal_types_and_mutability`, `two_word_call_abi_comes_from_callee_not_expression_syntax` (`tests/p4_verify_tests.rs`) | покрыто |
| Intrinsic operands/tags напечатанного; print pairs и slice-descriptors | `print_tags_and_intrinsic_operands_are_typed` (`p4_verify_tests.rs`), `malformed_print_pairs_and_slice_descriptors_are_rejected` (`safety_tests.rs`) | покрыто |
| Intrinsic arity до constant folding; comptime work/overflow bounded | `intrinsic_arity_is_checked_before_constant_folding`, `intrinsic_comptime_work_and_overflow_are_bounded` (`tests/safety_tests.rs`) | покрыто |
| Checked load width и nominal field storage | `checked_load_width_and_nominal_field_storage` (`tests/p4_verify_tests.rs`) | покрыто |
| Frame escape после fat-pointer lowering; межпроцедурные return origins; immutable slice store | `local_frame_escape_is_rejected_after_raw_fat_pointer_lowering`, `interprocedural_return_origins_reach_the_caller`, `immutable_slice_store_and_mismatched_element_descriptor_fail`, `caller_borrow_and_local_slice_length_are_accepted` (`tests/p4_verify_tests.rs`) | покрыто |
| Unsupported backend fail-closed (E0902) для выражений/стейтментов | `unsupported_backends_fail_closed_expressions_and_statements` (`tests/safety_tests.rs`) | покрыто |
| Sealed borrowed receipts сохраняют точный объект и target | `borrowed_seals_preserve_exact_object_and_target` (`tests/safety_tests.rs`) | покрыто |
| Translation-validation не считает пропущенную работу доказательством (смежно, `trust`, не `sir_verify`) | `bounded_validation_never_counts_skipped_work_as_a_proof` (`tests/safety_tests.rs`) | смежный контур, вне P1 батча 1 |
| Oracle depth limit независим от верификатора (смежно, `reference_eval`) | `recursive_oracle_has_an_independent_depth_limit`, `oracle_limits_expression_statement_depth_and_frame_allocation`, `structured_oracle_comparison_preserves_unknown_reasons` (`tests/safety_tests.rs`) | смежный контур (reference oracle), не fast verifier |

## Первый батч P1 (tests/verifier_mutation_p1_tests.rs)

13 мутаций корпусом «валидная программа через публичный API → одна мутация →
E0901 с ожидаемым подстроковым заголовком»; каждая — отдельный тест.
Ни одна не дублирует заголовки/механизмы из таблицы выше:

Ресурсные пределы и глубина:
- `p1_resource_function_count_preflight_rejects_many_functions` — function-count preflight
- `p1_resource_local_metadata_budget_rejects_wide_frame` — layout metadata budget при широкём фрейме (наблюдение: layout-валидация под тем же `max_nodes` срабатывает раньше собственного local-count check в `sir_verify` — заголовок `type metadata work limit exceeded`)
- `p1_resource_branch_count_limit_rejects_wide_if_body` — branch-count limit (наблюдение: pending-work ceiling в `sir_verify` для списков стейтментов затенён width pre-check'ами body/branch — заголовок `verification branch-count limit exceeded` срабатывает первым)
- `p1_depth_statement_nesting_rejects_deep_if_chain` — глубина statement-вложенности (If ×300)
- `p1_depth_binary_expression_nesting_rejects_deep_chain` — Binary-цепочка ×300
- `p1_cfg_block_count_limit_rejects_wide_graph` — CFG-count limit
- `p1_cfg_body_count_limit_rejects_fat_block` — CFG body-count limit

CFG return ABI и структура:
- `p1_cfg_return_some_on_void_function_rejects_presence_mismatch` — обратное направление presence
- `p1_cfg_return_str_expr_on_int_function_rejects_scalar_mismatch` — Str vs Int class mismatch
- `p1_cfg_branch_dangling_else_edge_rejects` — висячий `else_bb`
- `p1_cfg_block_id_not_dense_rejects` — плотные id блоков
- `p1_cfg_missing_entry_rejects` — entry вне блоков
- `p1_cfg_branch_condition_int_rejects_bool_expectation` — cond класса Bool

Наблюдения батча 1 (затенённые проверки — тоже результат):
- Local-count check в `sir_verify` недостижим снаружи при том же бюджете:
  `sir_layout::validate` тратит бюджет на типы раньше (заголовок
  `type metadata work limit exceeded`).
- Pending-work ceiling (`tasks.len() > 3*max_nodes`) для списков стейтментов
  затенён pre-check'ами `f.body.len() > remaining` и branch-count:
  оба срабатывают до того, как очередь успеет превысить потолок.

## Остаток P1 (батч 2, tests/verifier_mutation_p1_tests.rs)

- `p1_target_rv64_frame_limit_rejects_wide_frame` — RV64 frame limit в
  `verify_target` (locals > 240, E0902).
- `p1_target_rv64_abi_words_limit_rejects_many_params` — abi_words > 8 (E0902).
- `p1_target_rv64_page_subset_rejects_struct_param` — page-subset тип параметра (E0902).
- `p1_stats_exact_fma_operations_are_counted` — `exact_fma_operations`
  считается на мутированной Fma-программе и не считается на обычной;
  отрицательный близнец (FMA над Int) отклоняется.
- `p1_stats_scalar_range_coverage_partitions_functions` —
  scalar_range + uncovered == functions на валидной программе.
- `p1_stats_cfg_terms_count_cfg_graph_blocks` — `cfg_terms` равен числу
  блоков валидного CfgGraph после мутации.

## Оставшиеся пробелы после батча 2

- CFG-термы с `cfg_terms > 0` в safety-бенче: все три fixture прямолинейны
  (stats_cfg_terms = 0) — нужен CFG-fixture в бенче (вне зон трека P6/P7).
- Нет единого параметризованного корпуса «одна программа — таблица мутаций»:
  существующий стиль — отдельные тесты с клонами, батчи 1–2 ему следуют.
- `verify_target` default-budget циклы (target pending-work при default
  лимитах) не имеют мутационных тестов: недостижимы малыми мутациями.
