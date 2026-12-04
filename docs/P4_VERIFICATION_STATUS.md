# P4: типы, initialization, ABI и regions

Дата: 2026-11-28. **Существенное расширение реализовано, полный P4 пока не закрыт.**
Незакрытые acceptance gates без сужения scope: [P4_COMPLETION_GATES.md](P4_COMPLETION_GATES.md).
Обязательный `verify_program` вызывает все перечисленные ниже проверки; это не
неподключённые prototype APIs. `VerifiedProgram`/`VerifiedRevision` сертифицируют
только перечисленные реализованные инварианты, не более сильное свойство.

## Актуальное продолжение: typed aggregate / owner / field snapshots

Nominal SRET + typed ABI lanes, independently checked output/pair boundaries,
field-sensitive loan plans, aggregate-local/by-value replay snapshots и owner
retirement реализованы в bounded модели. Shared referent encoding/freeze сохраняются
через recursive aggregate outputs. **508 tests debug/release + release confirmation**; 256 owner-word и 128
aggregate-field schedules используют отдельные Rust-модели. Полный договор,
ограничения и логи: [TYPED_AGGREGATE_OWNER_CONTRACTS.md](TYPED_AGGREGATE_OWNER_CONTRACTS.md).

**Полные пункты 1–2 ещё не объявлены закрытыми:** general guarded/recursive loan
fixed point, allocation summaries, общий output-origin theorem и финальный audit
остаются открыты. Ниже сохранена история предыдущих проверенных точек, поэтому
их counts/перечни ограничений относятся к указанным этапам, а не заменяют текущий статус.

## Реализовано

### Recursive argument / byte snapshots

Ordinary/mutual recursion различает точные actual arguments и initialized-byte
inputs. Идентичный active context закрывается no-new-writes induction, не
optimistic summary; finite differing contexts раскрываются под shared budgets.
Memo inference не закрывает checked reads. Numeric LEA сохраняет recursive
arguments после O1 без pointer laundering. **459 tests debug/release**, release log:
`tmp_bench/p4_recursive_release_final.log`; 6 новых tests, 768 independent
schedules и recursive writer native O0..O3. General relational/aggregate
recursive proofs остаются открытыми; контракт:
[RECURSIVE_SNAPSHOT_CONTRACTS.md](RECURSIVE_SNAPSHOT_CONTRACTS.md).

Предыдущая проверенная точка:

### FP edge semantics, baseline software FMA и inspection gates

Исправлены native/CTFE расхождения FloatToInt, minmax NaN/zero, SSE2 rounding
и binary32-seeded rsqrt. Добавлен integer-only correctly-rounded software FMA
для scalar/loop FMA на baseline. Tree/VM oracles независимо поддерживают FP;
NaN arithmetic с unspecified payload не принимается как proof. Проверки полного
logical/target seal добавлены в disassembly и code-size APIs.
**453 Rust tests debug/release**; финальный release log — `tmp_bench/p4_fp_release_final.log`.
Контракты/границы: [FP_MACHINE_CONTRACT.md](FP_MACHINE_CONTRACT.md),
[PHASE_GATE_AUDIT.md](PHASE_GATE_AUDIT.md). Остальные P4 gates остаются открытыми.

Предыдущая проверенная точка:

### Guarded memory contracts и physical aggregate arguments

Новый `sir_memory_contracts` специализирует CFG helpers по actual descriptor/
numeric snapshots. Reads проверяются после fixed point; definite bytes
пересекаются на guards/returns. Поддержаны partial readers/writers и возврат
subviews; неизвестная обычная рекурсия имеет full-input fallback без fake writes.
Новый `sir_physical_abi` проверяет реальные lane shapes: aggregate parameters
передаются by value, включая packed tails и register/stack boundary. Исправлены
aggregate Select assignment и tail snapshots. `str_trim` требует payload init;
store с неизвестной semantic length не получает must-write fact.
**437 Rust tests debug/release**, включая 38 новых integration + 2 unit tests,
130 ABI native binaries normal/diagnostic и 4 memory-helper binaries O0..O3.
Общие erased/nested aggregate, recursive loans/effects, refinements и FP gates
не закрыты: [GUARDED_MEMORY_AND_PHYSICAL_ABI.md](GUARDED_MEMORY_AND_PHYSICAL_ABI.md).

Предыдущие проверенные точки:

### Object generations и shared indirect byte masks

