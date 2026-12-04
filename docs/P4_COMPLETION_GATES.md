# P4: незакрытые gates до полного завершения

Дата: 2026-11-28. Исходный scope: [SAFETY_PERFORMANCE_PLAN.md](SAFETY_PERFORMANCE_PLAN.md),
P4 — Complete validity. Текущее покрытие: [P4_VERIFICATION_STATUS.md](P4_VERIFICATION_STATUS.md).

**P4 НЕ завершён.** Эта таблица не сужает исходную задачу до принимаемого сейчас
подмножества. `VerifiedProgram` не является сертификатом перечисленных ниже
незавершённых свойств. Зелёные конечные тесты не заменяют отсутствующий invariant.

| Gate | Сейчас | Что нужно для закрытия |
|---|---|---|
| Logical types / storage metadata | Typed array/slice boundaries invariant по element encoding; exact integer load/sum и subslice stride checks; erased carriers и refinements остаются | Отсутствие blanket erased-type compatibility в memory operations; отрицательные tests на каждый packing/type invariant |
| Typed physical pointer descriptors | Object sets, generation snapshots, absolute offsets и existing extent/encoding/mutability связаны с CFG byte masks; nominal typed SRET/paired flattened lanes добавлены; общие interprocedural relations остаются открыты | Явные descriptors: object identity, offset/extent, element/layout, mutability, generation; checked pack/unpack/remap через frontend, optimizer, ABI и emitter; forged pointer/length corpus |
| Local initialization | Общие object byte masks для direct/indirect arrays (integer widths 1..64, f32), alias-aware CFG intersection; carriers сохраняют word/owner checks | Связь direct/indirect views и byte masks для остальных supported layouts; dynamic accesses не должны опираться на qword initialization соседних bytes |
| Indirect byte validity/init | Object-keyed masks подключены к reads/writes/subviews, atomic/copy/fill/SIMD transfers; fresh-zero heap facts связаны с active generation; guarded scalar/view helper CFG contracts добавлены; **открыты** общие recursive/aggregate effects и erased ABI | Проверяемые allocation extents, offsets, bounds/overflow/alignment, initialized-byte masks, copy/fill/atomic/SIMD effects; отрицательные partial-write/read и alias tests |
| Interprocedural loans/effects | Transitive may-write SCC; field/owner-word loan snapshot plans и aggregate-local/by-value snapshots; guarded byte/descriptor CFG contracts для scalar/view helpers, loops/tail edges; exact recursive invocation snapshots + conservative inductive closure; depth fallback | Guarded conditional-memory effects; loop/CFG/recursive loan fixed point; parameter/field/offset contracts и lifetime relations без потери snapshots. Unknown/unsupported — отказ/полный sound fallback в заявленной модели, не empty facts |
| Resource/region invariants | Canonical descriptor origins связаны с must-active generations и sticky owner/indirect invalidation; allocation-site ABA snapshots retired; общие межпроцедурные relations открыты | Полная связь descriptor provenance с owner generations, moves/returns/rebinding и interprocedural memory; nested owned aggregates пока явно unsupported |
| Refinements | Independent scalar range/nonzero/enum obligations на closed outgoing-call fragment; coverage counters; aggregate/indirect и relational facts, полная annotation/rewrite proof цепочка открыты | Независимый proof range/nonzero/enum-tag constraints на assignments, calls, merges и returns; исправление lowerings, которые используют недоказанные annotations |
| ABI correctness | Checked internal lane shapes; flat aggregate by-value params, packed tails, constructor/Select packing и self-tail unpack исправлены; общий nested/SRET/erased proof остаётся открыт | Logical→physical signatures и checked pack/unpack для каждого supported ABI shape; aggregate-by-value/erased carriers, adversarial layouts, differential/native tests; неподдержанные shapes fail-closed |
| FP / machine contract | Исправлены saturating casts, NaN/zero minmax, full-domain SSE2 rounding/rsqrt; integer-only single-rounding software FMA; FP в двух независимых oracles и native edge matrix | Общий supported ABI/backend equivalence proof остаётся отдельным gate; finite corpus и явная FP policy не являются полной верификацией машинного кода — FP_MACHINE_CONTRACT.md |
| Validation boundaries | Mandatory verifier, immutable receipts/revisions, budgets; закрыт bypass через disassembly/code-size APIs (PHASE_GATE_AUDIT.md) | Все новые descriptors/effects/refinements включены во все phase gates; corrupt-IR corpus и edit/dependency invalidation tests |

## Порядок оставшейся реализации

1. Typed physical descriptors и checked ABI pack/unpack — общая основа для
   bounds, initialization и alias facts, а не ещё один независимый pointer heuristic.
2. Byte-validity/init transfer rules поверх этих descriptors; затем guarded
   memory effects и CFG/recursive interprocedural fixed point.
3. Refinement proof и полный supported ABI/FP matrix; отрицательные tests на
   каждом invariant, independent/native cross-checks там, где заявляется equivalence.
