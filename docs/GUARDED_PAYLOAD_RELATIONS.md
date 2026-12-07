# P4 1–2: guarded payload / generations / nominal output continuation

Дата: 2026-11-28. Это описание текущих transfer rules и regression checks,
**не заявление о полном завершении выбранных блоков 1–2**.
Nested owned aggregates, общая нормализация порядка side effects и финальный
независимый memory/ABI audit остаются работой в исходном scope.

## Представление

- `sir_memory_contracts::Argument`: checked physical descriptor, numeric/length
  snapshot, immutable aggregate snapshot ID, actual object origins, loans/shared,
  invalidation и отдельная nominal stack capability. Nominal stack identity
  **не кодируется фиктивным указателем на global object**.
- Provenance длины отделён от provenance адреса: `length_objects`,
  `length_loans`, `length_shared` и признак dirty metadata проходят через
  lifetime↔replay bridge. Header allocation size и slice count могут хранить loan;
  простое получение числа длины не должно его стирать. При этом сохранённая
  scalar length не обязана заимствовать контейнер после его освобождения.
- `sir_loan_memory::Memory`: may payload per object/per aligned word,
  writeback flags, lazy dynamic heap, nominal stack backing, fresh-object pool,
  may-live и renewal effects. Definite bytes хранятся отдельно в `Facts`.
- Exclusive typed field store заменяет точный word. Ordinary/ambiguous stores
  объединяют may payloads. CFG payload joins — union; definite bytes — intersection.
  Несовпадающие dynamic shapes теряют precise words, но не summary payload.
- Stack backing, имеющийся только у одного predecessor, становится invalid
  **при любом порядке** объединения predecessors. При разных word counts оба
  направления теряют exact lanes, сохраняя may-summary всех отброшенных слов.
  Общий `Cell::join` используется для physical cells и nominal stack.
- CFG edges, `Select` и неизвестный RHS `and/or` используют единый frame merge:
  payload memory, local backing directory, locals, bytes и generations сливаются
  вместе. Нельзя сохранить память только первой expression-ветки.

Локальные аргументы для полярностей join, shape forgetting, may-free и
условий SRET erasure: [MEMORY_FRAME_JOIN_INVARIANTS.md](MEMORY_FRAME_JOIN_INVARIANTS.md).

## Рекурсивные relations

Completion cache keyed по полному input invocation и отделяет inference receipt
от checked receipt. Смена heap contents, generations, bytes, guards или actual
aliases не переиспользует чужое доказательство.

Recursive relation отдельно допускает alpha-renaming **write-only SRET backing**.
Остальные input objects и reachable payloads сохраняются в ключе; итоговые fields
переносятся обратно на actual output backing. Erasure разрешён только для
pairwise-exclusive outputs, не достижимых из остальных input payloads. Aliased
SRET outputs и output/input aliases сохраняют полный invocation key: порядок
записей в общий backing нельзя устранить alpha-renaming. Это sound restriction,
не полная generalization произвольной recursive alias relation.
Total-field и lane-pair
postconditions SRET независимо проверяет основной lifetime/type gate.

Неизвестный recursive return начинается с **unreachable return bottom**, а не с
возвращающегося «пустого чистого значения». Возвращающиеся executions расширяют
may payloads и пересекают byte postconditions. Это, в частности, сохраняет
per-word payload allocating base case: вымышленная пустая ветка больше не стирает
его shape. Prefix reads до non-returning recursive edge всё равно проверяются.

Solve/check повторяется до стабильности receipts. Изменение relation во время
checked replay вызывает новый solve/check, а не публикует устаревший receipt.
Depth/work/state exhaustion не является proof: требуется применимый
консервативный fallback либо диагностика. Имеются явные конечные budgets;
произвольная changing-context recursion не объявляется полностью поддержанной.

## Allocations и retirement

Fresh `AllocBuf`/`DmaAlloc` в replay получают отдельные объекты из caller pool,
zero-initialized bytes и lazy per-word payload. Header size provenance хранится
в descriptor value metadata отдельно от zero payload words.

Retirement/recycling инвалидирует старые aliases до выдачи нового descriptor.
Interned aggregate snapshots не изменяются на месте: для affected locals строятся
новые snapshots с invalid только у затронутых полей. Независимое scalar field
остаётся читаемым. Это защищает cache keys и не оживляет старый field borrow при
повторном использовании object ID.

Renewal — эффект **конкретного invocation**, не только исторический sticky bit:
второе recycling одного ID тоже инвалидирует aliases, созданные после первого.
Внешнему caller передаётся объединение renewal events. Recursive returning
allocation effects включают fresh-object payload, active generation и byte facts.
May-live и must-generation различаются при free через may-alias: generation
консервативно теряется у всех возможных targets, но только singleton target
доказывает освобождение конкретного pool object. Остальные возможно живые
allocations не могут выдаваться повторно. Recursive application изменяет may-live
только внутри effects mask, сохраняя чужие caller allocations.

Nominal storage path keys заимствуют stable program symbols, вместо многократного
копирования callee names; память ключей и local backing directories входит в
replay budget. Budget failure по-прежнему не засчитывается как proof.