Resolved descriptors содержат object set, generation snapshot и absolute byte
offset вместе с extent/encoding/mutability. Mandatory lifetime CFG переносит
object-keyed initialized-byte masks, общие для direct и indirect array accesses;
weak alias stores не инициализируют все targets, а CFG merges пересекают bits.
Active generation retirement и sticky old-snapshot invalidation сохраняются при
free/rebind/repeated allocation sites. Исправлен numeric-fact union leak.
**397 Rust tests debug/release**, 29 новых integration tests, 3 unit tests и
4 новых native binaries O0..O3. Conservative calls не выдумывают byte summaries.
Erased/aggregate ABI и general interprocedural relations остаются открытыми:
[OBJECT_GENERATIONS_AND_BYTE_MASKS.md](OBJECT_GENERATIONS_AND_BYTE_MASKS.md).

### Независимые scalar ranges / nonzero / enum tags

Mandatory `sir_ranges` проверяет scalar assignments/calls/returns, control-flow
facts, signed division hazards и operational sign/divider annotations без
доверия этим annotations. Lowered signatures сохраняют unary `requires` ranges;
типизация запрещает implicit enum iterator writes. Sparse enum tags и narrow
integer argument representations проверяются отдельно от register classes.
**365 Rust tests debug/release**; 32 новых integration tests и 2 unit tests,
включая 8 native binaries и независимый finite machine arithmetic evaluator.
Покрыта замкнутая по исходящим calls scalar часть; coverage counters явно
показывают непокрытые functions. Aggregate/indirect facts, relational contracts,
полная proof/equivalence цепочка и весь P4 **не закрыты**. Точный контракт:
[SCALAR_RANGE_VERIFICATION.md](SCALAR_RANGE_VERIFICATION.md).

### Shared scalar references и dependent core

Logical `Ref` отделён от erased Fat carriers; mandatory CFG/lifetime verifier
проверяет shared-origin freeze с backward last-use liveness. Поддержаны scalar
referents, generic parameters, returns of caller borrows, aliases и rebinding.
Добавлено отдельное bounded dependent ядро с Pi/Sigma, universes, Eq/transport,
Nat induction и source declarations. Оно пока **не** сертифицирует runtime
range/array/ABI facts. **331 tests debug/release**; точный scope:
[SHARED_REFERENCES_AND_DEPENDENT_TYPES.md](SHARED_REFERENCES_AND_DEPENDENT_TYPES.md).

### Descriptors / checked heap continuation

Known descriptor extents/stride/encoding/readonly и length snapshots проверяются
в общем CFG lifetime pass, включая typed boundaries. x86 allocator проверяет
размеры/exhaustion до публикации; SliceFromBuf проверяет runtime capacity.
Constant offsets/subslices уменьшают доступный extent; bounded guarded packs
сохраняют корреляцию Option/Result arms. Исправлены atomic RMW skip branches.
**301 Rust tests debug/release**; общий indirect byte certificate ещё не готов.
Полные гарантии и ограничения: [DESCRIPTOR_BYTE_VALIDITY.md](DESCRIPTOR_BYTE_VALIDITY.md).

### Типы и metadata

- `sir_layout.rs`: итеративная проверка каталога типов, duplicate type/field/variant
  names, неизвестных nominal типов, циклов named layouts, ширин integer types,
  inverted intervals, overflow array/struct/layout arithmetic, минимального
  local storage. Нулевые SROA-retired slots разрешены как metadata, но не как
  используемое хранилище. Metadata проверяется до рекурсивных legacy потребителей.
- `sir_verify.rs`: все `Type` имеют register/result class; `bool` и `int` различны,
  `F32` больше не выпадает из проверки. Проверяются scalar operators, FP operands,
  FMA, intrinsics, print tag/value pairs, индексные операнды и load widths.
- `sir_types.rs`: отдельная проверка nominal identity, array shape, field types,
  call/return/assignment compatibility, элементов slice и запрета immutable →
  mutable escalation. Тип выражения не подменяется типом destination.
  Element storage encoding инвариантен: integer signedness/width, f32/f64,
  nested shapes и stored slice mutability не стираются до scalar register class.
  Outer mutable → immutable slice downgrade разрешён. Сравнение iterative,
  без recursion/heap worklist; refinements не доказываются этим сравнением.
- Typed SliceGet/SliceSum сверяют integer encoding и element bytes; f32 load flag
  и SliceSubslice stride сверяются с typed element. Noninteger sum отклоняется.
  SliceFromArray сверяет literal storage extent/address form; x86 ArrayRepeat
  view поддержан вместо null fallback. Erased carriers остаются отдельным gap.
