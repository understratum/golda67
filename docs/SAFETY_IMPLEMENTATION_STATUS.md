# Выполнение safety/performance roadmap

Дата: 2026-11-28. План: [SAFETY_PERFORMANCE_PLAN.md](SAFETY_PERFORMANCE_PLAN.md).
Текущие гарантии: [SAFETY.md](SAFETY.md). Измерения: [SAFETY_BENCHMARK.md](SAFETY_BENCHMARK.md).

**План не закрыт. Self-hosting gate остаётся закрытым.**
Здесь фиксируется выполненная работа, а не обещание полной формальной безопасности.

## Последнее продолжение: typed aggregate и owner/field snapshots

- Nominal typed SRET вместо integer-array output, paired immutable-view ABI lanes,
  independent field encoding/extent/provenance checks и machine storage gates.
- Interprocedural per-word owner loans, immutable aggregate-local/by-value field
  snapshots, CFG byte replay и generation-aware recursive/cache contexts.
- Shared referent encoding/freeze через aggregate/SRET; null inactive payload
  нельзя использовать как active `&T`. Скалярный int не является pointer proof.
- **508 tests debug/release + release confirmation**, 256 owner-word + 128 aggregate-field independent schedules,
  64 integer SRET oracle cases; recursive owner/aggregate и reference-output native
  O0..O3. Release log: `tmp_bench/typed_aggregate_owner_release_final.log`;
  confirmation: `tmp_bench/typed_aggregate_owner_release_confirmation.log`.
- Точный implemented scope и незавершённый остаток выбранных пунктов 1–2:
  [TYPED_AGGREGATE_OWNER_CONTRACTS.md](TYPED_AGGREGATE_OWNER_CONTRACTS.md).
  Полный P4 и self-hosting gate не закрыты.

## Предыдущее продолжение: recursive memory snapshots

- Полные actual-argument + input-byte invocation keys вместо recursion-by-name.
- Conservative no-new-writes induction на идентичном active context; finite
  differing contexts, readonly/mutual recursion и shared-budget fallback.
- Checked memo отдельно от inference-only; точный LEA numeric transfer сохраняет
  recursive byte proofs после O1. Сibling evaluation-order gate не ослаблен.
- **459 tests debug/release**, release log: `tmp_bench/p4_recursive_release_final.log`;
  768 independent schedules и recursive writer native O0..O3.
- Полный P4 не завершён: [RECURSIVE_SNAPSHOT_CONTRACTS.md](RECURSIVE_SNAPSHOT_CONTRACTS.md),
  [P4_COMPLETION_GATES.md](P4_COMPLETION_GATES.md).

## Предыдущее продолжение: FP/machine и inspection boundaries

- Единые явно определённые FloatToInt/minmax/round/rsqrt edge contracts;
  исправлены реальные native/CTFE расхождения на NaN, signed zero и extremes.
- Baseline software FMA: точный integer superaccumulator + одно RN-even
  округление; scalar и FmaF64 loops не требуют FMA-capable CPU.
- FP subset в двух независимых oracles; 48 000 random mantissa-rounding cases,
  native NaN comparison/context matrix и software-FMA exponent/cancellation cases.
- Закрыты raw disassembly и code-size bypasses mandatory validation.
- **453 Rust tests debug/release**; final release log: `tmp_bench/p4_fp_release_final.log`.
  Обновлены [FP_MACHINE_CONTRACT.md](FP_MACHINE_CONTRACT.md) и
  [PHASE_GATE_AUDIT.md](PHASE_GATE_AUDIT.md).
- **Весь P4 не завершён**: general recursive effects, erased/aggregate descriptors,
  generation relations и aggregate/indirect refinements остаются открытыми.

## Предыдущее продолжение: guarded contracts и physical ABI

- Context-instantiated CFG byte/descriptor contracts: partial reads/writes,
  guarded must-effects, return snapshots/readonly и transactional fallback.
- Recursive edge — full-input precondition, не пустой summary; replay work
  учитывается общим lifetime budget. General recursive contracts ещё открыты.
- By-value flat aggregate parameters: caller packing, callee unpacking,
  register/stack split, packed tails и self-tail parallel snapshots.
- Aggregate Select assignment копирует всё значение; padding не читается.
- Fixed `str_trim` payload classification и unknown-length skipped-store facts.
- **437 Rust tests debug/release**, 38 новых integration + 2 unit tests;
  130 ABI normal/diagnostic native runs и 4 helper native runs за профиль.
- Полный P4 не закрыт. Контракт/ограничения:
  [GUARDED_MEMORY_AND_PHYSICAL_ABI.md](GUARDED_MEMORY_AND_PHYSICAL_ABI.md).

## Предыдущее продолжение: object generations и indirect initialized bytes

- Canonical object identities, generation snapshots и absolute offsets связаны
  с существующими lifetime invalidation и extent/encoding/mutability rules.
- Общий direct/indirect byte bitmap: alias writes, subslices/raw offsets,
  reads/reductions, CFG intersection, atomic/copy/fill/SIMD effects.
- 1M byte-fact budget; combined lifetime/byte state и bitmap work учитываются.
- Исправлено ошибочное наследование numeric constants/length snapshots из
  operand loan unions; numeric intrinsics не forward address descriptor.
