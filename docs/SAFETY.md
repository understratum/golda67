# Safety/reliability: границы текущего hardening

Этот документ — актуальная граница гарантий перед постепенным self-hosting.
Отсутствие Rust `unsafe`, успешная сборка ELF, совпадение bootstrap-хешей и
конечный набор тестов **не доказывают корректность компилятора или безопасность
всех программ Golda**. Self-hosting этим изменением не начинается.

Подробный **план будущих работ**, включая быстрый verifier, независимый oracle,
инвалидирование кешей, оставшиеся language/IR guarantees и performance gates:
[SAFETY_PERFORMANCE_PLAN.md](SAFETY_PERFORMANCE_PLAN.md). План не расширяет
перечисленные ниже уже реализованные гарантии. Фактическое выполнение этапов:
[SAFETY_IMPLEMENTATION_STATUS.md](SAFETY_IMPLEMENTATION_STATUS.md); первые
микрозамеры: [SAFETY_BENCHMARK.md](SAFETY_BENCHMARK.md).

## Реализовано

### 1. Fail-closed выдача машинного кода

`src/sir_verify.rs` проверяет SIR до оптимизации, между крупными фазами
`tiers` и после них. Raw binary-emitter APIs выполняют structural/target checks
и возвращают `Result<Vec<u8>, Diagnostic>`, а не безусловный `Vec<u8>`.
Основной и test compile pipelines передают emitter-у закрытый borrowed receipt
`TargetVerifiedProgram`: повторного structural обхода внутри emitter нет, а
изменить исходный SIR при живом receipt запрещает Rust borrow checker.
Receipt связан с target, но не заменяет проверки диапазонов после machine layout.
Неподдерживаемый target/операция — ошибка, бинарник не возвращается.

Structural и capability traversal теперь итеративные; child iterator не создаёт
Vec на expression. Scalar result classes считаются bottom-up, callees разрешаются
через один directory на program. Доступны `VerificationStats` и
`VerificationLimits`; defaults — 1 000 000 work nodes и nesting 256. Это также
ограничивает вход для пока рекурсивных downstream consumers; не является полным
resource-limit аудитом frontend/codegen. Исчерпание лимита даёт диагностику,
а не отключение проверки.

Диагностики:

- **E0901** — нарушен инвариант SIR: слот/строка/поле вне хранилища,
  неправильная длина array storage, несуществующий callee, arity параметров,
  несовместимый известный scalar ABI class, неправильное наличие return value,
  loop control вне цикла, повторные switch cases, CFG entry/edge/ID,
  переполнение размера frame.
- **E0902** — неподдерживаемая возможность backend или непредставимое
  смещение branch/call. ARM/RV не подставляют нулевой результат/пустой statement.
- **E0903** — некорректная/неподдерживаемая операция SIR CTFE.
- **E0904** — оптимизация изменила результат поддерживаемого исполнения
  независимого скалярного oracle.

Текущее расширение P4 добавляет checked type/layout metadata, logical nominal/
aggregate compatibility, operand/result-схемы всех 151 intrinsic, **строгое**
различение Bool/Int, invariant typed array/slice element storage encoding
(не только scalar register class), checked integer load/sum descriptors и subslice
stride, definite initialization local storage по CFG fixed point
и консервативный interprocedural frame-escape анализ. Direct packed arrays
(`i/u1..32`, `f32`) имеют byte-level initialization facts: static writes не
инициализируют соседний элемент того же qword; dynamic writes не создают фактов.
Logical whole-array reads не требуют frame padding. Raw/indirect views и
heap byte validity остаются вне этого локального доказательства. SRET bool/FP words теперь
пакуются/распаковываются явно; x86 call word arity берётся из callee signature.
SliceFromArray проверяет literal extent/address shape; x86 ArrayRepeat view
возвращает адрес реального storage. Это не provenance certificate raw pointers.