- `intrinsic_contracts.rs`: exhaustive operand/result-схемы всех 151 `StdFn`,
  включая dependent `BlackBox`/`GetOr` results и явные lowered fat-pointer carriers.
  Generic source calls проверяют operand types до lowering (`E0113`);
  повреждённый SIR отклоняется с `E0901`.

### Definite initialization

`sir_init.rs` строит явный граф исполнения и использует intersection на входах
узлов. Для циклов/CFG сначала вычисляется fixed point, затем проверяются reads;
первый оптимистичный обход не выдаётся за доказательство.

Поддержаны structured branches/loops/switch, `break`/`continue`, CFG entry/jumps/
branches/returns/ExitCfg, завершённые predecessors, short-circuit/Select,
aggregate initialization, individual qwords, range/reduction iterators,
RuntimeDivMagic metadata reads и self-tail re-entry. Unreachable CFG reads не
становятся reachable только потому, что block лежит в каталоге.

Dynamic stores не доказывают initialization неизвестного элемента. Sub-word
stores в direct packed arrays (`i/u1..32`, `f32`) устанавливают по одному fact
на физический byte элемента, не объявляя initialized соседние байты. Whole-array
reads требуют logical bytes, без frame padding. Scalars/qword arrays сохраняют
word facts. Indirect views этим pass не сертифицируются. Partial/dynamic SIMD writes не
инициализируют весь destination; FMA читает старое значение destination.

Лимиты: 1M graph nodes/pending tasks, 1M storage facts, максимум 64 MiB dense
incoming bitsets, 20M solver/edge word-work units. Исчерпание — `E0901`, не success.
Straight-line path не создаёт per-node incoming snapshots.

### SIMD contracts и word-level effects

`src/sir_simd.rs` — обязательный gate через `sir_types`, не frontend-only hint:

- Все sources и elementwise destination — local arrays с qword lanes. Integer
  operations требуют Int/64-bit BitInt, float operations — f64, не F32. Packed,
  Bool и aggregate lanes отклоняются. Bitwise `CopyFillI64` разрешён для f64, но
  не для неявного integer↔float преобразования.
- Проверяются source B arity, совпадение lane kinds, `len <= array length` каждого
  operand, checked signed byte extent и integer-qword dynamic length slot.
  Это проверка declared storage capacity; annotation interval не является proof.
- Статический prefix loop читает/инициализирует именно `len` qwords, не весь
  array. Dynamic-length loop консервативно требует initialization source prefix
  до cap, но не устанавливает даже первый destination bit (zero iterations
  допустимы). FMA читает прежний destination prefix. Cap 0 — no-op без reads/writes.
- Regions переносят origins **в destination word facts**, а не только в aggregate
  summary. Это исправляет подтверждённую регрессию: vector copy pointer слова
  мог терять frame-origin при последующем Index. Для dynamic length используются
  weak effects на весь prefix cap. До **262144 source-word transfers/program**;
  превышение — E0901, не урезанный анализ.
- `DotI64/DotF64` имеют checked scalar destination shape, но **не поддерживаются
  x86 emitter**. Target gate теперь выдаёт E0902 вместо прежнего silent no-op.
  Это отказ от не реализованной операции, не новая реализация dot reduction.
  ARM/RV SIMD по-прежнему вне validated target subset.

Новые native tests проверяют scalar/AVX2 paths, tails, in-place aliases и runtime
length clamping; это **не** общее доказательство FP rounding/FMA equivalence,
векторизатора или machine encodings. Bounded x86 contraction policy теперь явная; общий FP equivalence proof
остаётся открыт (см. FP_MACHINE_CONTRACT.md).

### Реальные исправления lowering/ABI/optimizer

1. Удалена blanket совместимость logical `bool` ↔ `int`.
2. У heterogeneous SRET small-array SROA больше нет права превращать bool payload
   в якобы logical int local. Консервативный фильтр сохраняет carrier в памяти.
3. Frontend явно пакует bool в 0/1, FP через `FloatToBits`; caller явно восстанавливает
   bool через `!= 0`, FP через `BitsToFloat` при scalar struct SRET reconstruction.
4. Expression inliner создаёт argument temporaries с типом параметра callee,
   а не всегда `int`. Именно усиленный verifier обнаружил эту потерю типов.