- **397 Rust tests debug/release**; 29 integration + 3 unit tests, 1536 independent
  schedule comparisons, 4 новых native binaries O0..O3.
- Общие recursive memory effects и erased/aggregate ABI не объявляются готовыми.
  Точный контракт: [OBJECT_GENERATIONS_AND_BYTE_MASKS.md](OBJECT_GENERATIONS_AND_BYTE_MASKS.md).

## Предыдущее продолжение: independent scalar ranges

- Новый mandatory CFG range pass: explicit integer refinements, nonzero, sparse
  enum tags, narrow argument representation и integer division hazards.
- Body/guard-derived facts не берутся из `lhs_iv/rhs_iv`; используемые division
  lowering sign/divider claims проверяются независимо в покрытой scalar части.
- Widening ограничен loop-carried definitions; state/scratch/work budgets
  fail-closed. Unary source preconditions сохранены в lowered parameter types.
- **365 Rust tests debug/release**, включая 32 новых integration и 2 unit tests;
  8 новых native binaries O0..O3, отдельный finite machine arithmetic evaluator.
- Полное P4 закрытие отсутствует: coverage counters показывают aggregate/indirect
  functions и transitive callers без этого range proof; общие memory/ABI/FP
  acceptance gates сохранены открытыми. Performance/RSS A/B не проводился.
- Контракт: [SCALAR_RANGE_VERIFICATION.md](SCALAR_RANGE_VERIFICATION.md).

## Предыдущее продолжение: shared scalar references / dependent core

- Новый logical `&T` для scalar locals, `*r`, generic reference parameters;
  immutable aliases удерживают объект до последнего использования. Backward
  liveness и shared origins включены в mandatory CFG/lifetime verification.
- Nonforgeable Ref ABI class отделён от Fat/Int; storage-kind checks,
  initialization/frame escape, alias/branch/backedge/rebinding checks сохранены.
  Refined-reference annotations явно unsupported, не nonzero proof escape.
- Address operands защищены от constant propagation/one-use forwarding;
  inlining address-taking callees консервативен до корректного storage remap.
- Добавлен owner-bound bounded dependent kernel: Pi/Sigma, predicative universes,
  Eq/transport, Nat induction, capture-avoiding substitution/conversion.
  `dependent` declarations действительно проверяются frontend; ошибка E0910.
- **331 Rust tests debug/release**, 17 examples check, новый пример O0..O3 native,
  3 Python harness tests. Performance/RSS A/B для этого шага нет.
- **Полный scope не закрыт:** aggregate/resource references, unified slice
  borrowing, dependent runtime signatures/indexed types/ABI и прежние P4
  descriptors/indirect-byte gates остаются. Контракт:
  [SHARED_REFERENCES_AND_DEPENDENT_TYPES.md](SHARED_REFERENCES_AND_DEPENDENT_TYPES.md).

## Предыдущее продолжение: descriptors / indirect byte bounds

- Known pointer extents, element encoding/stride, readonly и length snapshots
  подключены к mandatory CFG/lifetime verification и typed boundaries.
- Checked constant offsets/subslices и bounded correlated Select pack; numeric
  forged-address packs без resolved object отклоняются, кроме canonical null/0.
- x86 heap count/cursor/exhaustion checks, DMA data alignment и runtime view
  capacity check; fresh-zero monotonic arena не пересекается с MMIO shadow.
- Исправлены out-of-range AtomicFetchAdd/AtomicCas jumps, попадавшие внутрь
  locked instruction; добавлены native extreme-index/copy/fill regressions.
- **301 Rust tests debug/release**, все examples check и 3 Python harness tests.
  Новый performance/RSS A/B не проводился.
- **Запрос ещё не закрыт**: unified object/offset/generation certificate,
  flattened ABI descriptor remapping, general indirect byte masks и
  guarded/recursive copy/fill/atomic/SIMD effects остаются обязательными gates.
  Подробнее: [DESCRIPTOR_BYTE_VALIDITY.md](DESCRIPTOR_BYTE_VALIDITY.md).

## Предыдущее продолжение: FP/machine rounding и exact FMA

- Устранена egraph contraction strict `(a*b)+c` только из-за `cpu.fma`.
  Frontend/egraph требуют fast-math permission обеих операций и аппаратный FMA.
- Exact Fma/FmaF64 без FMA-capable CPU profile отклоняются с `E0902`, включая
  target receipts и diagnostic emission. Requirement count выводится mandatory
  traversal и привязан к immutable revision; отсутствие FMA не вызывает нового
  AST scan. Edit/commit пересчитывает count. Software FMA не реализован: separate
  mul+add больше не выдаётся за single-rounding fallback. Constant-folded FMA
  по-прежнему работает на baseline; baseline fast-math может остаться nonfused.
- FmaF64 lowering и legacy interpreter теперь fused; ScaleBiasF64 — nonfused
  одинаково в AVX2 chunks и scalar tails. Startup MXCSR 0x1F80 сохраняет subnormals.
- Найден и исправлен native mismatch nested FP trees: subtree fallback больше
  не затирает lower live XMM temporaries. 64-node scratch-fit hint выбирает spills
  при нехватке scratch/исчерпании hint budget; evaluation не пропускается.