Это всё ещё **не полный** borrow/lifetime, byte-memory initialization,
refinement или ABI-equivalence proof. В erased fat-pointer carriers остаются
логические пробелы. Добавлен flow-sensitive local lifetime subset: direct owner
move/free/DMA contracts, may-live leak checks и инвалидирование borrowed aliases
после free/move/rebinding, включая payload loans в indirect memory.
SIMD operand shape проверяется отдельным `sir_simd` gate: qword lanes, matching
source/destination types, arity и array capacity. Static prefix writes устанавливают
только записанные initialization words; dynamic writes — ни одного. Word-level
origins сохраняются через vector copy. Reserved dot reductions отклоняются target
gate с E0902, а не опускаются как no-op.
Bounded x86 FP contract описан в [FP_MACHINE_CONTRACT.md](FP_MACHINE_CONTRACT.md):
strict ops не fuse только из-за CPU capability; exact Fma/FmaF64 без hardware FMA
отклоняются с E0902 (software lowering отсутствует). ScaleBiasF64 сохраняет два
округления в chunks/tails. MXCSR 0x1F80 сохраняет subnormals; nested FP spills
защищают live XMM temporaries. Это не общий FP/ABI equivalence proof.
Object-level cells объединяют aliases при buffer/slice/DMA/atomic/vector accesses,
copy/fill; calls/return/tail учитывают reachable payloads. `sir_effects` выводит
transitive read-only summaries по bodies и call graph, включая recursive SCC;
`is_pure` не используется как доказательство отсутствия записей. Read-only call
не делает вымышленный memory writeback, но сохраняет invalid-read checks и
conservative result loans. Для ограниченных straight-line leaf helpers дополнительно
выводятся bounded snapshot plans для parameter/local values, memory loads/stores
и acyclic callee composition. Updates последовательны и учитывают aliases;
загрузки сохраняют snapshots до последующих stores. Result-only If/Switch имеют
joins; conditional memory/loops/CFG/recursive loan plans ещё не поддержаны. Остальные
callees сохраняют прежний fallback. Unknown/writer callees используют weak effects.
Summaries пересчитываются для каждой verification revision. General guarded-memory/CFG/recursive/
field-sensitive contracts и precise byte validity/init proof отсутствуют.
Unknown indirect places и unclassified loan-bearing memory operations отклоняются.
Это не pointer validity/bounds или byte initialization proof; linear resource
aggregates пока отклоняются. Внутренние подпроходы одной крупной фазы пока не имеют отдельных checkpoints. Точные
границы и лимиты: [P4_VERIFICATION_STATUS.md](P4_VERIFICATION_STATUS.md).
Последовательный lifetime graph имеет checked one-pass path; CFG joins/loops
по-прежнему требуют fixed point. Builder/replay scratch и effects call graph
переиспользуются только в пределах того же verification input/run. Это устраняет
повторную работу, не отключает guards и не кеширует факты между revisions.
Измеренный paired verifier speedup не означает ускорение всей компиляции.

### 2. Явное консервативное подмножество ARM64/RV64

Capabilities определяются `verify_target` по **итоговому SIR**, не только по
синтаксису исходника. Поэтому поддержка может зависеть от O-level: оптимизация
может породить неподдерживаемый LEA, loop, intrinsic и т. п. Это честная ошибка,
а не обещание полной кросс-платформенной совместимости.

| Возможность итогового SIR | AArch64 | RISC-V64 |
|---|---|---|
| `int`, `bool`, `void`, до 8 scalar parameters | да | да |
| Int/Bool/Var, unary, базовая integer binary arithmetic/compare/bitwise | да | да |
| `Let`, `Assign`, `Expr`, `If`, `Return` | да | да |
| `Select`, `AndNot` | да | нет |
| `Exit`, `MulHi64`, `UMulHi64` с точной arity | да | да |
| `/`, `%`, `/?`, short-circuit `and`/`or` | пока ошибка | пока ошибка |
| print/I/O, float, aggregate/slice/heap ABI, остальные intrinsics | ошибка | ошибка |
| loops, SIMD, prefetch, tail-call, CFG statements | пока ошибка | пока ошибка |