5. x86 user-call lowering берёт одно-/двухсловность параметров из проверенной
   сигнатуры callee, а не из синтаксической формы аргумента. `Select` строки,
   например, не должен случайно становиться однословным аргументом.

Это internal Golda ABI: FP scalar words передаются через GP representation;
`str`/slice занимают два слова. Проверки не предполагают стандартный SysV float ABI.

### Origins / frame escape

`sir_regions.rs`: консервативные монотонные interprocedural summaries для return
и записей в память параметров, worklist с учётом caller/callee dependencies.
Отдельно отслеживаются value и memory origins; lowered raw-pointer operations
не должны автоматически стирать происхождение указателя. Для local aggregates
создаются word-sensitive facts, чтобы pointer и соседняя длина не сливались при
обычном struct/SRET копировании.

Проверяются наблюдаемые escapes текущего frame/buffer через return, indirect
external store, callee и self-tail edge. Borrow из caller допускается, возврат
среза локального массива — нет, в том числе после `RawPtr`/`FatPtrMake` и через
identity callee. Возврат длины локального среза допустим.

Лимиты origins: 63 параметра/function (раздельные symbolic value/memory bits),
262144 storage-word facts, 20M solver evaluations. Это самостоятельные лимиты
анализа, не расширение ABI target capability. Параметрический лимит отклоняет
вход, а не выдаёт неполный summary. Scalar-only программы без memory expressions
не требуют построения origin graph.

### Новое продолжение: local owner/borrow lifetime

`sir_lifetime.rs` подключён к тому же execution CFG, что definite initialization:
отдельного упрощённого structured-only обхода вместо CFG semantics нет.

- Moves через binding, return, linear callee parameter, `BlackBox`, self-tail
  edge и consuming intrinsics снимают доступность прежнего owner. `FreeBuf`,
  release capability и DMA submit/complete/free имеют явный consuming contract.
- Must-live факты проверяют законность использования; **may-live** факты отдельно
  ловят возможную утечку/перезапись owner на одном из predecessors. Intersection
  initialization не используется как доказательство отсутствия утечки.
- `SliceFromBuf` создаёт loan от стабильного local owner. Освобождение, move и
  rebinding инвалидируют уже сохранённые aliases, включая локальные копии,
  raw-pointer roundtrip и вложенные local aggregate payloads. Числовой результат
  load/sum не удерживает адресный loan контейнера, но сохраняет loans загруженного
  payload. Доказанно чистая length metadata не удерживает loan.
- Новый allocation/borrow не оживляет старое значение alias. Fresh borrow
  перезаписывает только свой destination; invalidation старых snapshots остаётся.
- На loop/CFG вычисляется fixed point до проверки uses. Tail re-entry сбрасывает
  старые local snapshots и устанавливает новое ownership parameter state;
  borrow от local owner через tail edge консервативно запрещён.
- Sibling read/consume conflicts отклоняются независимо от порядка вычисления
  backend fast path. Это консервативный отказ, а не обещание нового порядка
  вычисления языка. Для однозначного valid code операции можно разделить statements.
- Discarded linear rvalues и borrow свежего resource rvalue без стабильного owner
  отклоняются. Linear resource fields/array/slice elements пока fail-closed:
  per-field/per-element ownership tracking не реализован, их нельзя копировать
  как обычные copyable aggregates.

Лимиты lifetime: 128 direct owner locals, 64 MiB incoming states на границах basic blocks,
20M value-work units с учётом edges. Scalar-only functions не создают lifetime
value states. Исчерпание — диагностический отказ, не skipped check.

### Продолжение: indirect-memory loans

- `Value` разделяет `loans` (зависимость от поколения owner), `places` (возможные
  backing objects) и invalidation snapshot. Memory cell хранит payload, не адресный
  loan своего контейнера: чтение обычного числа не заимствует buffer.
- Отдельные cells для local arrays/structs/resources и allocation rvalues;
  cell 0 объединяет caller/global memory. До **127 local/temp objects**; превышение
  лимита отклоняется с E0901. Scalar-only helper без memory operations по-прежнему
  не строит lifetime states; memory-only helper проверяется и без direct owner.
- Store/load через buffer, slice/subslice, DMA, atomics, direct aggregate operations,
  BufCopy/BufFill и vector loops сохраняют payload loans. FMA проверяет также
  прежний destination payload, dynamic vector length — отдельный read. Move/free/rebind
  инвалидируют и memory payloads, и уже загруженные snapshots. Direct array access
  и slice access используют один backing object.