- **279 Rust tests debug/release**, 10 новых FP tests; на FMA+AVX2 host выполнены
  **43 новых native binaries**, с Rust reference arithmetic/mul_add, в том числе
  cancellation/overflow/subnormal/signed-zero, nested trees и -O0..-O3 source.
- Полный contract и ограничения: [FP_MACHINE_CONTRACT.md](FP_MACHINE_CONTRACT.md).
  Это исторический checkpoint: VM FP и software FMA с тех пор добавлены,
  текущий контракт указан выше. General ABI/backend equivalence и performance A/B
  этим checkpoint не подтверждены.

## Предыдущее продолжение: typed storage contracts

- Array/slice element compatibility отделена от scalar ABI class: нельзя
  превратить u8 storage в u64 или f32 в f64 через совместимый scalar register.
  Nested array shape и nested slice mutability проверяются инвариантно; outer
  mutable → immutable reborrow разрешён. `int`/`i64` encoding совпадает.
- Typed SliceGet/SliceSum сверяют integer signedness/bit-width и stride; f32 flag
  и SliceSubslice stride также сверяются. Noninteger sum отклоняется.
- SliceFromArray требует literal storage extent и поддержанный address operand.
  x86 emitter исправлен для ArrayRepeat: вместо null pair возвращает адрес/длину
  инициализированного массива. Другие array-valued address shapes fail-closed.
- **269 Rust tests в debug/release**: 10 новых storage tests, включая 34848
  независимых encoding-catalogue comparisons на calls/returns, assignment/field/
  tail/select/nested boundaries, corrupt descriptors и native exit-code-7 test.
- Сравнение storage types iterative и allocation-free. Performance A/B для этого
  correctness increment не выполнен; старые проценты относятся к старым binaries.
- Полный typed physical pointer descriptor gate остаётся **открытым**: raw/erased
  carriers, SliceFromBuf provenance/extent и checked ABI pack/unpack не решены.
  Heap byte validity, refinements и full ABI/FP equivalence также остаются открыты.

## Предыдущее продолжение: direct packed-array byte initialization

- `sir_init` использует byte facts для локальных packed scalar arrays (`i/u1..32`,
  `f32`). Constant element write устанавливает только его физические bytes;
  dynamic stores по-прежнему ничего не доказывают. Logical array read требует
  всех logical bytes, но не padding стекового слота.
- Intersection/CFG backedges, short-circuit и checked one-pass path не заменены
  эвристикой. Для остальных locals сохранены word facts; byte facts входят в
  прежние 1M facts / 64MiB / 20M work budgets. Extents вычисляются checked.
  Отдельного Vec на byte masks или на counts locals нет: общий bitmap и offsets.
- **259 Rust tests в debug/release**: 6 новых tests, 8448 independent byte-mask
  comparisons, CFG/loop/64-fact boundary/budget regressions и 6 native binaries.
- Indirect byte validity/init, raw pointer descriptors, general aggregate layouts,
  refinements и ABI equivalence **остаются открытыми**. Текущие изменения не
  расширяют гарантии slice/heap/raw memory.
- Нового performance A/B этого расширения нет. Приведённые ниже результаты
  относятся к предыдущим зафиксированным executable fingerprints.

## Предыдущее продолжение: ускорение существующих P4 checks

- Lifetime straight-line/single-block path выполняет checked transfers один раз;
  branch/loop CFG сохраняет fixed-point solver. Проверки и budgets не отключены.
- Contract builder/replay переиспользуют bounded scratch, operands больше не
  выделяются отдельным Vec на каждый expression. Env merge читает без лишней clone.
- Composition использует exhaustive effects call graph того же verification run,
  не повторяя directory/body traversal. Не cross-revision cache и не is_pure trust.
- **253 Rust tests** в debug/release, с doctests, проходят; добавлены 256 reference
  generation traces × sequential/CFG paths и scratch/remap isolation regressions.
- **3 Python tests** stdlib benchmark runner: paired math/order, mismatch и failure.
- **7 interleaved CPU-pinned A/B пар**: full-verifier paired p50 owner −17.9%,
  borrow −18.4%, indirect −19.8%, readonly_call −21.7%, parameter_store −24.7%,
  composed_snapshot −22.2%, calls128 −9.3%. Scalar +0.2% (шум); simd64 −4.1%,
  но его p95 +0.2%, tail improvement не заявляется. Raw ranges сохранены.

Это измеренное ускорение full verifier на указанных fixtures, **не whole-pipeline**
speedup, RSS gate или завершение P4. Методика/команды/fingerprints:
[SAFETY_BENCHMARK.md](SAFETY_BENCHMARK.md), последний раздел.
Remaining P4 gates не изменены: [P4_COMPLETION_GATES.md](P4_COMPLETION_GATES.md).

## Предыдущее продолжение: snapshot plans / local bindings / composition

- `sir_param_contracts` заменяет deferred bitset queries на explicit value snapshots:
  Load до Store сохраняет прежнее значение, включая captured loan provenance.
- Поддержаны local bindings/assignments и bounded acyclic callee composition с
  value-ID remap/worklist, независимо от directory order. Recursive SCC использует
  conservative fallback, а не выдуманное пустое recursive summary.
- Result-only If/Switch поддерживают joins и early returns. Conditional-memory
  plans отклоняются целиком: speculative read неактивного ADT arm не допускается.
  Loops/arbitrary CFG и general recursive loans остаются открытыми.
