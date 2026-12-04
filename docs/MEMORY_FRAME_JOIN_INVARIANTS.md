# P4 1–2: локальные invariants слияния replay state

Дата: 2026-11-28. Реализация: `sir_loan_memory.rs`,
`sir_memory_contracts.rs`, bridge в `sir_lifetime.rs`.
Это аргументы для перечисленных transfer rules, **не сертификат полного P4**.
Открытый исходный scope: [GUARDED_PAYLOAD_RELATIONS.md](GUARDED_PAYLOAD_RELATIONS.md).

## 1. Разные полярности состояния

Для множества достижимых concrete executions:

- payload origins, loans, invalidation, may-live и renewal events — объединения;
- definitely initialized bytes и active generation capabilities — пересечения;
- точное число/descriptor/word table сохраняется только при согласии входов;
- unreachable execution не вносит возвращающийся пустой heap.

Поэтому один лишь `bytes.intersect` в `Select` недостаточен. Память и directory
адресованных locals также должны отражать обе достижимые ветки. `merge_frame`
используется и для CFG, и для expression regions. При известном condition
вычисляется только выбранная ветка; при неизвестном short-circuit condition
состояние RHS объединяется с состоянием без RHS.

Nominal backing ID определяется программным call path и local slot, а не
порядком обхода ветвей. Разные IDs одного local на merge — нарушение этого
invariant, а не основание выбрать последний ID.

## 2. Cell shape

Cell состоит из may-summary и необязательной точной word table. Summary не
является доказательством initializedness конкретного поля.

Если обе таблицы имеют одинаковую длину, word payloads объединяются покомпонентно.
При несовпадении длины таблица забывается **с обеих сторон**; summary получает
объединение обеих summaries и каждого отбрасываемого word. Нельзя оставить
префикс таблицы первого predecessor: его длина тогда зависит от queue order.

Для совместимых `Argument::join` это даёт:

- commutativity: симметричны и выбор shape, и union payloads;
- idempotence: shape и каждый payload при повторном входе не меняются;
- associativity: если все lengths равны, применяется покомпонентный join;
  иначе результат без exact table содержит union всех summaries/words независимо
  от того, какая пара первой обнаружила различие lengths.

Nominal backing, отсутствующий у одного predecessor, не definitely initialized.
Все его words и summary получают invalid marker. Это симметричное правило
применяется до join общих backing IDs. Сильная последующая запись восстанавливает
только действительно перезаписанное поле, не соседей.

Эти локальные свойства не доказывают корректность произвольного caller, который
неправильно создал summary, descriptor или physical layout.

## 3. May-free не является must-free

Пусть runtime free выбирает один object из множества `T`, а `L` — множество
возможно живых allocations. При `|T| = 1` конкретный target исключается из `L`.
При `|T| > 1` каждый target остаётся живым хотя бы при альтернативном выборе:
union результатов `L \\ {t}` по `t ∈ T` равен `L`, если все targets были живы.
Поэтому ambiguous free не очищает весь may-live mask.

Одновременно старые capabilities каждого возможного target перестают быть
**definitely** active: generations пересекают `!T`, а may-loan aliases получают
консервативную invalidation. Разная полярность здесь намеренная.

Recursive effect application заменяет may-live только внутри выбранного effects
mask. Оно не имеет права стирать allocation caller, не входивший в relation.
Renewal отсчитывается отдельно для каждого invocation и передаётся наружу как
union событий; исторический sticky bit не заменяет новое событие reuse.

## 4. Alpha-renaming SRET

Удаление actual output identity из recursive key допустимо лишь при сохранении
наблюдаемого поведения:

1. Nominal SRET capability допускает только typed writes/forwarding, не чтение
   старого output содержимого или числовое наблюдение адреса.
2. Total-field и lane-pair postconditions отдельно проверяются на каждом
   возвращающемся callee path.
3. Output destinations попарно не alias и не достижимы из остальных input
   origins/metadata/heap payloads.
4. Output fields relation переносится на actual destination caller; unrelated
   byte/generation/payload facts сохраняются.

Текущая projection проверяет exclusivity и при отсутствии доказательства
сохраняет полный invocation, вместо стирания alias relation. Два output
parameters, указывающих в общий backing, нельзя считать независимыми: их записи
влияют на last-write result. Output/input aliases также наблюдаемы.

Консервативное сохранение полного key может не замкнуть changing-context
recurrence. Это не доказывает полноту реализации: применимость fallback и
replay budgets остаются отдельными ограничениями.

## 5. Numeric context abstraction перед recursive closure

Near-depth numeric generalization не расширяет определение concrete context
equality. Вместо этого строится новый invocation: у изменившихся integer/bool/
enum scalar arguments снимается только `number`. Если остальные facts совпадают
(с учётом допустимой SRET alpha projection), этот invocation содержит исходный
вызов как частный случай. Его body заново проходит inference и checked replay.

Применение ранее вычисленного результата другого concrete counter запрещено.
Старые completion receipts keyed по actual input, а generalization создаёт
отдельный key. При unknown guard рассматриваются все достижимые abstract arms;
результат returning recursion по-прежнему начинается с unreachable bottom.

Обоснование локального шага:

1. Удаление одного exact-number fact расширяет concretization; descriptor,
   provenance, metadata/length loans, invalidity и aggregate identity не меняются.
2. Только independently checked effects расширенного input могут применяться
   к исходному input. Совпадение номеров не заменяет проверку prefix reads.
3. May effects объединяются, must effects пересекаются. Base-case optional
   store не становится definite только потому, что есть recursive edge.
4. Изменившиеся heap payloads, active generations, object aliases, bytes,
   may-live и renewal events блокируют это обобщение. Unit regression меняет
   каждый из этих компонентов отдельно.

Чтобы не вводить заведомо недостижимые numeric guards в короткие вызовы,
обобщение запускается только при 31 active frames — у старой unfolding границы.
Exact shallow inputs сохраняются; regression с negative-counter-only read
проверяет depths 1/7/16/24. Это мера сохранения точности, а не доказательство
полноты всех changing-context executions.

Если descriptor/heap/aggregate context действительно меняется, numeric abstraction
не превращает его в эквивалентный. Применимость общего relational invariant и
fallback по-прежнему остаётся незавершённым scope; fuel/budget exhaustion не proof.

## Проверки и границы

- 125 triples lengths проверяют локальные algebraic identities для physical и
  nominal cells; missing-predecessor проверяется в обоих направлениях.
- Четырёхобъектная concrete-selection модель проверяет may-free правило,
  не вызывая compiler transfer functions для вычисления ожидаемого результата.
- Перестановка `Select` arms проверяет наличие обеих nominal backing entries.
- Alias/non-alias SRET invocations проверяют допустимость projection; прежние
  реализации двух последних правил действительно не проходят regressions.
- Native assignment/intrinsic regressions проверяются на O0/O1/O2/O3;
  исходные результаты и логи приведены в основном continuation document.

Конечные тесты дополняют локальные аргументы, но не подменяют полный independent
memory/ABI oracle, proof каждого lowering или поддержку nested linear aggregates.
