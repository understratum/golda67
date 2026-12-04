# Descriptors и indirect byte validity: реализованный шаг и оставшийся scope

Дата: 2026-11-28. **Полное требование ещё не закрыто.**

**Обновление:** object/generation/absolute-offset linkage и общие direct/indirect
byte masks уже реализованы: [OBJECT_GENERATIONS_AND_BYTE_MASKS.md](OBJECT_GENERATIONS_AND_BYTE_MASKS.md)
(**397 tests debug/release**). Ниже сохранена историческая точка 301 tests;
её утверждения об отсутствии indirect masks и full-init при создании array view
описывают ту предыдущую реализацию, а не текущую. Erased ABI/interprocedural
relations при этом остаются открытыми.
Этот документ не заменяет acceptance gates в [P4_COMPLETION_GATES.md](P4_COMPLETION_GATES.md).

## Что подключено к обязательной проверке

`sir_descriptors.rs` хранит оставшийся logical byte extent, число элементов,
stride, encoding, mutability и identity снимка длины. Это дополнительные facts
в существующем CFG/lifetime-анализе, а не новый необязательный lint. `sir_init`
передаёт layouts, strings и function signatures; mandatory verification на
phase boundaries использует те же transfer rules. Existing places/loans не
удалены и продолжают отслеживать object-level lifetime invalidation.

Проверяются известные descriptors для:

- array views и строковых литералов; полностью инициализированные logical bytes
  массива требуются существующей definite-init проверкой до создания view;
- AllocBuf/DmaAlloc и SliceFromBuf; неизвестные runtime размеры не превращаются
  в известные статические extents;
- raw projections, BlackBox, DMA phase moves, length projections и repacking;
- константных subslices и положительных константных byte offsets: offset не
  выходит за object extent и кратен stride, оставшаяся ёмкость уменьшается;
- bindings/assignments, typed call arguments, returns и self-tail arguments;
- SliceGet/SliceSum/SliceSet: width/encoding, signedness/bits, f32 и readonly;
- CFG merges: minimum гарантированного extent, intersection mutability,
  несовместимые encodings дают Conflict; разные length snapshots не сливаются
  в один сертификат.

FatPtrMake не может расширить известный logical extent до родительского
массива, heap reserve или frame padding. Dynamic length должна быть matching
length snapshot; numeric interval annotations доказательством не считаются.
Неизвестная арифметика над известным адресом не разрешает последующий pack/read/
write. Для числовых адресов без resolved object запрещён pack, кроме canonical
`null, 0`; этот пустой descriptor не позволяет последующее nonempty repack.
Это **не** универсальное исключение всех forged addresses через ABI/память.

На typed heap boundary qword reservation сужается до logical packed bytes.
Динамический heap view не может заявить элемент шире 8 bytes: конструктор
резервирует лишь один qword на элемент. String boundary также сужает extent
до числа bytes и делает descriptor readonly.

## Коррелированные pointer/length choices

Lowering Option/Result может строить две Select expressions: pointer и length.
Независимый merge этих величин давал ложное смешивание короткого pointer arm с
длиной другого arm. Bounded helper проверяет обе пары отдельно, только если
условия структурно одинаковы и состоят из разрешённых side-effect-free scalar
expressions. Он не исполняет и не спекулирует memory loads неактивного ADT arm.
128-step helper budget учитывается в общем verifier work budget; исчерпание
не выдаёт сертификат. Разные guards и переставленные небезопасные пары отклоняются.
Это не общий relational ABI/CFG solver.

Interprocedural loan plans намеренно **не** трактуются как descriptor plans:
их Join может означать арифметику или loan union, а не физическое pointer choice.
Результат такого плана не получает выдуманный descriptor или numeric snapshot.

## x86 runtime: выделение и границы

