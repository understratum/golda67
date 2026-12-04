# Guarded memory contracts и physical aggregate arguments

Дата: 2026-11-28. Продолжение P4. **Полный P4 не завершён**: этот документ
не переопределяет acceptance scope из `P4_COMPLETION_GATES.md`.

Актуальное расширение nominal SRET, paired ABI lanes, owner generations,
aggregate-local/by-value field snapshots и immutable references описано отдельно:
[TYPED_AGGREGATE_OWNER_CONTRACTS.md](TYPED_AGGREGATE_OWNER_CONTRACTS.md).
Далее — исходная историческая точка; её ограничения не отменяют это расширение,
но общий P4 всё ещё не объявлен закрытым.

## 1. Межпроцедурный byte/descriptor transfer

`src/sir_memory_contracts.rs` строит CFG contracts из тел **текущей** проверенной
программы. Контракт содержит control flow и expressions, а не только union loans
или frontend `is_pure`. Он специализируется на actual argument snapshots:
object/generation, absolute byte offset, extent, mutability, numeric constants и
identity длины. Старые `sir_param_contracts` остаются отдельными loan plans:
их Join/Load/Store не переименованы в numeric или byte proof.

Поддержаны scalar/view parameters и locals, прямые byte slice reads/writes,
subslice/raw/repack, structured if/switch/loops, CFG terms и tail-self edges.
Временные значения и parameter rebindings имеют обычную snapshot-семантику.

- Reader требует только реально читаемые bytes, не весь backing array.
- Write-only helper может инициализировать конкретный byte caller storage.
- Известный guard выбирает одну ветвь; неизвестный объединяет possible values и
  **пересекает** definite byte effects. Return states также пересекаются.
- Solver сначала сходится, затем проверяет reads на converged incoming states.
  Backedge widening теряет numeric/extents facts, но не создаёт новые.
- Return descriptor сохраняет canonical object/generation/absolute offset и
  readonly constraints; callee parameter/local/return mutability downgrades
  применяются и при replay. Loaded scalar data не получает pointer certificate.
- Missing/unsupported contract не публикует частичный prefix effect. Replay
  транзакционный: fallback проверяет исходные inputs, не спекулятивные writes.
- Вызовы writers внутри sibling expressions не получают precise byte effects:
  backend evaluation orders ещё не унифицированы. Применяется full-input
  precondition; нельзя инициализировать sibling read выбранным порядком обхода.

**Рекурсия:** tail-self исполняется как CFG fixed point. Ordinary/mutual recursion
теперь различает полные actual-argument и input-byte snapshots: одинаковый active
контекст закрывается индуктивным no-new-write invariant, разные раскрываются
под shared budgets. Checked memo entries отделены от inference-only результатов.
Превышение call depth сохраняет full-input/no-new-writes fallback. Это не общий
relational recursive summary solver; точный контракт и 768-case independent
corpus: [RECURSIVE_SNAPSHOT_CONTRACTS.md](RECURSIVE_SNAPSHOT_CONTRACTS.md).

Поддержка memory body syntax также ограничена. Собственные arrays/owners,
aggregate field memory, многие intrinsics и nested writer calls оставлены на
sound conservative path. Новые contracts не означают, что любой такой helper
может инициализировать частичный caller buffer. Erased ABI pointee schemas и
межпроцедурные payload-pointer snapshots остаются открытыми.

Limits: 4096 nodes/contract, depth 128 при построении/expressions, 32 active call
frames; replay state до 32 MiB сверх outer lifetime state. Work replay списывается
из общего 20M lifetime work budget caller. Construction имеет отдельный bounded
budget exact revision. Исчерпание work/state даёт E0901, не successful summary.

## 2. Две дополнительные исправленные byte-model ошибки

1. `str_trim` сканирует payload, поэтому исключён из metadata-only операций:
   bytes входной строки должны быть initialized.
2. Runtime slice store пропускается при out-of-bounds. Если после CFG merge
   semantic `len` неизвестен, known index/physical capacity сами по себе не
   доказывают, что запись выполнится. Такая запись больше не устанавливает
   definite byte bits — ни локально, ни в call replay. Regression объединяет
   пустой и непустой views одного объекта и проверяет оба пути.