Для RV64 проверяется предел immediate frame prologue; branch/call offsets
проверяются перед выдачей результата, а не маскируются с потерей старших битов.
Для AArch64 проверяются offsets поддерживаемых условных переходов и calls.
Успешная эмиссия/проверка ELF header всё ещё **не является проверкой исполнения**
на ARM/RV. В текущем тестовом окружении эти архитектуры не исполнялись.
Старые broad cross-target тесты теперь проверяют E0902, а поддерживаемые
скалярные и high-multiply примеры имеют отдельные emission checks.

### 3. Арифметика и CTFE

- Abstract Interval add/sub/mul используют checked i128 arithmetic. При выходе
  из домена — полный i128 interval без предположения `non_zero`, а не точка
  насыщения. Div/rem не вызывают host panic на i128 MIN/abs/MIN÷−1.
- Положительная граница bit-and не сужается через потенциально теряющий данные
  `i128 as i64` перед пересечением с mask.
- Total division **`a /? b = 0` при `b == 0` или `a == MIN_I64 && b == -1`**;
  в остальных случаях signed division с округлением к нулю. Исправлены
  несовпадавшие CTFE, superopt, Futamura и contract-interval paths.
- Обычные constant `/` и `%` используют checked операции: zero/MIN÷−1 —
  диагностика, не Rust panic. Оптимизатор не заменяет invalid ordinary division
  нулём. SIR CTFE отвергает эти операции с E0903.
- SIR CTFE не превращает неверный operand/type, неопределённый slot,
  несуществующий array index/field или недопустимую запись в 0/no-op.
  `get_or` сохраняет законный fallback при выходе индекса за границы.
- Boolean SIR CTFE `and`/`or` short-circuit; conditions обязаны быть bool.
- Неподдерживаемые semantic SIMD/tail-call statements в CTFE — ошибка.
  Prefetch остаётся несемантической подсказкой. SIR CTFE имеет fuel и предел
  вложенности вызовов 32; это отдельный evaluator от пользовательских `@fn`.
- Промежуточное переполнение i128 в closed-form CTFE диагностируется.

Это **не завершённый аудит** всех casts, floating-point режимов, memory intrinsics
и arithmetic transforms. В частности, существующее различие между диагностикой
constant overflow и wrapping runtime integer arithmetic здесь не переопределяется.
Обычное runtime division MIN÷−1 не получает новой гарантии total/wrapping:
нужно доказать допустимость operands либо использовать `/?`.

### 4. Диагностический O0 и независимый oracle

В основном compile API и `golda test` O0, кроме пропуска mid-end, использует:

- отдельные стековые слоты без coloring;
- отсутствие GPR/XMM allocation, parameter pinning, red zone и shrink wrapping;
- прямое integer Binary lowering без arithmetic peepholes/magic division.

Это не другой компилятор: frontend folding, runtime helpers, ABI lowering и
часть неарифметических/float codegen paths остаются общими. Нельзя считать O0
полностью независимой спецификацией машинного кода. Низкоуровневые
`disassemble_program`/`function_code_size` по-прежнему используют обычный codegen;
introspection code-size не обещает размер диагностического O0.

`src/reference_eval.rs` — небольшой независимый scalar SIR interpreter: int,
bool, locals, calls, `if`, `while`, return, wrapping add/sub/mul, masked shifts,
signed compare, short-circuit, total division. Неподдерживаемые memory/I/O/float/
intrinsic/aggregate/CFG операции возвращают `Unsupported`; неинициализированные
locals — `Uninitialized`; есть fuel, общий recursion ceiling 64 для expression/statement/call paths и frame allocation ceiling 4096 locals. Превышение resource limits не является результатом языка. Совпадение двух ошибок
не считается эквивалентностью.

