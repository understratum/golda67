# Аудит phase / invalidation gates

Дата: 2026-11-28. Это аудит точек входа и повторного использования facts,
не утверждение о завершении всего P4 или полноте проверяемых инвариантов.

## Публикация и границы

| Вход / фаза | Обязательная проверка |
|---|---|
| `compile_source_with_symbols/options`, test-mode compile | frontend → tiers с validation → immutable revision/borrowed seal → target seal → соответствующий emitter |
| `compile_to_sir_with_tier[_and_report]` | Полный logical gate до и после optimizer |
| Tiers O0 | Полный входной gate; O0 не отключает safety checks |
| Tiers O1..O3 | Полный gate перед pipeline, после auto-Futamura, SROA, supercompile, whole-program, parallel per-function reassembly, PGO/layout и финальный gate |
| `VerifiedProgram::new`, `VerifiedRevision::new` | Полная `verify_program_with_stats` текущего immutable environment |
| `EditTransaction::program_mut` → `commit` | Whole-environment invalidation, полная проверка кандидата; failed commit не меняет baseline |
| x86 raw binary APIs, включая diagnostic mode | `VerifiedProgram::new` → `.for_target` → `emit_verified` |
| ARM/RV raw APIs | Тот же logical + target seal; неподдержанный subset отклоняется до emission |
| Любой `emit_verified` | Target привязан к seal; проверяется соответствие emitter. x86 FMA имеет software fallback, CPU gate больше не отклоняет baseline FMA |
| `try_disassemble_program` | Полный logical + target seal **до** кодогенерации |
| Legacy `disassemble_program -> String` | Делегирует checked API; при ошибке возвращает diagnostic text, не машинную программу |
| `measure_function_code_size` | Полный logical + target seal; invalid input → None, не code size |

Последние два inspection пути раньше могли запускать codegen без полного
logical gate. Это исправлено; библиотечный source disassembler теперь
распространяет `Diagnostic` через checked Result API.

## Зависимости facts

- Раскладки типов, номинальные каталоги и structural/type validation строятся
  до interprocedural effects. `is_pure` не заменяет проверку текущего тела.
- Guarded memory contracts и loan summaries строятся из того же текущего
  environment; byte facts и generation snapshots принадлежат конкретному
  analysis state, не глобальному memo по имени функции.
- Полный initializer/lifetime CFG, regions и range gate вызываются заново
  для каждой принимаемой revision. Uncovered range functions явно считаются;
  этот аудит не превращает их в проверенные refinement obligations.
- Receipt держит shared borrow либо Arc конкретного immutable SIR. Arbitrary
  `&mut` API никогда не сохраняет receipt. Equal content не делает revision
  идентичной; FuncId/LocalId проверяют revision и owner.
- Per-function optimization cache не публикует validation receipt: результат
  после reassembly снова проходит whole-program gate вместе с актуальными
  callee bodies/layouts/strings. Хеш не используется вместо этой проверки.
- Translation capsules хранят owned prepared snapshots. Изменение исходного
  SIR не меняет ранее captured program; error/unsupported/fuel не дают Agree.

## Regression corpus

`tests/safety_tests.rs::raw_disassembly_and_code_size_cannot_bypass_mandatory_validation`
проверяет invalid slots, uninitialized reads, signature/local type mismatch,
malformed intrinsic arity и нулевой делитель на всех трёх inspection входах.
Положительные control cases проверяют обычный disassembly и code size.

Остальные revision/dependency regressions находятся в `revision_tests`,
`interprocedural_byte_contract_tests`, `indirect_byte_mask_tests`,
`range_contract_tests` и `fp_contract_tests`; compile-fail doctests проверяют
невозможность изменить SIR через живой borrowed seal.

## Что этот аудит НЕ закрывает

Общие typed erased/aggregate descriptors, recursive guarded summaries,
interprocedural generation relations и aggregate/indirect refinements всё ещё
имеют ограничения, указанные в [P4_COMPLETION_GATES.md](P4_COMPLETION_GATES.md).
Повторный запуск неполной модели не превращает её в полную. Никакой phase gate
не отключён ради скорости; новые performance/RSS A/B числа не заявляются.