- Updates в существующую память — **weak joins**, без per-offset kill. Нулевой
  overwrite не доказывает исчезновение старого pointer payload. Fresh allocation
  получает чистый payload, но не оживляет aliases прежнего owner generation.
- Calls объединяют reachable argument memory, консервативно моделируют возможные
  записи (кроме доказанно read-only callees, см. ниже) и возвращаемый payload. Return/tail проверяют transitive reachable loans;
  запись local-owner loan в external memory запрещена. Это не precise summaries.
- ABI-flattened pointer words могут иметь тип Int, поэтому все нелинейные параметры
  консервативно получают external-place provenance. Это **не доказательство**
  pointer validity/bounds и не typed descriptor. Неизвестный literal place при
  indirect access, а также loan-bearing payload неизвестного reference intrinsic
  отклоняются, а не считаются пустой безопасной памятью.
- Длина, содержащая pointer loan, в FatPtrMake/SliceFromBuf/subslice и allocation
  size требует отсутствующего typed metadata/header contract и отклоняется.
  Unknown call results не теряют возможные header loans через BufLen/RawLen.
- Для экономии памяти solver хранит incoming snapshots на границах basic blocks,
  но выполняет transfer и итоговую проверку **каждого** event, включая loop/CFG
  fixed points. Общий лимит 20M work units и fail-closed budgets сохранены.

### Transitive read-only memory effects

`src/sir_effects.rs` выводит summaries из **текущих bodies всей программы** после
structural/logical validation, перед initialization/lifetime:

- Summary — `may_write`, а не `is_pure`. Scalar bindings не являются writes в
  argument-reachable memory; stores, aggregate initialization/assignment, nonzero
  vector loops и потенциально mutating intrinsics отмечаются как writers.
  Все 151 intrinsic классифицированы exhaustive match без wildcard; добавление
  варианта требует решения. ArraySort/ArrayReverse — writers вопреки `is_pure`.
- Reverse-call worklist распространяет writer effect транзитивно. Recursive SCC
  без write sites может быть read-only; один writer делает writers всех callers
  SCC и внешних wrappers. Не делается предположений о termination или purity.
- Scan включает nested call operands, structured bodies/conditions, CFG statements
  и terminators, Select arms и tail-call arguments. Unreachable write sites также
  включены: это may effects, а не path-feasibility proof.
- Для доказанного read-only user-call lifetime **не делает вымышленный writeback**
  объединённых argument loans во всю reachable argument memory. Возможные reads
  по-прежнему проверяют invalid payload; результат сохраняет прежнее conservative
  объединение loans аргументов и reachable payloads. Ownership moves/consume,
  external stores и return/tail checks этим summary не отменяются.
- Для writer/неизвестного summary сохраняется weak writeback во все reachable
  argument objects. Точный write-set, parameter/field sensitivity и зависимости
  returned loans пока не вычисляются. Даже локальная aggregate mutation может
  сделать весь callee writer: намеренно консервативно.
- Summaries не кешируются между revisions; смена callee body при прежних имени/
  сигнатуре всегда пересчитывает эффект. Отсутствующий summary означает writer.
- Scan и propagation имеют отдельные work budgets `VerificationLimits.max_nodes`
  (default 1M каждый), обходы итеративные, граф O(functions + call sites).
  Исчерпание — E0901, не частичный readonly результат. Если structural statistics
  доказывают отсутствие user-call expressions, summary graph не строится; никакой
  consumer такого summary в программе нет. Tail-self edges используют свои rules.

Это transitive effect subset, **не general precise loan contract**. Для callees
без описанного ниже leaf contract result loans остаются консервативными.

### Предыдущая итерация: parameter-sensitive leaf contracts

Дополнительно `sir_effects` строит bounded contracts для **ограниченных
straight-line leaf helpers**. Это не blanket вывод precise summaries для любого CFG.

- Две symbolic bitsets: зависимости от **значений** параметров и от их
  **transitive reachable memory payloads**. Constant return не наследует loans
  неиспользуемых аргументов; `return param_i` наследует только выбранный аргумент;
  scalar load наследует payload loans, а не loan адреса контейнера.
- Contract хранит упорядоченный список `(destination parameter, value dependencies)`.
  Caller применяет weak updates только к memory places этого destination, а не
  ко всем аргументам. Посторонний pointer argument не загрязняет numeric store.