Legacy `trust::validate_translation_equivalence` теперь использует этот oracle:
`Ok(1)` — совпало одно ограниченное исполнение `main`, **не все входы функций**;
`Ok(0)` — inconclusive/unsupported/fuel; `Err` — наблюдаемое расхождение.
Историческое поле отчёта `alive2_validated_rewrites` пока сохранено для
совместимости: это не количество доказанных rewrites и не интеграция с Alive2.
Оптимизатор не игнорирует наблюдаемое расхождение. CLI `verify` явно сообщает
число bounded checks и значение 0. Старый широкий interpreter/fuzzer остаётся
эвристическим дополнительным тестом, а не fail-closed oracle.

### 5. Типизированные handles / арена

`checked_arena::CheckedArena<T>` и закрытый `Handle<T>`:

- nominal entity kind через T; compile-fail test не допускает Block вместо Local;
- arena identity исключает foreign handle даже при одинаковом index/generation;
- get/get_mut/remove возвращают Option, проверяя identity/index/generation;
- удалённый handle не оживает после reuse; generation overflow навсегда retire-ит
  слот; arena identity counter не переполняется, `new()` возвращает None;
- рост Vec не меняет handle identity; Rust borrow rules исключают insert/remove
  при живой ссылке из get/get_mut; raw pointers/unsafe нет.

**Это проверенная инфраструктура для миграции, а не уже выполненная замена
старого SIR.** Существующие `slot: usize`, CFG IDs, relocation offsets ещё не
перенесены на эти handles. Это также не новая арена стандартной библиотеки Golda:
проверка инвалидирования/escape Golda slices не менялась.

## Проверки и воспроизведение

```sh
cargo test
cargo test --release
cargo run --release -- verify-ll1
cargo run --release -- prove
cargo run --release -- fuzz 1000
```

`tests/safety_tests.rs`: corrupt-SIR negative tests, fail-closed backend statements
и expressions, RV branch range regression, stale/foreign/growth handles,
exhaustive small-domain interval containment, extreme i128 bounds, independent
oracle error/fuel checks, SafeDiv MIN regression O0–O3, 32 детерминированных
скалярных программ: oracle ↔ O0/O3 SIR ↔ **64 реально исполненных Linux x86-64
бинарника**. Отдельные unit tests покрывают CTFE invalid operands/writes,
short-circuit и arena generation exhaustion.

## Что ещё нужно до переноса compiler components

1. Постепенная миграция существующих entity indices на nominal IDs/handles.
2. Полная спецификация Golda collection/slice ownership: reserve/growth/removal,
   invalidation, immutable/mutable aliasing, escape и generation exhaustion;
   implementation + отрицательные source-level tests. Rust arena не заменяет это.
3. Полный SIR type/ABI, initialization/dominance и lifetime verifier.
4. Расширение oracle и component differential corpus (lexer, types, arithmetic,
   buffers/encoders), shrinking/minimization; настоящая ARM/RV execution CI.
5. Отдельный аудит всех численных преобразований и relocations, ограничений
   размера программы/host stack/memory, затем расширение target capabilities.
6. Зафиксировать оставшиеся language semantics без заимствования случайных
   особенностей x86. Только после этого — постепенный self-hosting с Rust oracle.


## Дополнительные hardening gates

`intrinsic_contracts.rs` задаёт exhaustive source/SIR arity и x86 capability
catalogue. Source overloads не переносятся напрямую в SIR: print содержит пары
literal-tag/value, короткие buf_fill/buf_copy разворачиваются. Нечётные print lists,
недопустимые tags, некоторые malformed slice descriptors и неверные arities
отклоняются до emission. Operand/effects/region schemas этим **не завершены**.

Для runtime StdCall без явной x86 implementation теперь E0902 вместо старого
молчаливого возврата первого argument. Некоторые injected std helpers поэтому
блокируют O0/O1 даже без исполнения helper; пример — showcase 11 / runtime Binom.
На O2/O3 удаление недостижимого helper может позволить сборку, но reachable
unsupported StdCall отклоняется на любом tier. Это сознательный fail-closed отказ,
не реализация всех std функций. Наличие emitter arm само по себе не доказывает
его корректность: полный runtime/memory/FP audit остаётся необходимым.

