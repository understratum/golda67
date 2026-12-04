# Typed aggregate ABI/SRET и межпроцедурные owner/field snapshots

Дата: 2026-11-28. Реализация выбранных пунктов 1–2 P4, проверенная точка.
**Это не объявление полного P4 или всего исходного scope пунктов 1–2 завершённым.**
Непокрытые случаи перечислены в конце; они не превращаются в proof через fallback.

Актуальное продолжение с guarded field/heap replay, recursive returning
relations, fresh allocations, nominal local backing и typed length metadata:
[GUARDED_PAYLOAD_RELATIONS.md](GUARDED_PAYLOAD_RELATIONS.md).
Разделы с 508 tests и перечень прежних ограничений ниже — **история предыдущего
increment**, а не актуальное утверждение об отсутствии allocator/replay support.

## 1. Сквозная схема агрегата

- Hidden output имеет внутренний nominal `Type::Sret(name)`, а backing storage —
  `Type::Struct(name)`, не безымянный массив integer words.
- `SretBorrow` требует stable local с точной nominal схемой. `SretStore {field}`
  проверяет объявленный тип поля, границы payload, writable storage и generation.
  Capability нельзя переназначить, положить в массив/поле или вернуть как scalar.
- Immutable view fields flatten в соседние `AbiWord {view,lane:0/1}`. Layout
  checker требует одинаковую схему обеих lanes, правильный порядок и соседство.
  Integer/FP/bool поля не теряют свой тип при передаче/возврате.
- Structural/logical checker, lifetime/byte checker, physical ABI checker и
  target gate работают независимо. Физический register class не доказывает
  logical compatibility. x86 lowering адресует nominal storage и типизированные
  physical words; optimizer учитывает SRET-store как mutation.
- Несколько SRET actual outputs обязаны иметь disjoint backing objects:
  отдельные postconditions callee не доказывают корректность перемежающихся
  stores при aliasing двух outputs. Такой вызов отвергается до fallback.
- Caller entry lanes, StructLit, aggregate copies и returning outputs проверяют
  pointer/length relation. Numeric extent либо ограничен actual capacity, либо
  нужен тот же проверенный length snapshot. Независимые unknown lanes не pair.
- Canonical `(0,0)` допустим для неактивного ADT payload, но не является
  сертификатом ненулевого referent. `SharedRead` требует один полный scalar,
  правильный encoding и живые initialized bytes. Пустые nominal outputs имеют
  нулевой logical payload, даже если frame резервирует один machine slot.

Erased `Fat` и неизвестные logical lanes ещё существуют в lowered IR. Они не
доказывают descriptor validity: обязательный lifetime pass проверяет происхождение,
extent, encoding и pairing на storage/call/read boundaries. Обычный `int` parameter
не получает origin `external` только из-за своего register representation.

## 2. Field/word-sensitive lifetime и память

### Loan plans

`src/sir_param_contracts.rs` строит bounded plans из actual bodies, не `is_pure`.
В них отдельны field projection/store и owner-word load/store. Aggregate locals и
by-value struct parameters используют immutable field-value snapshots: store в
исходник не меняет предыдущую копию; проекция не смешивает соседние loans.
Acyclic helper composition remap-ит IDs, не переносит чужие local slot numbers.

Typed exclusive field overwrite заменяет факт конкретного поля. Raw/owner word
write сохраняет may-loans; неизвестные index/width/alias дают weak whole-memory
fallback. Наличие loan plan само по себе не даёт numeric/extent certificate.
Conditional indirect memory plans не исполняются спекулятивно с обеих ветвей.

### Guarded byte/descriptor replay

`src/sir_memory_contracts.rs` поддерживает:

- scalar/view и consuming owner inputs, move/return/free и DMA transitions;
- точные absolute byte offsets для reads/writes/subslices;
- immutable interned nominal field snapshots для StructLit, FieldLoad,
  FieldAssign, aggregate copies и by-value struct actual arguments;
- structured CFG/loop/tail edges, numeric guards и bounded exact-context recursion;
- distinct owner identities, generation retirement и generation-aware completion
  cache; checked receipts не заменяются inference-only receipts.

Snapshot IDs внутренние для одного replay. Cache/active keys включают canonical
aggregate values вместе с argument descriptors, числами, length tokens, byte
masks и active generations. State/cache/aggregate storage совместно ограничены
32 MiB; snapshot — не более 4096 fields, arena — не более 4096 entries, cache —
не более 256 entries, active call depth — 32. Field interning и merges расходуют
общий work budget. Budget exhaustion — диагностика, не успешный пустой summary.