## 3. Physical x86 argument ABI

`src/sir_physical_abi.rs` задаёт фактическую **Golda-internal** convention:

- scalar и FP bits — один integer argument lane;
- str/slice/shared-ref — два lanes `(address,length)`;
- flat scalar array / flat word struct parameter — by-value sequence lanes;
- первые шесть lanes — GPRs, остальные — stack; view/aggregate может пересекать
  register/stack boundary;
- empty aggregate занимает один нулевой sentinel lane;
- packed final lane собирается из logical bytes, **не читает frame padding**.

Emitter берёт формы из проверенных callee signatures. Caller packing, callee
prologue unpacking и self-tail parameter snapshots используют те же lane counts.
Aggregate constructor больше не подменяется своим последним rax scalar value.
Parameter mutation меняет callee copy, не caller storage.

Исправлено также aggregate Select/BlackBox assignment: копируется всё значение
выбранной ветви, не один word. Array copies не читают padding последнего qword.
Target gate проверяет backing-storage forms, exact local physical allocation и
checked frame/argument displacement arithmetic. Unsupported aggregate/vector
results требуют explicit SRET lowering; nested/wide aggregate fields/elements
не усекутся молча до одного word. Source flat struct returns уже используют
существующий frontend SRET path. Это диагностика прежних silent miscompiles,
а не реализация общего nested aggregate ABI.

Это **не** C/FFI ABI certificate, не полный checked pack/unpack erased pointee
schemas и не independent equivalence всех emitted x86 instructions. Windows
формат/target checks не выдаются за native Windows execution.

## 4. Проверенная точка

**437 Rust tests debug/release**, без warnings, включая doctests.
Новые файлы:

- `tests/interprocedural_byte_contract_tests.rs`: 28 integration tests;
  в том числе 96 independent guarded-store acceptance comparisons, partial
  readers/writers, snapshots/rebinding, returns/readonly, CFG/loops/recursion,
  unsupported-prefix rollback, edit invalidation и evaluation-order negatives.
- `sir_memory_contracts` unit tests: fuel exhaustion не публикует facts,
  descriptor loss на merge не превращается в pointer evidence.
- `tests/physical_abi_contract_tests.rs`: 10 integration tests; 54-case argument
  matrix (6 lengths × 9 prefix counts), constructors/Select/BlackBox, by-value
  mutation, struct fields, tail snapshots, metadata/unsupported negatives и
  runtime (не comptime-folded) source calls O0..O3.

За один профиль на Linux x86-64: **130 physical-ABI native binaries** в normal/
diagnostic режимах плюс **4 memory-helper binaries** O0..O3. Ожидаемые значения
матрицы вычисляются отдельной Rust арифметикой, не emitter model. Это regression
corpus, не universal proof. Положительные target checks включают Windows x86-64;
нативного Windows запуска в sandbox не было.

Дополнительно: все 17 source examples проходят `check`; example17 выполняется
на O0..O3; grammar — 0 LL(1) conflicts; 3 Python benchmark harness tests проходят;
`git diff --check` и whitespace-проверка изменённых файлов чистые.

Логи (ignored artifacts): `tmp_bench/p4_continuation_debug.log`,
`tmp_bench/p4_continuation_release.log`, `tmp_bench/physical_abi_tests.log`.

## 5. Что не объявлено завершённым

Не закрыты: general recursive guarded loans/effects и aggregate payload schemas;
сквозные descriptor/generation relations для erased memory/ABI; independent
aggregate/indirect range/nonzero/enum proof; полный FP/machine equivalence matrix
и software FMA; итоговый phase/invalidation audit. Попытка включить прежний scalar
range checker для всех функций обнаружила недоказанные SRET tag refinements:
проверка не отключалась ради зелёного статуса и это непокрытие не объявлено proof.
Текущий scalar-only coverage receipt сохранён без ложного расширения.
Новых full-pipeline performance/RSS A/B измерений нет.