Intrinsic CTFE имеет per-call ceilings на input tree (100 000 values, depth 64,
1 MiB string payload), дополнительные loop ceilings и checked intermediates.
Scalar/string input preflight обходится без allocation worklist. Это **не** общий
budget frontend/CTFE или гарантия успешного folding всех допустимых программ.
В legacy Option API `None` означает «fold не получен», а не эквивалентность.

Parallel per-function optimizer ограничен 4 participants, включая caller; spawn
failure не теряет задачи. Это ограничивает дополнительное stack reservation, но
не устанавливает общий RSS/allocator bound и не перехватывает optimizer panics.
Сравнение полного compile pipeline: `examples/safety_pipeline_bench.rs`, отчёт
`docs/SAFETY_BENCHMARK.md`. Self-hosting и performance release gates не открыты.


## Owned immutable revisions и conservative transactions

`verified::VerifiedRevision` содержит immutable owned program/environment и exact
structural facts. `clone()` разделяет revision; `borrowed()` создаёт receipt без
повторного structural scan. Main `compile_source_with_symbols` handoff использует
этот API; target и encoding/layout checks не пропускаются. Legacy raw program,
возвращаемый из BuildArtifact, не несёт переносимого receipt.

`FuncId`/`LocalId` этого snapshot API nominal и связаны с точной revision и owner.
Equal-content новая revision не принимает старые handles. Handle держит старый
snapshot живым, поэтому allocator address reuse не позволяет ABA. Это пока не
замена всех raw indices в AST/SIR и не proof initialization/regions/ABI.

`EditTransaction` отделяет candidate от baseline; `program_mut()` всегда означает
полное invalidation environment. Commit запускает полный verifier, а ошибка/drop
не публикует candidate. `tiers::optimize_revision_with_tier` предоставляет такой
adapter для реального legacy optimizer. Нет caller dirty flags, доверенных
preserves-all annotations или незаслуженного incremental fast path. Snapshot
clone/edit сейчас whole-program; function-level COW/deltas не реализованы.

## Независимый scalar bytecode oracle и capsules

`oracle_vm::PreparedProgram` отдельно подготавливает scalar bytecode, разрешает
вызовы и исполняет его через explicit frame/value/local stacks без host recursion.
Ни production optimizer, ни CTFE arithmetic, ни machine emitter не используются.
Owned preparation связывает результат со всеми подготовленными callee bodies,
а не только с именем функции. Scratch очищается до и после исполнения, включая
ошибки; uninitialized locals не становятся нулями или прошлым результатом.

Fuel единица на общем tree/VM subset: вошедшая function, statement или expression.
Administrative jumps сами fuel не расходуют; каждый loop backedge снова проходит
через semantic condition/body charges. Подготовка имеет отдельный work budget,
execution — ceilings для frames/locals/value stack. Это **не** эквивалентность
покрытия всех engines: tree depth ceiling и VM frame ceilings различаются.

`oracle_capsule::ScalarCapsule` фиксирует explicit cases с IDs/fuel/arguments,
независимые tree outcomes и owned baseline/candidate bytecode snapshots. Replay
проверяет engines каждой стороны перед сравнением трансляции. Ошибки не
считаются traps языка: одинаковые Unsupported/Fuel/Type/etc → Inconclusive.
`OracleDisagreement` — отдельный исход, не optimizer proof. В API сохраняются
результаты всех четырёх запусков. Нет persistent cache/receipt либо автоматического
извлечения произвольного CFG region. Scalar snapshot не моделирует memory effects.

В `golda check` подключён один diagnostic capsule case `main()`; mismatch приводит
к ошибке, inconclusive печатается с причинами. Обычный compile/O3 gate сохраняет
прежний tree oracle: в измерениях VM медленнее и не объявляется ускорением.
Ни agreement одного main, ни 32-program native corpus не доказывают все rewrites.
Подробности и числа — в SAFETY_BENCHMARK.md; P2/P3/P4/P5/P6/P7 целиком не закрыты.
