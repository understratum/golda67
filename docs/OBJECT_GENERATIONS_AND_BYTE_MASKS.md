# Object descriptors, generation snapshots и indirect byte masks

Дата: 2026-11-28. Реализация: `sir_descriptors.rs`, `sir_byte_masks.rs`,
`sir_lifetime.rs`, `sir_init.rs`. Изменение подключено к обязательным phase gates,
а не к отдельному lint. **Полный P4 этим документом не объявляется завершённым.**

Обновление: [GUARDED_MEMORY_AND_PHYSICAL_ABI.md](GUARDED_MEMORY_AND_PHYSICAL_ABI.md)
описывает следующую проверенную точку (437 tests): guarded helper contracts,
physical by-value aggregate parameters, `str_trim` payload checks и исправление
unknown-length must-write facts. Ниже — контракт предыдущей точки 397 tests;
её full-input call fallback теперь применяется только вне новых checked contracts.

## Descriptor ≠ initialization proof

Resolved descriptor переносит:

- `object`: множество возможных canonical physical objects;
- `generation`: snapshot allocation/parameter/local-storage generation;
- `offset`: абсолютный byte offset внутри этих objects либо unknown;
- accessible logical extent, length, stride, element encoding и mutability;
- identity снимка длины, используемого checked repack.

Raw projection, checked constant address offset, subslice, repack, BlackBox и
owner/DMA transfers не создают новый backing object. Subslice прибавляет к
**абсолютному** offset родителя, а repack не расширяет accessible extent.
CFG merge объединяет возможные objects, сохраняет только общие offset/generation
facts и пересекает доступную mutability/extent. Unknown offset не превращается
обратно в zero offset. Typed narrowing дополнительно проверяет alignment offset.

`bytes` в descriptor означает **accessible extent**, не initialized extent.
Initializedness хранится отдельно на physical objects. Поэтому view на частично
инициализированный local array можно сформировать и взять его length; это не
разрешает читать неинициализированный payload.

## Общая direct/indirect initialized-byte модель

Новый `sir_byte_masks::Facts` хранит definite bitmap для logical bytes local
arrays и addressable scalar/aggregate frame objects. Бит принадлежит object byte,
не descriptor slot, alias, содержащему qword или offset внутри subview.

- `IndexAssign` и `SliceSet` устанавливают только физически записанные bytes.
  Поддержаны integer storage widths 1..64 с существующим physical rounding,
  включая u23/u33, и f32. Frame padding не считается logical array payload.
- Direct index load и indirect get используют **одну маску**. Запись через alias
  видна direct read того же byte; соседние bytes не становятся initialized.
- Const subslices/raw offsets учитывают absolute object offset. Dynamic reads
  требуют все возможные bytes view; unknown offset требует full-object facts.
- Store с unknown index/offset или несколькими возможными origins не создаёт
  definite фактов для каждого из возможных targets. Existing initialized bits
  при этом не теряются.
- Whole-array reads, slice reductions и typed return boundaries требуют все
  соответствующие bytes; полностью initialized subview не требует bytes вне view.
- CFG predecessors пересекают byte masks. Backedges не инициализируют
  zero-iteration path. Bitmap пересечение выполняется вместе с lifetime joins.
- SIMD source/read-destination ranges проверяются в той же модели. Static
  non-reduction writes устанавливают точный диапазон; dynamic-count writes не
  обещают initialization всего destination.
- Atomic loads/RMW требуют initialized source bytes; CAS не получает новое
  definite initialization только из возможности условной записи.
- BufCopy проверяет source; BufFill/Copy учитывают qword offsets, count и known
  clamping limits. Unknown ranges не дают новых definite facts.

Allocs остаются существующим checked monotonic zero-BSS allocator: fresh payload
полностью initialized, включая bytes вне более узкого packed view. Dynamic heap
extents не требуют bitmap на неизвестное число bytes: complete-initialization
fact связан с allocation object. Это **не** uninitialized/reusing allocator API.

Старый word/carrier initialization pass сохранён для scalar/linear carriers и
структурных проверок. Array payload reads переданы общей byte-модели, чтобы старый
word bitmap не отвергал корректную indirect→direct запись и не разрешал соседние
bytes. Это перенос одного invariant между обязательными проверками, не его
отключение. Static direct out-of-bounds stores дополнительно отвергаются.
Dynamic direct-index bounds по-прежнему не являются полным независимо доказанным
P4 range gate; эти IR/backend obligations не выдаются за закрытые byte-init proof.