Unsupported replay транзакционен: его частичные byte/generation effects не
публикуются. Conservative fallback требует full-input initialization и не
изобретает writes, allocation identity или return-origin equality. При recursive
closure совпадение имени недостаточно: сравнивается полный invocation snapshot;
edge не добавляет новых must-written bytes. Consumed-owner generations не
воскрешаются из memo. Неизвестная длина после merge не позволяет считать
минимальную capacity полным объёмом чтения.

### Shared `&T`

Encoding referent сохраняется в descriptor, в том числе через aggregate lanes и
SRET. Оpaque heap word не является сертификатом корректного `&bool`/`&T`.
Immutable reference замораживает referent до последнего live use, в том числе
после копии, helper return и recursive aggregate output. SRET пишет backing words,
а не referents старых полей. Readonly inputs не считаются write targets только
из-за того, что callee пишет отдельный output: readonly descriptors тела callee
проверяются независимо. Другой writable alias того же объекта всё ещё учитывается.

## 3. Исторические проверки и независимые ожидания (508-test increment)

Актуальный suite: **508 Rust tests в debug и release**, без failures/warnings.
Полный release дополнительно повторён: ещё **508/508**. Логи:
`tmp_bench/typed_aggregate_owner_debug.log`,
`tmp_bench/typed_aggregate_owner_release_final.log`,
`tmp_bench/typed_aggregate_owner_release_confirmation.log`.

- `typed_sret_contract_tests`: 22 tests. Forged schemas/storage/encoding/pairs,
  missing output writes, zero payload, unsupported targets, sibling-order gate,
  explicit typed return requirement, erased reference corruption и null referent.
- `interprocedural_owner_field_tests`: 14 tests. Per-word/subslice access,
  recursive move/free/rebinding, independent owner retirement, local/by-value
  aggregate projection и copy snapshots. Включены **256 schedules**, ожидаемые
  loans которых вычисляет отдельная Rust-модель двух words.
- `interprocedural_byte_contract_tests`: 42 tests, включая предшествующие
  **768 recursive schedules**, новые field/CFG/by-value cases и **128 schedules**
  с отдельной Rust last-store/copy моделью полей.
- **64 integer SRET programs**: trust interpreter сравнивается с отдельной Rust
  арифметикой ожидаемых значений, не с emitter model.
- Native Linux x86-64 O0/O1/O2/O3: recursive bool/float/string aggregate output
  с owner transfer и recursive aggregate output с `&int`; ожидаемый exit 42.
  Windows x86-64 имеет target checks, но здесь не native execution.
- Все 17 source examples проходят release `check`; example17 исполняется на
  O0/O1/O2/O3. Лог: `tmp_bench/typed_aggregate_examples_final.log`. LL(1): 127 nonterminals,
  346 productions, 1412 predictive cells, 0 conflicts. Python harness: 3 tests.

Это конечные regression/oracle corpora, не универсальная machine-equivalence
теорема. Trust interpreter не является полным независимым memory/reference oracle.

## 4. Исторический остаток на момент 508-test increment

1. Arbitrary guarded/recursive loan-effect fixed point не реализован: byte replay
   и straight-line field plans не заменяют полный field-sensitive relational
   solver. Unsupported conditional memory/alias cases требуют sound fallback
   либо отказа; их принятие не обещано.
2. General allocation/reallocation внутри replay не имеет fresh-generation
   summary. Такой replay явно unsupported и rollback-тестирован; fallback не
   доказывает precise результат allocator helper.
3. SRET fallback для view fields использует independently checked output schema
   и консервативное объединение origins, а не general field-by-field conditional
   return-origin theorem. Он может отвергать безопасные программы.
4. Обобщённые nested owned aggregates не поддержаны; nested aggregate storage
   требует дальнейшей схемы. Nested side-effecting constructors/calls не получают
   speculative memory proof от sibling evaluation order.
5. Полный независимый memory/ABI oracle и итоговый phase/invalidation audit
   остаются открыты. Refinements и general backend equivalence — отдельные
   последующие блоки P4, не результат текущих finite native tests.

Self-hosting gate не открыт. Compiler rewrite, отключение обязательных проверок
и новые заявления об ускорении/полном performance A/B не входят в этот increment.