- Dependencies подставляются **последовательно**: следующий store/return-load
  видит предшествующие writes, включая aliases между разными параметрами. Memory
  dependencies транзитивны; частичный overwrite по-прежнему не удаляет старый loan.
- Generic call precheck по-прежнему проверяет весь reachable argument payload на
  invalidation. Contract не разрешает stale reads и не отменяет ownership,
  external escape, region или initialization checks. Возможны conservative отказы
  даже при неиспользуемом invalid argument payload.
- Поддержаны parameter/literal expressions, scalar arithmetic/Select и небольшой
  явный whitelist descriptor/load intrinsics; direct-parameter stores и один
  final return. **Каждый** operand offset/count также проверяется: nested call/
  write не может исчезнуть из effect certificate.
- Нет contracts для user-call composition/recursion, branches/loops/CFG, local
  bindings, hidden-slot expressions, aggregate/linear/SIMD parameters и неизвестных
  intrinsics. Для них целиком сохраняется прежний may-write/read-only fallback,
  в том числе conservative result loans. Unsupported не означает empty dependency.
- Максимум 63 parameters и 64 stores/contract. Превышение certificate shape limits
  использует прежний проверяемый fallback; отдельный extraction work budget —
  `VerificationLimits.max_nodes` (default 1M) на программу, исчерпание даёт E0901.
  Certificates не переживают verification run/revision и не являются caller hints.

Это parameter-sensitive **object-level** subset. Field/offset precision, ABI typed
pointer validity, byte initialization и general interprocedural loan fixed point
этим изменением не доказываются.

### Текущая итерация: snapshot plans и acyclic composition

Параметрические bitset contracts предыдущей итерации заменены на bounded abstract
plans в `src/sir_param_contracts.rs`. Transitive `may_write` analysis сохранён.

- Value IDs обозначают **snapshots**, а не отложенные queries финального состояния
  памяти. Plan содержит Input/Clean/Join/Load/Store operations; subsequent stores
  не меняют уже загруженный результат. Local Let/Assign обновляют environment,
  но прежний snapshot остаётся отдельным value ID.
- Планы ациклических callees композиционно разворачиваются с checked operand-ID
  remap. Worklist разрешает их в любом порядке function directory. Recursive SCC
  не получает certificate из предположения, что его собственные facts пусты:
  сохраняется прежний conservative fallback.
- Side-effectful calls разрешены как самостоятельный statement, RHS binding или
  final return, но **не как sibling operand** более крупного выражения. Разные
  backend evaluation orders не сертифицируются одним произвольно выбранным order.
  Все argument expressions такого call должны иметь supported non-writing plans.
- Result-only structured If/Switch поддерживают environment joins и early returns.
  Terminated predecessor не участвует в local initialization/environment merge.
  Conditions всё равно проверяются на invalid loans caller precheck-ом; loan от
  condition не становится автоматически loan возвращаемой константы.
- **Conditional memory пока не поддержана:** если plan с If/Switch содержит Load
  или Store, он целиком отклоняется в пользу старого conservative effects fallback.
  Иначе eager replay стал бы читать null/default pointer неактивного ADT arm.
  Именно существующая zero-copy ADT native regression обнаружила это ограничение;
  arbitrary speculative loads не выданы за guarded-memory proof.
- При replay каждое Load получает текущий payload, Store делает weak update только
  своего адресного snapshot. Unknown indirect place отклоняется, invalid read/store
  даёт E0901. Existing generic invalid-reachable-payload precheck сохранён.
- Plan limits: 63 parameters, 64 stores, 512 operations/pending tasks, 1024 local
  environment slots, максимум 64 switch arms. Size/shape unsupported использует
  **целый прежний fallback**, не truncated plan. Default 1M extraction/graph/remap
  work units на программу; environment merges также учитываются. Exhaustion E0901.
  Lifetime solver дополнительно списывает work для replay operations × memory cells.
- Loops, arbitrary CFG, recursive loan contracts, aggregate/linear/SIMD parameters,
  hidden-slot и unclassified intrinsic operations ещё не получают такие plans.
  Metadata clean-length extraction из result conservatively не предполагается.

Это расширение interprocedural subset, **не полное завершение P4**. Следующий
фундаментальный gate — typed descriptors и связанный byte-validity/init analysis,
а не переименование текущих alias bitsets в full pointer proof.

### Ускорение без изменения safety scope