AllocBuf/DmaAlloc проверяют count, multiplication/addition, cursor и end до
записи header или публикации нового cursor. Неверный размер либо exhausted
arena завершают процесс через exit **103**. Arena BSS-relative:
`[0x1000, 0x800000)`, отдельно от MMIO shadow. DMA **data**, не header,
выровнены на 64 bytes; header расположен за 8 bytes до payload.

Allocator монотонный, адреса не переиспользует; free не сбрасывает cursor.
Fresh BSS payload нулевой: это основание для initialized bytes свежего heap
allocation, а не вывод из loan cells. Exhaustion после free — ожидаемая текущая
политика, не allocator с reclamation. Изменение allocator на reuse потребует
нового zero/init/generation invariant.

SliceFromBuf делает unsigned `count <= header capacity` до возврата view;
negative/oversize count завершают процесс через exit **102**. Packed view может
использовать меньше reserved bytes, но не больше. Existing indexed operations
сохраняют свои checked/clamped runtime semantics.

Исправлены out-of-range branches AtomicFetchAdd/AtomicCas: переход должен
перепрыгивать все **7 bytes** locked instruction, а не 6. Раньше он попадал на
последний byte инструкции. Native regressions проверяют отрицательный, первый
невалидный и экстремальный indices, не только happy path.

## Проверки

На этой точке: **301 Rust test в debug и release**, включая doctests.
Новые проверки: 2 unit tests descriptors и 20 integration tests в
`tests/descriptor_byte_tests.rs`. Все `examples/*.gld` проходят `golda check`;
3 Python tests paired benchmark harness проходят.

Unit range oracle перебирает 4 widths × 9 extents × 15 starts × 15 ends ×
12 repack lengths = **97 200** случаев. Он строит отдельный список byte indices,
а не вызывает descriptor arithmetic для expected результата. Это конечная
проверка модели, не формальное доказательство всех входов.

Integration corpus включает forged extents/addresses, padding, readonly,
encoding/stride, stale snapshots, guarded choices, CFG conflicts, typed ABI
arguments/returns, heap shrink и checked offsets. Linux x86 native tests
проверяют extreme/negative/exact-fit/exhausted allocations, dynamic views,
fresh-zero heap/DMA, partial-byte writes без изменения соседей, atomic bounds,
copy/fill clamping и сохранность headers соседних allocations.

Новые performance A/B и RSS measurements **не проводились**. Descriptor facts
увеличивают Value/state; прежний 64 MiB state limit и общий work budget
сохранены, а не подняты ради прохождения тестов. Старые benchmark percentages
не относятся к этому executable.

## Что остаётся для завершения запроса

1. Полный physical descriptor с byte offset/base identity/generation, layout
   и checked ABI remapping. Сейчас identity/lifetime хранятся отдельно в
   places/loans; это ещё не единый generation-indexed certificate.
2. Flattened integer ABI parameters/results и aggregate fields: некоторые
   carriers сохраняют только may-alias/loan facts. Descriptor=None **не означает
   доказанную byte validity**, но часть legacy paths всё ещё принимает такой
   carrier. Требуются physical signatures и descriptor-aware pack/unpack через
   frontend/optimizer/calls, а не blanket доверие Int parameter.
3. Полноценные indirect initialized-byte masks и value validity для всех
   поддерживаемых layouts. Heap zero-init и whole-array-before-view — bounded
   случаи, не transfer semantics произвольных partial/uninitialized objects.
4. Offset-aware alias/copy/fill/atomic/SIMD effects и их guarded/recursive
   interprocedural fixed point. Object-level weak loan writes не доказывают
   initialized-byte facts или корректность всех сохранённых pointer words.
5. Corrupt-IR/ABI corpus на эти инварианты, independent oracle там, где заявляется
   equivalence, и новые измерения performance/RSS.

Зелёные native tests copy/fill/atomics не закрывают пункт 4. `VerifiedProgram`
по-прежнему не является сертификатом общей indirect byte validity. P4 и исходный
запрос нельзя честно отметить завершёнными на этой точке.