- Планы bounded: 512 ops/pending tasks, 1024 locals, 63 parameters, 64 stores/arms;
  default 1M extraction work, merges/remap/replay также учитываются в budgets.
- **12 новых integration + 2 новых unit tests**; independent **1250** snapshot/
  alias schedules, native composed load→store и exponential-plan growth regression.
- **250 tests в debug и release**, с doctests, проходят. Full-verifier retained
  composed_snapshot smoke: p50 **40.78 µs**, p95 **57.38 µs**, не paired A/B gate.

**Запрос полного P4 пока не выполнен.** Полный список остающихся acceptance gates
без подмены scope: [P4_COMPLETION_GATES.md](P4_COMPLETION_GATES.md). Основные blockers:
typed pointer descriptors, byte validity/init, guarded/CFG/recursive memory loans,
refinements и supported ABI/FP equivalence.

## Предыдущее продолжение: parameter-sensitive leaf contracts

- `sir_effects` теперь выводит symbolic value/reachable-memory dependencies результата
  и упорядоченные destination/value dependencies stores для ограниченных leaf helpers.
- Constant/selected result не держит loans неиспользуемых параметров; numeric load
  не заимствует адрес контейнера, но сохраняет pointer loans memory payload.
- Записи применяются только к выбранному destination parameter, последовательно,
  с учётом aliasing между параметрами. Weak updates, invalid-payload checks и
  ownership/escape gates не отключаются.
- Поддержка намеренно ограничена straight-line whitelist без local bindings,
  user-call composition, CFG/loops и aggregate/linear parameters. За этой границей
  используется целиком прежний conservative fallback. До 63 parameters и 64 stores;
  отдельный extraction work budget default 1M, исчерпание E0901.
- **13 новых integration + 2 unit tests**: в том числе independent **2048**
  weak-store/alias/return schedules, body dependency edit и native store regression.
- Полные debug/release suites: **236 тестов с doctests**, проходят.
- Retained `parameter_store` full-verifier smoke: p50 **23.71 µs**, p95 **25.27 µs**,
  не paired A/B и не roadmap performance gate.

General interprocedural/field/offset contracts, typed pointer descriptors и
byte validity/init остаются открытыми. P4 завершённым не объявляется.

## Предыдущее продолжение: transitive read-only memory summaries

- `sir_effects` выводит `may_write` по реальным bodies; `is_pure` не является
  доказательством. Intrinsic classification exhaustive для всех 151 операций.
- Reverse-call worklist поддерживает recursive SCC. Scan включает expression
  operands, branches/loops/CFG и tail args; unreachable writers не отбрасываются.
- Read-only call больше не записывает объединённые argument loans в память caller.
  Проверки invalid reads, conservative result loans и ownership rules сохранены.
- Unknown/writer summary сохраняет прежний weak writeback. Это пока bool effect,
  **не parameter/field-sensitive contract** и не precise return-loan summary.
- Summaries принадлежат одному verification run, не кешируются между revisions.
  Scan/edge budgets — default 1M каждый, исчерпание E0901. При доказанном отсутствии
  user-call expressions граф не нужен и не строится.
- **12 integration + 4 unit tests**; independent graph oracle — 327680 сравнений,
  native regression, callee-body edit при неизменной сигнатуре. Полные debug/release
  suites: **221 тест с doctests**, проходят.
- Full-verifier retained `readonly_call`: p50 **22.00 µs**, p95 **24.55 µs**,
  один release run, не A/B gate. Точные числа — SAFETY_BENCHMARK.md.

P4 по-прежнему открыт: precise loan/write-set dependencies, typed descriptors,
byte validity/init, refinements и ABI/FP/machine proof, performance gate.

## Предыдущее продолжение: SIMD operand/storage contracts

- Подключён `sir_simd`: обязательные проверки lane kinds, source arity, array
  extents, signed byte extent и integer-qword dynamic length.
- Статическая запись устанавливает initialization только prefix words; dynamic
  запись не доказывает ни одного written word. Zero-cap — no-op; FMA читает dst.
- Закрыта подтверждённая потеря frame-origin: SIMD теперь пишет destination word
  facts, поэтому pointer copy → Index → return больше не обходит regions.
- `DotI64/DotF64` больше не проходят в x86 silent no-op: target gate E0902.
  Scalar destination shape проверяется, но dot lowering **не реализован**.
- Origins expansion ограничен 262144 source-word transfers/program, fail-closed.
- **13 новых tests**; native scalar/AVX2 runs против независимой scalar model,
  tails, aliases и dynamic clamp; **466 native binaries** на этом AVX2 host.
- Debug/release suites: **205 тестов с doctests**, все проходят. Полный verifier
  retained `simd64` fixture: p50 **39.99 µs**, p95 **41.56 µs**, не A/B gate.

Общий P4 по-прежнему открыт: precise interprocedural loans, typed erased
pointers, byte-level validity/init, refinements, ABI/FP/machine equivalence.

## Предыдущее продолжение: indirect-memory loans

- Object-level memory cells сохраняют loan payload при buffer/slice/DMA/atomic
  store/load, copy/fill, direct array/struct operations и vector loops.