- Последовательный execution graph не требует per-block incoming states или
  unchecked transfer/replay: каждый reachable event проходит checked transfer
  один раз с прежним fuel/state/place/owner limits. Для CFG joins/loops остаётся
  fixed-point path. Stop на terminal не делает unreachable code reachable.
- Scratch plan stack переиспользуется только внутри одного function verification;
  builder operands заимствуются, task/value/remap buffers очищаются между uses.
  Прошлые argument loans и value IDs не могут стать фактами следующего call.
- Effects и composition используют один exhaustive reverse-call graph, связанный
  с тем же immutable input текущего run. Отдельный plan dependency scan удалён;
  source/body/type/effect checks не пропущены.
- Независимые generation traces сравнивают sequential path и forced empty-diamond
  CFG path. Дополнительные tests ловят меж-call scratch/remap contamination.
- Paired A/B full verifier показывает p50 −18…−25% на большинстве memory fixtures,
  calls128 −9.3%; это не whole-pipeline overhead proof. Методика и все значения:
  [SAFETY_BENCHMARK.md](SAFETY_BENCHMARK.md), последний раздел.

## Что НЕ реализовано и почему P4 остаётся открытым

- Полная независимая ownership/loan/region система всё ещё отсутствует.
  Реализован описанный выше local/indirect owner-loan subset с object-level
  memory cells, но не arbitrary byte aliases, collection invalidation или precise
  interprocedural loans.
  Перемещение owner консервативно инвалидирует его loans вместо переноса borrow
  на новый owner; неизвестный callee result сохраняет loans аргументов. Возможны
  отказы для корректного кода. Definite initialization не заменяет byte-memory
  validity или семантическую модель всех resource operations.
- Полностью typed pack/unpack IR. `FatPtrMake` и buffer-based slices остаются
  erased physical carriers; тип элемента может задаваться контекстом, а не
  восстанавливаться из проверенного pointer descriptor. Произвольные raw-word
  laundering/forged length/pointer случаи этим анализом полностью не доказаны.
- Полные field-sensitive interprocedural summaries для всех memory effects и
  aliasing. Parameter-sensitive plans поддерживают bounded acyclic composition,
  но guarded memory/loop/CFG/recursive loan solver отсутствует. Поля объединяются;
  возможны консервативные отказы.
  Отдельные origin transfer rules — модель анализа, не доказанная memory semantics.
- Refinement validity (range/nonzero/enum tag), полный FP/NaN/flags/conversion
  matrix, software FMA, aggregate-by-value ABI и machine lowering equivalence на
  всех targets. Bounded x86 contraction/rounding policy реализована отдельно.
  SIMD operand/storage shape проверяется; reserved dot reductions не реализованы.
- Полный byte-level initialization proof для indirect/aggregate memory: direct
  packed scalar arrays уже имеют byte facts, но definite-init анализ не связывает
  их с произвольными raw/slice views и не проверяет все heap/slice bytes.
- Performance gate ≤3%/≤5%. Новые проверки имеют заметную цену; никакого
  «практически бесплатно» по текущим результатам не заявляется.

Для полного закрытия нужны явные typed physical descriptors с provenance,
полная interprocedural ownership/loan модель и byte-memory contracts. Ослабление проверок или
объявление erased carrier полноценным logical type не является заменой.

## Проверка этой итерации

- Новый `tests/p4_verify_tests.rs`: **17 тестов**, включая malformed metadata,
  scalar/FP/intrinsic types, nominal ABI, slice mutability, diamonds, loop/CFG
  fixed points, unreachable blocks, per-word initialization, dynamic stores,
  SIMD partial writes, interprocedural/raw-pointer frame escapes и native
  двухсловный call через `Select`.
- Дополнительный exhaustive unit test проверяет наличие согласованной схемы
  operands/result для всех 151 intrinsic.
- `tests/lifetime_tests.rs`: **27 тестов** direct owners, moves/free, branch
  leaks, loops/CFG, raw aliases, generation/reborrow, DMA, tail re-entry,
  source rejection и valid all-tier compilation. Один из тестов независимо
  перечисляет **1024** acquire/read/free/nop traces длины 5 и сравнивает результат
  с маленькой reference state machine; это конечная проверка, не full proof.
- `tests/indirect_loan_tests.rs`: **30 тестов** store/load/snapshot, aliases,
  arrays, copy/fill/atomic/vector, owner generations, branch/loop/CFG, calls,
  transitive/return/external escapes, metadata laundering и memory-place budget.
  Включены независимый перебор **1024 store/load/free/use traces** длины 5 и
  native Linux x86-64 pointer-payload roundtrip с stdout `7\n`.
