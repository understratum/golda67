# Recursive snapshot memory contracts

Дата: 2026-11-28. Продолжение `sir_memory_contracts`; весь P4 ещё не завершён.

Дополнение: recursive keys теперь учитывают active owner generations и canonical
immutable aggregate-field values; distinct consuming owner inputs не объединяются
в один external object. Nominal SRET, local/by-value field replay, shared reference
encoding и непокрытый general relational scope:
[TYPED_AGGREGATE_OWNER_CONTRACTS.md](TYPED_AGGREGATE_OWNER_CONTRACTS.md).

## Вместо проверки одного имени функции

Раньше любой повтор имени в active stack переходил к full-input precondition.
Теперь ключ вызова содержит:

- точную функцию текущего immutable contract directory;
- все actual `Argument` snapshots: descriptor/object/generation/offset/extent,
  readonly, numeric constant, length token и unproved-address marker;
- точный object-keyed input initialized-byte bitmap.

Разные aliases, offsets, guards или byte masks не являются одной invocation.
Конкретная убывающая рекурсия раскрывается до base case в пределах общих
work/depth/state budgets. Взаимная рекурсия обрабатывается тем же механизмом.

## Индуктивное закрытие совпавшего контекста

Если совпал **весь** active invocation key, edge использует консервативный
инвариант: никаких новых initialized bytes и никакой pointer/number return
identity. Это не оптимистичный all-written summary.

Обоснование — safety всех конечных execution prefixes, а не termination:
новая invocation стартует с теми же actual values и initialized bytes, что и
уже проверяемая. Её body reads проверяются на converged incoming states
соответствующего enclosing frame. Recursive edge не добавляет postcondition,
которую сам должен был бы доказать. Return с неизвестным результатом не может
выбрать удобную ветвь или породить pointer provenance. Бесконечная рекурсия
не объявляется terminating и не используется для выдачи must-write facts.

Например, read-only recursion может требовать byte 0, не требуя unread tail.
Если каждая finite ступень пишет свой известный byte, конкретный base case
устанавливает объединённые write facts для caller. Но рекурсивный вызов без
явных writes не инициализирует ничего для следующего caller read.

## Ограниченная memoization без доверия inference

Результаты повторных invocation lookup сравниваются по фактическим данным,
не по одному хешу. Cache живёт только внутри одного replay текущей revision.
Не более 256 entries; их память включена в общий 32 MiB replay state budget,
поиск и comparisons списываются из shared work budget.

**Inference-only результат никогда не закрывает checked read obligation.**
Для checked вызова можно повторно использовать только checked entry с тем же
полным input key. Это устраняет exponential повторение двух проходов по
рекурсивному телу, не превращая unchecked prefix writes в proof.

Превышение 32 active frames применяет прежний full-input/no-new-writes fallback.
Work/state exhaustion — E0901, не успешное доказательство. Unsupported body
syntax сохраняет transactional fallback: speculative prefix effects не выходят
в caller. Root/sibling evaluation-order ограничения не ослаблены.

## Связь с optimizer

O1 заменяет decrement на `Lea`. Replay теперь независимо переносит точные
wrapping numeric LEA значения, не наследуя pointer identity из numeric operands.
Pointer LEA требует checked nonnegative/aligned offset внутри descriptor extent;
неизвестные/overflowing offsets не получают адресный сертификат. Без этого
правила новый корректный recursive writer терял byte proof после O1.

## Проверки

В `tests/interprocedural_byte_contract_tests.rs` теперь 34 tests, включая 6 новых:

- точный recursive read footprint и missing-byte rejection;
- finite guarded recursion с disjoint writes и непрочитанным соседним byte;
- distinct recursive actual aliases, которые нельзя объединять по имени;
- depth fallback без speculative writes;
- **768** independent Rust boolean-byte schedule comparisons;
- mutually recursive read-only contexts с unread tail.

Native regression дополнен recursive writer: Linux x86-64 O0..O3, baseline,
exit 42; uninitialized trailing byte не читается. Остальные tests сохраняют
проверки snapshots, readonly, weak may-alias writes, unsupported suffix rollback,
CFG/tail paths и revision invalidation.

Полный текущий debug и release suite: **459 tests** в каждом профиле, без warnings.
Release log: `tmp_bench/p4_recursive_release_final.log`.

## Оставшиеся границы

Это exact-context induction с консервативным recursive postcondition, не общий
relational greatest-fixed-point solver. Рекурсивные результаты с зависимыми
pointer returns и must-writes, выводимыми только из termination/base-case
рассуждения, могут консервативно отвергаться. Aggregate/owner body operations,
erased ABI pointee schemas и interprocedural payload/generation relations всё
ещё требуют следующих P4 шагов. Ни memoization, ни зелёный finite corpus не
переименовывают эти свойства в доказанные.

Итоговая проверка: `p4_recursive_release_final.log` и повторный
`p4_recursive_release_confirmation.log` — по 459 tests; все 17 examples check,
пример 17 native O0..O3, LL(1) zero conflicts и 3 Python harness tests зелёные.
Коммит/push не выполнялись; performance/RSS A/B не заявляется.