- Отдельны адрес контейнера и содержимое: числовая загрузка не заимствует buffer;
  указатель, загруженный из него, сохраняет loan своего pointee owner.
- Move/free/rebind инвалидируют memory snapshots. Aliases используют общий backing
  object; weak updates не объявляют partial overwrite доказанным удалением loan.
- Calls/return/tail учитывают transitive reachable memory. Без precise effects
  используется консервативная модель; local loans не уходят во внешнюю память.
- Memory-only helpers проверяются тоже; unresolved literal places и неизвестные
  reference intrinsics с loan payload отклоняются. ABI Int parameters получают
  overapproximate external alias provenance, не доказательство pointer validity.
- Solver хранит состояния на границах basic blocks без пропуска events.
  Лимиты: 127 local/temp cells + external, 128 owners, 64 MiB states, 20M work.
- **30 новых тестов**, включая независимые 1024 traces и native pointer roundtrip.
  Полные debug/release suites: **192 теста, включая doctests**, проходят.
- Full-verifier release smoke: indirect fixture p50 **19.59 µs**, p95 **24.76 µs**;
  не A/B gate. Данные и ограничения — в SAFETY_BENCHMARK.md.

Это bounded object-level subset, **не закрытие P4**: остаются byte validity/init,
precise interprocedural loan contracts, typed erased descriptors, collection
invalidation, refinements и performance gate. Известный conservative отказ:
regions pass может считать numeric result двойной indirect загрузки frame-origin
и запретить его return, хотя lifetime pass разрешает live dereference.

## Предыдущее продолжение: direct owners и borrowed-alias lifetime

- `sir_lifetime` использует общий с initialization CFG и flow-sensitive states.
- Moves/free/consuming calls/DMA transitions снимают доступность owner;
  may-live facts ловят возможную утечку/перезапись на одной из ветвей.
- Borrowed aliases сохраняют invalidation через local copies, raw words,
  aggregate payloads и reborrow после нового allocation. Tail re-entry имеет
  fresh parameter state; старые aliases не переносятся неявно.
- Order-dependent sibling read/consume отклоняется для всех backend fast paths.
- Linear resource aggregates и borrow resource rvalues без стабильного local
  owner запрещены до реализации соответствующих ownership contracts.
- 26 новых tests; в одном — независимая reference machine для 1024 traces.
  Полные debug/release suites проходят: **162 теста, включая doctests**.
- Добавлен `examples/lifetime_bench.rs`: полная проверка маленького owner fixture
  p50 8.73 µs, borrowed fixture 11.42 µs в одном release run. Не A/B gate.

Это local subset, **не закрытие полного ownership/regions P4**. На том этапе оставались indirect
memory loans (bounded subset теперь реализован), precise callee effects/aliases, typed erased descriptors,
refinements, полная byte initialization и performance gate.
Точные гарантии/лимиты: [P4_VERIFICATION_STATUS.md](P4_VERIFICATION_STATUS.md).

## Предыдущее продолжение: types / initialization / ABI / origins

Подключены четыре новые обязательные проверки: `sir_layout`, `sir_types`,
`sir_init`, `sir_regions`. Исправлены потеря типов в expression inliner,
неявная Bool/Int совместимость и scalar struct SRET packing, а также x86
определение двухсловности аргументов по синтаксису вместо callee signature.

**P4 не закрыт:** typed erased descriptors, полный ownership/loan/free-use proof,
indirect byte initialization и полный ABI/refinement proof ещё отсутствуют.
Подробный перечень реализованного и оставшихся границ:
[P4_VERIFICATION_STATUS.md](P4_VERIFICATION_STATUS.md).

Debug/release проходят: 12 unit + 62 compiler + 14 VM/capsule + 17 P4 +
6 revision + 21 safety + 4 doctests. Добавлена exhaustive schema-проверка
151 intrinsic. Новый native тест ловит ABI ошибку `Select` fat-pointer argument.

Expanded verifier измерен отдельно; цена заметна, performance gate не закрыт.
Новые абсолютные whole-pipeline числа не выдаются за A/B сравнение.

## Предыдущее продолжение: owned revisions, scalar VM, capsules

### Выполнено и подключено

- [x] `VerifiedRevision` владеет неизменяемым program/environment через закрытый
  `Arc`. Shared clone сохраняет exact identity; новый snapshot с тем же content
  не получает прежнюю identity. `borrowed()` повторно использует только текущие
  structural facts. Target/layout gates остаются обязательными.
- [x] Финальная граница `compile_source_with_symbols` перед emission использует
  owned revision. При возврате legacy `BuildArtifact.program` receipt отбрасывается;
  shared revision при mutable escape клонируется, не изменяется через alias.
- [x] `FuncId`/`LocalId` на snapshot API — nominal handles с exact revision и
  owner checks. Handle удерживает revision живой; address reuse не создаёт ABA.
  Это **не миграция usize IDs внутри всего SIR**.
- [x] `EditTransaction`: lazy isolated candidate, commit после полного verifier,
  rollback при ошибке/отмене. Любой `program_mut()` инвалидирует всё environment,
  даже если caller фактически ничего не поменял. Caller dirty flags отсутствуют.
- [x] `optimize_revision_with_tier` запускает реальные legacy passes через такую
  транзакцию. Baseline не изменяется; candidate проходит full recheck. Adapter
  доступен явно, не заменяет все internal mutation APIs и не обещает delta speedup.