## Generations и stale snapshots

State хранит must-active object generations. Free/DMA free retire canonical
allocation origin, а не только текущее имя owner local. Существующая invalidation
по owner loans продолжает запрещать aliases после move/free/rebind и хранит
sticky invalidation в values и indirect payload cells.

При повторном исполнении allocation site:

1. snapshots, содержащие старый allocation origin, инвалидируются, в том числе
   snapshots в indirect memory;
2. старый complete-initialization fact retiring generation снимается;
3. новый zero-initialized allocation получает fresh active abstract snapshot.

Snapshot identifiers — bounded static-site abstraction с eager old-snapshot
invalidation, **не** неограниченный runtime counter. Поэтому CFG solver конечен,
а старый alias не становится действительным от повторного совпадения site ID.
Moves сохраняют canonical allocation identity для свежего borrow нового owner;
старые borrows инвалидируются существующими ownership rules. Local array
assignment меняет содержимое существующего frame object, не allocation generation.

## Numeric facts — отдельный transfer rule

При реализации masks обнаружено, что loan union мог сохранить числовой факт
общих operands: например, `1 + 1` получал snapshot `1`, а произвольный intrinsic —
число своего аргумента. Это недопустимо для индексов, extents и offsets.

Теперь constant integer binary/unary facts вычисляются с machine semantics;
неподдержанные numeric intrinsics не получают выдуманный constant/length snapshot.
Numeric operations не forward pointer descriptor как identity. Отдельные tests
проверяют wrong-byte initialization, oversize arithmetic repack и `abs(raw_ptr)`.

## Межпроцедурная граница и ограничения

При вызове без byte-effect contract применяется **sound conservative precondition**:
доступный memory argument должен быть initialized. Из старого loan-only Load/Store
plan не выводятся byte offsets, must-write effects или descriptor result proofs.
Write-only helper пока не может доказать initialization partial local view:
такой вызов отвергается, а не получает empty/fake summary.

Typed caller-memory parameters опираются на этот input contract; внешние/erased
ABI carriers и flattened aggregate pointer words остаются незакрытой общей
physical-ABI задачей. Это изменение не является универсальным forged-address
proof через произвольные lowered Int parameters, packing в memory и user calls.
Полные guarded/recursive byte-effect summaries, independently checked aggregate
pack/unpack и межпроцедурные descriptor/generation relations всё ещё нужны для
закрытия соответствующих строк [P4_COMPLETION_GATES.md](P4_COMPLETION_GATES.md).

Byte facts ограничены 1 000 000 tracked bytes/function. Их state buffers и active
generation facts включены в общий 64 MiB lifetime state budget; bitmap work
учитывается existing bounded work counter. Unknown/exhaustion не выдаёт proof.

## Проверки

**397 Rust tests проходят в debug и release**, включая doctests.
Новые 29 integration tests в `tests/indirect_byte_mask_tests.rs` покрывают:
partial/direct/indirect writes, packed neighbours/f32/wide integers, nested subslice
и raw offsets, dynamic ranges, weak aliases, CFG meets/backedges, generation
reuse/moves, snapshots после rebinding, conservative calls и edit invalidation.

- Independent schedule model: **1536** direct/indirect acceptance comparisons.
- Storage-width matrix: 2 signedness × 14 widths × 3 reads.
- 4 новых native binaries O0..O3 подтверждают partial view write → direct read.
- Два новых bitmap unit tests сравнивают facts с отдельной boolean-byte моделью,
  включая переходы через 64-bit bitmap words и ambiguous targets.
- Новый descriptor unit test проверяет identity/generation/absolute offset через
  subslice→offset→repack и merge разных origins.

Логи: `tmp_bench/descriptor_generation_masks_debug.log` и
`tmp_bench/descriptor_generation_masks_release.log` (ignored local artifacts).
Дополнительно: все 17 examples проходят `check`; example17 проходит native run
на O0..O3; grammar имеет 0 LL(1) conflicts; 3 Python benchmark tests проходят;
`git diff --check` и whitespace-проверка новых файлов чистые.

Finite models — regression evidence, не universal formal proof. Нового
performance/RSS A/B нет; ≤3%/≤5% roadmap gates не объявляются достигнутыми.
