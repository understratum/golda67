# Concrete memory / aggregate ABI oracle

Дата: 2026-11-28. Реализация: `src/memory_oracle.rs`.

Это независимый исполняемый Rust oracle для memory/aggregate regression corpus.
**Это не универсальное доказательство P4 и не полное закрытие пунктов 1–2.**
Неподдержанные операции и исчерпание лимитов не засчитываются как agreement.

## Независимость

Oracle использует только SIR AST и имена intrinsics. Он не вызывает:

- `verify_program`, `sir_layout`, `sir_types` или physical ABI classifier;
- `sir_descriptors`, `sir_byte_masks`, lifetime/loan transfer functions;
- parameter contracts, recursive summaries или compiler effect analysis;
- старый `trust::eval_sir_program`, tree/bytecode scalar engines;
- emitter helpers для layout, parameter flattening, loads/stores или calls.

Поэтому ошибка compiler byte mask, word snapshot или packing classifier не
становится автоматически ожидаемым результатом oracle. Сравнение с native code
проходит отдельно, после полного выполнения oracle. В корпусах с ручным
ожидаемым значением проверяются все три стороны: независимое значение,
concrete interpreter и Linux x86-64 execution.

## Concrete state

Каждый object содержит собственный generation, live flag, отдельные
`Option<u8>` для initialized bytes и теги полных восьмибайтных capabilities.
Pointer содержит object identity, generation snapshot, absolute byte offset,
accessible extent, writable permission и известный element storage schema.

- Heap allocation создаёт новый объект с нулевыми bytes, не default memory
  summary. Allocation size проверяется с overflow/negative checks.
- Free завершает generation. Move owner в другую binding/call parameter
  обновляет generation и возвращает свежий owner capability. Старые borrowed
  snapshots остаются привязаны к прежнему generation.
- Frame storage умирает после завершения вызова. Сохранённый в scalar lane,
  aggregate field или heap payload pointer не превращается в global address.
- Partial reads capability fragments отклоняются. Partial writes стирают теги
  всех перекрытых machine words; байты при этом записываются отдельно.
- Packed arrays занимают именно physical element bytes: 1/2/4/8 для integer
  storage widths и 4 для f32. Struct scalar fields занимают полные eight-byte
  lanes. By-value calls создают отдельный parameter backing и сериализуют
  aggregate value, а не копируют pointer на caller array.
- Nominal SRET value содержит schema и actual destination pointer. Field writes
  проверяют schema/index; unwritten fields остаются uninitialized.
- Raw pointer/length packing не создаёт provenance из числового адреса, не
  расширяет accessible extent и не даёт writable permission readonly pointer.
- OwnedBuf, DMA buffer и in-flight DMA — разные concrete resource states.
  Double free, неправильный resource kind и live heap при выходе отклоняются.

Числовые refinements не проверяются этой моделью: две `int` annotations имеют
один machine storage schema. Это сознательная граница с отдельным P4 refinement
block, а не blanket compatibility между разными storage encodings.

## Control flow и outcomes

Поддержаны structured branches/loops, Switch, CfgGraph, user calls, self-tail
calls, aggregate/array constructors, fields, direct indexing и основные
allocation/view/SRET/shared-read memory intrinsics. `and/or`, Select и read
fallbacks вычисляют только выбранную ветку. Sibling operands обходятся в source
SIR order. Native comparison проверяет, сохранил ли этот порядок backend.

`execute` возвращает либо `Execution`, либо один из разных outcomes:

- `Invalid(reason)` — concrete memory/schema/lifetime fault;
- `Unsupported(operation)` — отсутствующая interpreter semantics;
- `FuelExhausted` — execution не завершился в заданный instruction budget;
- `ResourceLimit` — byte/frame/structural budget.

Defaults: 1,000,000 steps, 8 MiB concrete storage, requested 256 frames;
независимый host-safety cap ограничивает вложенные calls 128 frames. Tail calls
исполняются циклом, но накопленные object tombstones также учитываются в budget.
Эти ограничения не являются доказательством termination или поддержки всех
source programs. Системные I/O, vector execution, многие numeric intrinsics и
общая backend equivalence не объявляются покрытыми.

Oracle не заменяет статический immutable-shared/NLL freeze checker. Он проверяет
concrete permission/generation/access state, а не полноту borrow-liveness
анализа всех альтернативных executions.

## Подключение к проверкам

`tests/memory_oracle_tests.rs`: отдельные положительные и намеренно malformed
SIR cases, исполняемые **без помощи verifier**:

- initialized bytes на lengths 1/3/7/8/9/63/64/65/129, direct ↔ indirect access;
- stale/rebound/moved owner pointers в heap payloads;
- returned local-frame address, fake pointers, expanded views, fragments;
- nominal SRET schema и unwritten field, DMA state/kind, leak/double-free;
- storage encoding и immutable→mutable capability laundering;
- отдельные outcomes unsupported/fuel/state limit;
- packed u8/u16 arrays + bool/float/str struct + many call lanes;
- recursive SRET/view outputs и recursive owner transfers;
- guarded aggregate effects и byte helpers.

Положительные source cases проверяются на O0/O1/O2/O3 и native Linux x86-64.

`aggregate_effect_order_tests` теперь требует concrete oracle result 42 для
каждого native случая на всех четырёх tiers; unsupported не пропускается.
`physical_abi_contract_tests::native` требует полного oracle result перед
native checks, включая register/stack crossing matrix и tail aggregate swap.
`typed_sret_contract_tests` независимо исполняет поддержанные concrete depths
нового changing-context regression. Глубины за host cap не засчитываются как
executed oracle cases.

Finite corpus не доказывает произвольную memory relation и не расширяет compiler
поддержку nested owned aggregates. Актуальный остаток исходного scope:
[GUARDED_PAYLOAD_RELATIONS.md](GUARDED_PAYLOAD_RELATIONS.md).