Fallback рекурсивно собирает field payloads входных aggregate snapshots,
консервативно сохраняет metadata loans и retirement effects. Это не precise
summary произвольного allocator/aggregate helper и не основание считать scope
полностью реализованным.

## Evaluation regions frontend → optimizer → machine

Aggregate/SRET preludes больше не могут безусловно выходить из RHS `and/or`
или веток expression `if`. Для них создаются явные guarded SIR statements;
предыдущее значение LHS фиксируется до входа в RHS region. Condition preludes
`while` выполняются перед каждым test, включая `continue` backedges.

Если более поздний operand/argument/constructor field создаёт pending prelude,
предыдущие value operands snapshot-ятся **до** него. Учитываются binary operators,
user/generic/method/ADT argument collectors, numeric и memory intrinsics, source
field order (не HashMap/nominal packing order), array literal elements и index
bases. Inline array base материализуется, а не теряется при выделении нового slot.
Это не отменяет отдельные lifetime gates для order-dependent owner consumption.

`get_or`/`buf_read` сохраняют lazy fallback region: fallback SRET prelude
помещается только в out-of-bounds branch; target/index не вычисляются повторно.
Inline `get_or` array теперь имеет реальный backing, а не default slot zero.
Memory intrinsic sequencing сохраняет identity именованного array target (это
адрес, не by-value copy); scalar arguments фиксируются до более позднего prelude.
Snapshot inline array constructor согласует его storage slot с новым local.

Indexed assignment фиксирует index до effectful RHS. Compound assignment
вычисляет effectful index один раз и фиксирует старое scalar/field/element
значение до RHS effects. Правило применяется к arrays, slices и struct fields;
field compound operator больше не теряется. Pure expressions сохраняют прежнюю
форму, чтобы не ломать deforestation и другие structural optimizations.

Новые snapshots выявили старые неполные optimizer traversals. SROA теперь
исчерпывающе переписывает expression children, включая escaping constructor
fields, и обрабатывает оставшиеся statement carriers. SSA single-use forwarding
подставляет constructor/array fields и дополнительные scalar carriers; удаляет
initializer только после проверки отсутствия оставшегося read target slot в
candidate statement. Обязательные проверки после фаз сохранены.

Это исправляет перечисленные конкретные evaluation regions; общая нормализация
всех source/intrinsic side effects и произвольная sibling commutation theorem
по-прежнему не объявляется завершённой.

## Numeric changing-context continuation и concrete oracle

Добавлен `numeric_context` перед interprocedural replay. У прежней границы
unfolding (31 active frames) меняющиеся scalar numbers обобщаются в unknown
**только** при
равенстве остальных projected invocation facts. Обобщённый вызов заново
исполняется и проходит solve/check; concrete guard не объявляется равным
другому concrete guard. Shallow contexts до этой границы остаются exact:
отдельный regression не позволяет early widening добавить недостижимый
negative-counter read в безопасных depths 1/7/16/24.
Сохраняются scalar provenance/metadata loans,
descriptors, aliases, byte facts, generations и payload memory. Aliasing SRET
по-прежнему не стирается alpha projection.

Это снимает конкретную depth-32 потерю точных SRET origins у numeric countdown:
regression с depths 7/31/32/33/40/1000 сохраняет выбранный source object, позволяет
retire неиспользованный source и отвергает retire фактического source.
До изменения этот regression реально отклонял положительный случай:
`tmp_bench/recursive_scalar_generalization_sret_before.log`.

Старый test `recursion_depth_fallback_does_not_publish_speculative_writes`
ожидал rejection безопасного recursive writer из-за ограничения unfolding.
Теперь он заменён на `generalized_numeric_recursion_proves_only_actual_returning_writes`:
возвращающаяся обязательная запись принимается, но sibling byte, prefix
read-before-recursion и base-case conditional write остаются отрицательными.
Это расширение доказанной transfer semantics, не отключение byte-init gate.

Новая независимая executable memory/aggregate модель:
[CONCRETE_MEMORY_ORACLE.md](CONCRETE_MEMORY_ORACLE.md),
`src/memory_oracle.rs`. Основные native effect-order и physical-ABI corpora теперь
сначала требуют её полного successful результата. Unsupported/fuel/state-limit
не засчитываются. Она не вызывает verifier facts, ABI layout helpers или legacy
trust interpreter. Это независимый oracle для реализованных concrete cases,
**не полная независимая проверка произвольной программы**.

## Проверки текущего continuation