- [x] `oracle_vm.rs`: независимая scalar bytecode preparation с explicit worklist,
  resolved direct calls, owned snapshot; explicit execution/value/local/frame
  stacks и reusable Scratch. Production optimizer/CTFE/emitter не используются.
- [x] Лимиты VM: по умолчанию 4096 functions, 1M preparation units/tasks, nesting
  256, 4096 locals/frame, 64 frames, 262144 live locals, 65536 values, 1 MiB symbols.
  Нет host recursion в VM prepare/execute. Отдельный test запускает depth 1500
  на host thread stack 128 KiB; destructor входного raw SIR остаётся рекурсивным.
- [x] Semantic fuel единица совпадает с tree oracle на общем subset: вошедшая
  function/statement/expression. Последовательные charges объединены в bytecode
  instruction без повторного списания parent statement на loop backedge.
  Tests сверяют outcomes **и оставшийся fuel** на всём диапазоне budgets fixture.
- [x] `ScalarCapsule`: immutable baseline/candidate prepared environments,
  explicit case IDs/arguments/fuel и tree-control outcomes. Replay сравнивает
  tree ↔ VM для каждой стороны, затем baseline ↔ candidate. Успешное расхождение
  engines — OracleDisagreement; любая ошибка/fuel/resource — Inconclusive.
- [x] Capsule bounds: 64 cases, 4096 arguments/case, 1M суммарного fuel на каждую
  сторону/engine. Replay process-local; нет name-only cache или persistent receipt.
- [x] `golda check` действительно выполняет dual-engine capsule для одного `main()`;
  печатает agreed/inconclusive, сохраняет причины, mismatch завершает command
  ошибкой. Обычный O3 tree gate не отключён и не заменён более медленной VM.
- [x] Boundary arithmetic/short-circuit/loops/calls/init/type/errors tests;
  deterministic tree ↔ VM ↔ O0/O3 native corpus (32 программы × 2 tiers).
- [x] `examples/oracle_bench.rs`: 21 sample, tree/prepare/reused VM/one-shot VM.
  Три финальных запуска и первоначальная регрессия записаны в benchmark report.

### Честные ограничения

VM поддерживает только тот же узкий scalar subset, что tree: Int/Bool/Void,
locals, unary/binary/select, calls, if/while/break/continue/return. Нет memory/FP/
I/O/intrinsics/ForRange/Switch/CFG/tail-call модели. Разные resource ceilings engines
могут дать Inconclusive даже на одинаковой программе. Сравнение только scalar
return value допустимо **лишь внутри этого subset**, не как модель внешних effects.

**Замеры не показали ускорения VM:** reused VM примерно 1.3–1.9× медленнее tree
на loop/call fixtures, tiny также медленнее; one-shot добавляет preparation.
Плановый speed gate P6 не пройден. Добавление owned snapshot в основной compile
pipeline также требует нового whole-pipeline performance сравнения; прежние B2
цифры не переименовываются в измерение нынешней версии.

P2/P5 сейчас имеют рабочий conservative whole-program fallback, но нет immutable
function COW revisions, dependency closures и incremental/full differential solver.
P3 не мигрирован внутри SIR; P4 complete validity не завершён. P6 VM реализована
только для scalar subset, P7 — начальные whole-function capsules **без witnesses**,
без portable replay ledger, CFG extraction и modeled observations. P8/P9/P10
остаются незавершёнными. **План и self-hosting gate не закрыты.**

Проверка этого продолжения: debug/release **11 unit + 62 compiler + 14 VM/capsule +
6 revision + 21 safety tests**, 4 compile-fail doctests; LL(1) 124/333/1372, 0
conflicts; finite bitvector 131681; differential fuzz 1000/1000 с native Linux x86-64.
CLI smoke: scalar main → 1 agreed case; println main → explicit Unsupported /
Inconclusive, не «проверенная эквивалентность».

## Предыдущее продолжение (исторический отчёт)


- [x] `intrinsic_contracts.rs`: exhaustive source/lowered arity для всех 151
  существующих `StdFn`, отдельно print tag/value pairs и source overloads.
  Проверка source arity идёт **до CTFE**; raw SIR arity — до emission.
- [x] Print tags и slice operation descriptors проверяются структурно.
- [x] x86 capability catalogue допускает только 108 явно реализованных emitter
  variants; остальные 43 отклоняются с E0902 (некоторые доступны после CTFE или
  dedicated-node lowering). Молчаливый wildcard «первый argument или 0» удалён.
  Это каталог наличия implementation, **не доказательство её семантики**.
- [x] Exact restoring integer `isqrt` добавлен в x86 runtime: O0–O3 native boundary
  corpus с независимым division-based expected result, включая i64::MAX.
- [x] Проверяются integer index/length/word operands у buffer/atomic source calls.
- [x] CTFE intrinsic inputs ограничены 100 000 values / 1 MiB string payload /
  depth 64, без heap worklist для scalar/string fast path. `fib` переведён на
  bounded fast doubling; Binom checked i128 и work ceiling; IsPrime work ceiling;
  устранены host overflow в CosFixed/DivCeil/Lerp/Base64EncodedLen.
  Это per-call limits, **не** общий budget всей компиляции. Legacy `None` при
  отказе от fold остаётся отказом от evidence, а не результатом языка.