4. Итоговый audit всех phase gates и существующих unsafe-by-erasure exceptions.
   Технически unsupported shape допустим только как явная диагностика; это не
   основание объявлять весь ранее обещанный language scope реализованным.

Performance ≤3%/≤5%, RSS и release corpus также остаются незакрытыми roadmap gates
(P0/P10). Абсолютный verifier smoke не закрывает их и не служит оправданием
пропуска обязательной проверки P4. ARM/RV execution/equivalence пересекается с P9;
существующий scalar-only target gate не расширяется до full target support этой таблицей.

## Актуальная проверенная точка: typed aggregate / owner / fields

Guarded per-word payload replay, returning recursive fixed point, fresh callee
allocations, nominal local SRET backing, retirement immutable field snapshots и
отдельный provenance метаданных длины добавлены поверх предыдущего 508-test
increment. Актуальные invariants, tests и **оставшийся scope 1–2**:
[GUARDED_PAYLOAD_RELATIONS.md](GUARDED_PAYLOAD_RELATIONS.md).
Дополнительно: numeric-context generalization сохраняет guarded SRET origins
за старой depth-32 границей, при неизменных memory/provenance facts. Независимая
concrete object/byte модель теперь подключена к native effect-order и physical
ABI corpora: [CONCRETE_MEMORY_ORACLE.md](CONCRETE_MEMORY_ORACLE.md). Это не закрывает
nested ownership или все changing-heap recursive relations.

История предыдущей точки:
[TYPED_AGGREGATE_OWNER_CONTRACTS.md](TYPED_AGGREGATE_OWNER_CONTRACTS.md).
Это не закрывает arbitrary changing-context recursion, nested owned aggregates,
общий side-effect sibling order, refinements или general machine equivalence.

## Предыдущая проверенная точка

Recursive snapshot continuation: **459 Rust tests debug/release**, без warnings.
Полный release log — `tmp_bench/p4_recursive_release_final.log`.
6 новых tests, 768 independent recursive schedules, recursive native writer
O0..O3. [RECURSIVE_SNAPSHOT_CONTRACTS.md](RECURSIVE_SNAPSHOT_CONTRACTS.md).
General relational/aggregate/erased gates остаются открытыми.

Предыдущая проверенная точка:

FP/machine + inspection boundary continuation: **453 Rust tests debug/release**;
финальный release log: `tmp_bench/p4_fp_release_final.log`.
16 новых tests; software FMA на baseline, FP boundary/native + independent
VM/tree matrices. Общие recursive memory / erased descriptors / aggregate
refinement gates **не закрыты**. Контракты:
[FP_MACHINE_CONTRACT.md](FP_MACHINE_CONTRACT.md),
[PHASE_GATE_AUDIT.md](PHASE_GATE_AUDIT.md).

Предыдущая проверенная точка:

Guarded memory / physical ABI continuation: **437 Rust tests debug/release**.
38 новых integration tests + 2 unit tests; 96 guarded-store comparisons,
54-case aggregate argument matrix, 130 ABI normal/diagnostic native binaries и
4 memory-helper binaries O0..O3 за профиль. Writer helpers могут устанавливать
конкретные byte facts; reader helpers требуют только читаемый диапазон.
Snapshot/readonly/offsets возвращаются по checked contracts; неизвестная длина
runtime-skipped store больше не даёт definite writes. `str_trim` проверяет payload.
Полный scope и оставшиеся gates:
[GUARDED_MEMORY_AND_PHYSICAL_ABI.md](GUARDED_MEMORY_AND_PHYSICAL_ABI.md).

Предыдущая проверенная точка:

Object descriptors/generations + indirect masks: **397 Rust tests debug/release**.
29 новых integration tests и 3 unit tests; shared direct/indirect byte facts,
absolute offsets, may-alias weak writes, CFG meets, allocation-site generation
snapshots и 4 native binaries O0..O3. Numeric-fact union leak исправлен отдельно.
Sound conservative calls пока требуют initialized memory argument; общие
recursive byte-effect summaries и erased/aggregate ABI остаются открытыми.
Контракт: [OBJECT_GENERATIONS_AND_BYTE_MASKS.md](OBJECT_GENERATIONS_AND_BYTE_MASKS.md).

Предыдущая проверенная точка:

Scalar range continuation: **365 Rust tests debug/release**. Mandatory independent
CFG range analysis проверяет closed scalar fragment; 32 новых integration tests,
2 unit tests и 8 новых native binaries. Unary precondition ranges сохраняются в
lowered signatures; unproved sign/divider metadata больше не является достаточным
доказательством в покрытой части. Aggregate/indirect functions не получают этого
range proof; counters показывают непокрытие. Это **не завершение P4** и не смена
его acceptance scope. [SCALAR_RANGE_VERIFICATION.md](SCALAR_RANGE_VERIFICATION.md).

Предыдущая проверенная точка:

Shared-reference / dependent-core continuation: **331 Rust tests debug/release**,
17 examples check, новый пример native O0..O3 и 3 Python harness tests.
Новые scalar `&T` имеют CFG last-use freeze; dependent Pi/Sigma/Eq/Nat declarations
проверяются отдельным bounded owner-bound kernel. Это не general references и
не dependent runtime signatures. Полный контракт и оставшийся scope:
[SHARED_REFERENCES_AND_DEPENDENT_TYPES.md](SHARED_REFERENCES_AND_DEPENDENT_TYPES.md).
Refinements/ABI/indirect masks и полный P4 от этого не становятся завершёнными.

Предыдущая проверенная точка:

Descriptors/heap continuation: **301 Rust tests в debug и release**, все examples check,
3 Python harness tests. 20 новых integration tests и 2 descriptor unit tests;
исправлен также out-of-range branch атомарных x86 RMW. Точный bounded contract и
оставшиеся blockers: [DESCRIPTOR_BYTE_VALIDITY.md](DESCRIPTOR_BYTE_VALIDITY.md).
Новый performance A/B не проводился. Полные descriptor/indirect-init gates открыты.

Предыдущая проверенная точка:

FP/machine + typed storage contracts + packed-array byte initialization: **279 Rust tests в debug и release**,
включая doctests. 10 новых FP tests и 43 новых native runs на FMA+AVX2 host
проверяют rounding, contraction, CPU gates и XMM scratch preservation.
Storage tests: 34848 encoding-matrix comparisons на calls/returns,
load/sum/stride/extent corruption, nested storage и native ArrayRepeat view regression.
Предыдущие 6 packed-init tests содержат 8448 byte-mask comparisons и 6 native runs.
Snapshot/lifetime checks, independent graph/alias/snapshot finite models сохранены.
Дополнительно 3 Python tests проверяют paired benchmark harness. Interleaved A/B
full-verifier результаты — SAFETY_BENCHMARK.md; не whole-pipeline performance gate.
Это воспроизводимая точка разработки, **не критерий завершения P4**.


### Закрытый локальный шаг (2026-11-28)

Direct `IndexAssign` в packed scalar array устанавливает только bytes этого
элемента; соседний элемент в том же qword не получает initialization fact.
Whole-array reads требуют logical bytes, не frame padding. Dynamic stores не
устанавливают definite facts. CFG intersection/backedges и checked replay общие
с word path. `i/u33..64` и остальные locals сохраняют word granularity; индексы
с неизвестным значением требуют полной initialization. Ограничения state/work
не повышены; byte facts входят в тот же 1M fact / 64MiB state budgets.

Это **не закрывает** indirect byte validity/init, provenance/extent/alignment,
raw views, aggregate ABI или refinement gates. Предыдущие A/B numbers относятся
к предыдущему executable, не измеряют это расширение.


### Typed storage contracts (2026-11-28)

- Array/slice elements сравниваются по storage encoding, не scalar register class:
  integer width/signedness, f32/f64, nominal types, nested array lengths и nested
  slice mutability. `int` и `i64` имеют один encoding; interval/ULP annotations
  здесь не считаются доказанными refinements. Outer mutable → immutable slice
  downgrade сохранён; nested stored slice types инвариантны.
- Typed integer SliceGet/SliceSum требуют точные signedness/bits/element bytes;
  f32 load flag и typed subslice stride сверяются с element layout. Noninteger
  SliceSum отклоняется. Это **не** proof инициализации payload или high-bit validity.
- SliceFromArray принимает только поддержанные local-storage address forms
  (Var/ArrayLit/ArrayRepeat) и literal extent, совпадающий с длиной storage.
  Иначе `E0901`, не backend null fallback. x86 emitter теперь поддерживает
  ArrayRepeat view; native regression подтверждает чтение элемента со значением 7.
- Scalar register compatibility сохранена отдельно. Storage comparison —
  iterative, без рекурсии и heap worklist; limits и mandatory phase gates прежние.

`FatPtrMake`, flattened integer pointer words и SliceFromBuf остаются erased
carriers. Их provenance/extent/type certificate, checked pack/unpack через ABI,
heap/indirect byte validity, aggregate ABI, refinements и FP equivalence **не
закрыты** этим шагом. Layout mismatch на typed boundary исправлен, но это ещё
не полный typed physical descriptor invariant. Новый performance A/B не проводился.


### FP/machine continuation (2026-11-28)

Текущий контракт: [FP_MACHINE_CONTRACT.md](FP_MACHINE_CONTRACT.md).
Software FMA теперь реализован: exact runtime Fma/FmaF64 поддержаны на baseline
без замены fused операции на mul+add. Исправлены conversion/round/minmax/rsqrt
edge cases. Tree и VM независимо поддерживают FP; unspecified NaN arithmetic
payloads остаются Unsupported/Inconclusive. Strict/fast-math permissions,
ScaleBias two-rounding, MXCSR и XMM scratch правила сохранены.

Это не закрывает общий machine equivalence и pointer/byte/refinement P4 gates.