Текущие полные debug и release: **563 tests каждый**, без failures/ignored.
`tmp_bench/memory_oracle_generalization_debug_final2.log`,
`tmp_bench/memory_oracle_generalization_release_final2.log`.
Оба прогона завершились exit 0; hashes текущего source:
`tmp_bench/memory_oracle_generalization_source.sha256`.
Предыдущий release process остановлен перед изменением границы numeric widening;
он не является verification receipt для текущего source.
Предыдущий завершённый continuation: **547 debug + 547 release**,
`tmp_bench/address_sequence_debug_final.log`,
`tmp_bench/address_sequence_release_final.log`.
Подтверждённая предыдущая точка до нынешнего memory-lattice/address continuation:
**540 debug + 540 release tests**, `tmp_bench/aggregate_order_debug_final2.log`
и `tmp_bench/aggregate_order_release_final.log`.
Промежуточный `memory_lattice_release_final.log` не является green receipt:
он собрал прежнюю библиотеку и добавленные во время сборки новые assignment
regressions, которые воспроизвели старый native результат 40 вместо 42. Нынешний
release запущен заново после завершения всех source/test изменений.
Логи предыдущих continuations исторические; каталоги toolchain/target/tmp_bench
не являются source artifacts и могут не сохраняться при переносе sandbox.
Сохраняется warning Rust 1.100 о deprecated `Atomic::fetch_update` в dependent
kernel; отсутствие warnings для текущей toolchain не заявляется.

Ключевые suites и независимые ожидания:

- `interprocedural_owner_field_tests`: 24 tests; guarded word readers/writers,
  fresh allocations, stale reuse, mutual recursion cache regression, recursive
  allocator known depths и unknown guard, field-isolated allocated payload.
- `typed_sret_contract_tests`: 27 tests; exact guarded origins, intermediate
  nominal backing, recursive alpha-renamed output origins и edit/dependency
  invalidation для callee-origin/schema receipts (включая raw emitter gate),
  numeric changing-context recurrence за прежним unfolding depth.
- `interprocedural_byte_contract_tests`: 45 tests; unknown allocation extent
  read fallback arm, inductive returning recursive writes, read-before-call в
  non-returning recursion и прежние byte/alias/CFG schedules.
- `indirect_loan_tests`: 34 tests; resource-derived header/count metadata,
  metadata pack/subview/helper projection, container retirement, source
  retirement и depth fallback 1/7/31/33/40.
- Unit oracle: **5184** четырёхшаговых word schedules сравниваются с отдельной
  boolean Rust machine (две alias layouts, strong/weak stores), а не с compiler
  transfer functions. Отдельно проверяются sticky retirement и symmetric
  nominal backing joins.
- Дополнительно: 125 shape triples проверяют commutativity/associativity/
  idempotence cell/stack joins; free may-alias compares с отдельным concrete
  selection union для четырёх objects; expression branch reversal и recursive
  SRET alias projection regressions. Последние два tests действительно падают
  при временном восстановлении прежних transfer rules:
  `tmp_bench/before_expression_branches_merge_nominal_backing_in_both_orders.log`,
  `tmp_bench/before_recursive_output_projection_preserves_alias_relations.log`.
- Byte fact `project`/`apply` проверяются на independent object-byte expectations,
  включая соседние объекты в одном u64 mask word.
- `aggregate_effect_order_tests`: 8 tests с native O0/O1/O2/O3 checks:
  short-circuit/select guards, repeated while condition, шесть operand/packing
  snapshot paths, lazy owner/array fallback при indices -1/0/2 и
  SROA/SSA constructor dependencies; address/index/compound captures arrays и
  slices, struct field compound assignment и memory intrinsic sequencing.
  Ожидаемые результаты вычислены независимо
  от emitted IR (exit 42). До исправлений native conditional выдавал 45,
  operand case — 43, while condition не проходил init gate.
- Native Linux x86-64 O0/O1/O2/O3: recursive allocating helper + guarded owner
  transfer, ожидаемый exit 42. Это дополнительный finite execution check,
  не general backend equivalence.

Изолированный regression `immutable_field_snapshots_do_not_revive_after_object_recycling`
до исправления действительно падал (`tmp_bench/snapshot_retirement_before.log`),
после исправления проходит для direct recycling и nested helper recycling с
отдельной положительной проверкой unaffected field.

## Открытый scope, который этим документом не сужается

1. General nested owned aggregates/returns и per-field linear ownership.
2. Общий side-effect sibling order: сейчас unsafe speculation отклоняется;
   это sound gate, но не реализация всех безопасных source expressions.
3. Общие changing-context recursive relations за пределами exact/alpha и новой
   numeric generalization: changing heap/allocation/aggregate schemas по-прежнему
   могут требовать fallback/diagnostic. Budgets не считаются поддержкой всех случаев.
4. Полное покрытие memory/ABI независимыми oracles и phase/dependency/invalidation
   audit всех новых facts. Concrete memory oracle теперь существует и обязателен
   в новых/расширенных regression corpora, но поддерживает не все SIR operations.
   Finite schedules и native examples не заменяют оставшееся покрытие.

Все 17 source examples проходят текущий debug CLI `check -O3`;
`tmp_bench/memory_oracle_generalization_examples_final.log`. LL(1): 127 nonterminals, 346 productions,
1412 predictive cells, 0 conflicts. Python benchmark harness: 3 tests green.
Scalar capsule `Unsupported`/inconclusive в этих примерах не засчитан как proof.

Refinements и general backend equivalence остаются отдельными блоками P4.
Обязательные gates не отключены; self-hosting gate этим continuation не открыт.