- [x] Optimizer использует максимум 4 одновременно работающих participants,
  включая caller (до 3 дополнительных 16 MiB stacks); очередь и indexed reassembly
  сохраняют порядок функций. Ошибка spawn оставляет работу caller, не теряет function.
  Existing optimizer panics этим не превращаются в recoverable diagnostics.
- [x] Tree oracle ограничивает expression/statement recursion, а не только calls,
  и отказывает до allocation frame при >4096 locals. ResourceLimit — inconclusive.
- [x] CAS allocator warning fix и exhaustion/concurrent uniqueness tests.
- [x] Whole-pipeline A/B driver, process-cold/warm workers, alternating A/B ordering,
  RSS и deterministic paired bootstrap summarizer. Три серии, результаты и найденная/
  исправленная tiny regression — в `SAFETY_BENCHMARK.md`.

**Изменение совместимости:** showcase 11 на O0/O1 удерживает injected std.math
helpers с нереализованным runtime Binom. Раньше x86 молча компилировал его как
первый argument; теперь требуется E0902, бинарника нет. Test явно фиксирует отказ,
не считает его native parity. O2/O3 baseline parity и отдельный native O3 запуск
проходят. Runtime Binom не объявляется реализованным ради зелёного showcase.

**Не закрыто этой работой:** полные operand/result/effects/ABI schemas, runtime
семантика каждого реализованного intrinsic, cache byte budget, frontend metadata/
stack audit. P2 immutable revisions, миграция IDs во всём SIR, P4 initialization/
regions/ABI, P5 transactions, P6 bytecode VM, P7 witnesses/capsules, P8 borrow/
invalidation semantics, P9 memory/FP/ARM/RV execution и P10 остаются незавершёнными.
Это существенные архитектурные задачи; выполненные hardening fixes их не заменяют.

Проверка последнего продолжения:

- Debug и release: **10 unit + 62 compiler + 21 safety + 2 compile-fail doctests**.
- LL(1): 124 / 333 / 1372, 0 conflicts; finite bitvector cases: 131 681.
- Differential fuzz: 1000/1000, включая native Linux x86-64 execution.
- `git diff --check` без ошибок.

## Эта итерация: P0 → P1 → начальная граница P2

### P0 — частично

- [x] Optimizer cache: hash используется только для выбора bucket; lookup сверяет
  полный input, layouts, tier и все поля CPU exact equality.
- [x] Ключ соответствует **дооптимизационному input**, а не candidate output.
- [x] Layouts структур включены в hash и exact comparison.
- [x] Tests принудительных hash collisions, разных inputs/tiers/layouts и изменения
  каждого CPU feature при сохранении profile name. Tests используют локальный
  cache, а не зависят от очередности глобальных параллельных тестов.
- [x] Std-only `examples/safety_bench.rs`; сохранены B0 и B1, исправлено название
  свернувшегося call fixture, добавлен retained-call assertion.
- [x] VerificationStats: functions/expressions/statements/CFG terms/signature
  lookups/max pending tasks; instrumentation не включает системный clock на узел.
- [ ] Полный cold/warm whole-compiler baseline (малый A/B corpus уже добавлен), память/аллокации, interleaved
  comparisons, confidence intervals, adversarial/big-project corpus.
- [ ] Измерить дополнительную цену exact cache inputs/layout snapshots и решить
  вопрос ограничений cache по bytes, не только по числу записей.

### P1 — частично

- [x] `expr_children`: borrowed ExactSize + DoubleEnded iterator, fixed inline
  storage для 0–4 operands и borrowed slice для широких nodes; без Vec на expression.
- [x] Итеративный structural **и** target-capability traversal.
- [x] Bottom-up scalar result classes, вычисляемые один раз на expression, без
  повторной рекурсии из каждого use site.
- [x] Один function directory на проверку; calls больше не ищутся линейно.
- [x] Scratch tasks/type stack/parameter marks переиспользуются между functions
  в пределах одного verify call; CFG dense IDs проверяются диапазонами.
- [x] Checked scalar two-leaf fast path с сохранением depth/work accounting.
- [x] Default work/depth ceilings, проверки широких bodies/expressions/CFG и
  лимитов frame; они защищают и оставшиеся рекурсивные downstream consumers.
- [x] Добавлены проверки CFG return presence/class, branch condition class и
  dynamic SIMD length slot; не ослаблены прежние проверки.
- [x] Negative tests resource/depth, CFG return ABI; iterator order/len tests.
- [ ] Полный exhaustive intrinsic signature/schema catalogue: arity/capability уже есть, operand/result types, effects и ABI ещё неполны.
- [ ] Завершённый аудит budget accounting для всех metadata и внешних входов;
  frontend/codegen/oracle stack/resource limits — отдельные незакрытые задачи.
- [ ] Полный reference-vs-fast checker corpus и performance acceptance gates.

### P2 — историческая borrowed-seal граница (расширение описано выше)

- [x] `VerifiedProgram<'a>` и `TargetVerifiedProgram<'a>` с закрытыми полями.
  Shared borrow связывает receipt с точным SIR и исключает его изменение,
  пока receipt используется. Ни clone всего program, ни hash для receipt не нужен.