- `tests/simd_contract_tests.rs`: **13 тестов**, включая shape corruption,
  initialization prefixes, zero/dynamic counts, frame-origin laundering,
  fail-closed expansion budget и unsupported dot emit. Native tests используют
  отдельную scalar model с wrapping integers. На этом AVX2 host выполнены **466**
  binary runs (baseline scalar + AVX2), включая f64 qword-copy/tails на точно
  представимых operands; на host без AVX2 эта часть явно не запускает AVX2.
- `tests/memory_effect_tests.rs`: **39 tests** read-only helpers, transitive/SCC
  effects, false is_pure metadata, stale payloads, selected/constant/loaded results,
  destination/value parameter dependencies, sequential/aliased writes, nested
  effects, CFG fallback, revision body edits и два native stdout `7\n` regressions.
  Один test отдельно сверяет **2048** store/alias/return schedules с независимой
  two-cell boolean weak-update reference model. Добавлены **1250** snapshot/store/
  alias schedules, acyclic remap, local reassignments, result-only branches,
  recursive fallback и native composed-load-before-store regression. Ещё два
  tests проверяют изоляцию переиспользуемых replay scratch и callee remap IDs.
- Четыре plan unit tests проверяют extraction budget, unsupported-form fallback,
  границу 64/65 stores, 512-op exponential composition cap, environment/pending
  limits, recursive unresolved contracts и backward operand-ID references.
- Четыре effect unit tests включают **327680** сравнений worklist с независимым
  repeated-scan reference: все **65536** направленных графов из четырёх функций,
  каждое из четырёх положений одного writer и отсутствие writer. Это finite
  graph-solver oracle, не независимый proof AST traversal/intrinsic semantics.
- Performance regression test дополнительно сравнивает **256** generation traces
  с independent model одновременно на sequential и forced general CFG paths.
- `tests/packed_init_tests.rs`: **6 tests**, **8448** сравнений с отдельной byte-mask
  моделью, соседние элементы/динамические записи, CFG meet/backedge, reads до write,
  граница 64 facts, full initializer/parameter facts и fail-closed byte-fact budget.
  **6 native x86-64 binaries** проверяют partial local writes для u1/u8/u9/u16/u23/u32.
- `tests/storage_contract_tests.rs`: **10 tests**, **34848** complete-verifier
  comparisons с независимым каталогом encoding keys на return/call boundaries;
  nested arrays/slices, assign/field/tail/select edges, typed descriptor corruptions,
  array extent/address forms и native ArrayRepeat-view binary (exit 7).
- `tests/fp_contract_tests.rs`: **10 tests**, exact/strict/fast-math CPU matrix,
  target-receipt/diagnostic/CFG gates и **43 новых native binary runs** на этом
  FMA+AVX2 host: cancellation/overflow/subnormal/signed-zero, scalar calls/register
  accumulators, loops chunks/tails, nested FP trees и source tiers O0..O3.
  Это finite cross-checks, не independent VM FP proof (там пока Unsupported).
- Полный debug **и** release suite: **20 unit + 62 compiler + 30 indirect +
  27 lifetime + 39 memory effects + 14 VM/capsule + 17 P4 + 6 packed init + 6 revision +
  21 safety + 13 SIMD + 10 storage contracts + 10 FP contracts + 4 doctests = 279** проходят. Отдельно **3 Python tests**
  проверяют benchmark pairing/math и fail-closed reporting. Конечные trace/native tests
  не являются общим доказательством soundness.
- Native Linux x86-64 ABI regression ожидает exit code 9. Существующие generic,
  binary encoder, zero-copy ADT и cross-target tests продолжают проходить.

Измерения текущего expanded verifier и whole-pipeline smoke:
[SAFETY_BENCHMARK.md](SAFETY_BENCHMARK.md), раздел P4. Это не A/B release gate.


## FP/machine contract: текущая граница

[FP_MACHINE_CONTRACT.md](FP_MACHINE_CONTRACT.md) описывает актуальные edge policies,
software/hardware single-rounding FMA, independent tree/VM FP subset и native
corpus. Более ранние записи о CPU rejection / отсутствующем software FMA / FP
Unsupported относятся к историческим checkpoints, не к текущему коду.
Общий machine equivalence proof и остальные P4 invariants этим не заменяются.