- [x] Emitters принимают target-bound receipt без повторного structural traversal.
  Target нельзя подменить отдельным аргументом; wrong-emitter token отклоняется.
- [x] Raw emitter APIs остаются checked adapters; public bypass-конструктора нет.
- [x] Main/test compile pipelines используют receipt при эмиссии; снят один
  дублирующий initial verifier (он остаётся на входе optimizer).
- [x] Encoding-range gates сохранены после machine layout.
- [x] Compile-fail test mutation-while-borrowed, raw-vs-sealed byte equality,
  wrong-target и corrupt-new-revision tests.
- [ ] Ownership-based immutable function revisions/FrozenEnv, COW snapshots,
  проверка dependencies между compilations и handoff из optimizer без повторных scans.
- [ ] Транзакционные edit APIs и проверка stale revision receipts после remap.

Borrowed seal — более узкий механизм, чем будущий immutable revision cache.
Он сертифицирует только текущие инварианты `sir_verify`, **не** полный lifetime/
initialization/semantic/ABI proof. Full scans между optimizer phases пока остаются.

### Историческая подготовительная часть P6

- [x] Структурированный oracle API `Comparison::{AgreeOnCase,Mismatch,Inconclusive}`.
- [x] Inconclusive сохраняет результаты/причины обоих запусков; две одинаковые
  ошибки или fuel exhaustion не становятся equality proof.
- [x] Независимые одинаковые fuel budgets обоих запусков; legacy trust adapter
  использует этот API и сохраняет прежнюю семантику 0=inconclusive.
- [x] Scalar bytecode engine и explicit stacks добавлены в текущем продолжении.
- [ ] Полные observations, memory/FP models и portable replay ещё не реализованы.

## Остальные этапы

| Этап | Статус |
|---|---|
| P3 Typed IDs с owner/revision во всём SIR | Не закрыт; snapshot FuncId/LocalId и checked arena есть, внутренний SIR не мигрирован |
| P4 Complete validity / logical vs physical types | Существенно расширен; [точный статус](P4_VERIFICATION_STATUS.md), не закрыт |
| P5 Transactional delta dependencies | Whole-program transactional fallback есть; incremental dependency domains не реализованы |
| P6 Independent oracle engine | Tree + scalar bytecode VM работают; полный coverage и speed gate не закрыты |
| P7 Witness checker / capsules | Whole-function scalar capsules есть; witness checker и portable replay не реализованы |
| P8 Collections / invalidation / lifetimes | Частично. Семантика D1–D7 принята ([SPEC §3.1b](SPEC.md)); source-level тесты grow/free/escape/alias/defer смержены (#258, #259, #260, #262); матрица [p8_invalidation_fixtures.md](../benchmarks/p8_invalidation_fixtures.md) — построчные пины TBD. **Закрыт по gate §13 в скоупе волны с RM-исключением** (см. [матрицу](../benchmarks/p8_invalidation_fixtures.md)): remove — контракт D2 без операции в языке, remove-тест — обязательство пакета введения remove, не блокер P8 (решение coordinator от 2026-12-29). Ограничения: lifetime-disjoint fail-closed; aggregate/resource — E0114 |
| P9 Memory/FP/machine execution coverage | Не закрыт; ARM/RV execution CI отсутствует |
| R1 Host/runtime среда на Golda ([план](GOLDA_FULL_REWRITE_PLAN.md), [acceptance ledger](GOLDA_R1_ACCEPTANCE.md)) | IN_PROGRESS, не done (main 1ee46a4). Linux increments 1–14 и этапы 1–4 смержены; срезы A2 (E0905 для всех бюджетных превышений, канон глубины 256), A4 (runtime mulhi, выравнивание ref/VM), A5 (C1 binding, resolve=14), A3 (source_graph), A6 (mmap-frame), A7 (parity corpus, реестр дефектов пуст) смержены. Открыто: E-7 большие inputs; C1/C4 Windows driver и binding; C2 stack probe >2 MiB; C5 bit_reverse runtime; child env policy; Windows clock/chmod/capture. Контракты C1–C5 — ◐ |
| P10 Release/performance/coverage + migration gate | Заблокирован незавершёнными этапами выше |

## Следующий шаг по зависимостям плана

Довести P0 measurement corpus и P1 schemas/reference tests, прежде чем объявлять
их завершёнными. Затем развивать P2 на уровне immutable function revisions и
согласованного environment. Не заменять оставшиеся full scans произвольными
`changed=false` flags и не выдавать раннюю borrowed-seal оптимизацию за P5.

## Историческая проверка предыдущей итерации

- `cargo test --quiet`: 5 unit + 62 compiler + 15 safety tests, 2 compile-fail
  doctests — все проходят.
- `cargo test --release --quiet`: тот же набор проходит.
- `verify-ll1`: 124 / 333 / 1372, 0 conflicts.
- `prove`: 131 681 finite bitvector cases; не доказательство всего компилятора.
- `fuzz 1000`: 1000/1000, с native Linux x86-64 execution.
- `git diff --check`: чисто.

В процессе обнаружилась существующая sandbox-flakiness ETXTBSY при немедленном
запуске только что записанного бинарника. Два прямых test execution sites переведены
на ограниченный retry только errno 26; другие ошибки/ненулевые exits не маскируются.
