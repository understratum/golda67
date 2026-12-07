# Golda: безопасный быстрый verifier и независимый oracle

> **Изменение стратегии self-hosting, 2026-11-28:** пользователь выбрал полный
> rewrite на Golda с удалением Rust из конечной реализации, tests/oracles и
> build/release pipeline. См. [GOLDA_FULL_REWRITE_PLAN.md](GOLDA_FULL_REWRITE_PLAN.md).
> Упоминания ниже о постоянном сохранении Rust oracle/только component migration
> относятся к прежней стратегии. Safety invariants, mandatory checks и правило
> «inconclusive не proof» остаются обязательными; сама безопасность не объявляется
> завершённой сменой языка реализации.


**Статус: проект архитектуры и план работ, не реализованная гарантия.**

Дата: 2026-11-28. Базовое состояние реализации: [SAFETY.md](SAFETY.md).

Self-hosting пока не начинается. Приоритет: корректность → измеримость → скорость.
Фактический прогресс и незакрытые gates:
[SAFETY_IMPLEMENTATION_STATUS.md](SAFETY_IMPLEMENTATION_STATUS.md).
Реализованный инкремент P4 и незакрытые типовые/ABI/region границы:
[P4_VERIFICATION_STATUS.md](P4_VERIFICATION_STATUS.md).

## 0. Что именно означает «практически бесплатно»

Буквально бесплатная полная проверка произвольного нового SIR невозможна:
нужно хотя бы прочитать проверяемые данные. Независимое исполнение произвольной
программы также не бывает бесплатным, а эквивалентность произвольных программ
в общем случае неразрешима. Ни sampling, ни кеш, ни fuel не отменяют этого.

Реалистичная цель — **не оплачивать одну и ту же проверку повторно**, проверять
минимальную корректно определённую область изменения и не исполнять всю программу
ради каждого локального rewrite. Дорогая работа должна давать повторно используемый
результат с точно установленными зависимостями, а не красивый счётчик «доказано».

Разделяем три результата, которые нельзя смешивать:

1. **IR validity:** корректность представления, типов, CFG, ABI, initialization,
   ownership и ограничений выбранного backend в пределах реализованной модели.
2. **Translation evidence:** сохранение поведения отдельного преобразования по
   проверенному правилу либо совпадение конкретных ограниченных исполнений.
3. **Machine evidence:** соответствие итогового машинного кода модели на проверенных
   входах/правилах. Успех SIR oracle сам по себе backend не проверяет.

Вся оценка стоимости ведётся отдельно для cold/warm builds, микроисточников,
больших функций, всего проекта, wall time, CPU time и памяти. «В фоне» не означает
«бесплатно»: расход CPU, памяти и энергии всё равно учитывается.

### Непереговорные ограничения

- Не отключать обязательные проверки памяти/типов ради бенчмарка.
- Не считать неизвестность, две ошибки, fuel exhaustion или неподдерживаемую
  операцию успешным доказательством.
- Не доверять оптимизатору, который сам объявил свой rewrite корректным.
- Не принимать совпадение хешей за тождественность данных или доказательство.
- Не заменять независимый oracle вызовом CTFE/optimizer constant folder.
- Не выдавать бинарник до окончания обязательного validation gate.
- Не называть конечный differential corpus формальной верификацией всего языка.
- Сохранить `#![forbid(unsafe_code)]`; сначала использовать std-only решения.

## 1. Что сейчас действительно стоит времени

Основание — чтение текущего кода, **не профиль производительности**:

| Участок | Наблюдаемое устройство | Что измерить/изменить |
|---|---|---|
| `sir_verify::expr_children` | Новый `Vec<&SirExpr>` при обходе многих узлов | Аллокации; заменить безаллокирующим обходом |
| `scalar_expr` и Call verification | Поиск callee через `funcs.iter().find` | Время на имена и повторные поиски; resolve один раз |
| `lib.rs`, `tiers.rs`, emitters | Повторные полные обходы, включая соседние границы | Nodes checked vs реально changed nodes |
| `tiers.rs` O3 | `prog.clone()` для pre-opt snapshot | Bytes copied, allocations, peak RSS |
| `reference_eval` | Рекурсивный tree dispatch, линейный поиск callee, frames/args Vec | Dispatch, frames, поиск, время baseline/optimized |
| Optimizer function cache | FNV64 key, в lookup нет exact-key comparison; key не включает `structs` и отдельно все CPU feature bits | Исправить identity/dependencies **до** использования как safety cache |
| SIR | `usize` IDs, строковые callee names, рекурсивные Box/Vec | Плотность данных, типы идентификаторов, host-stack limits |
| SIR types | Bool payload иногда лежит в integer SRET words | Развести source type, physical representation и ABI |

Кеш оптимизатора сегодня не является validation certificate. `cpu.profile_name`
не заменяет точный feature set. Пропущенные зависимости необходимо исправить,
даже если на существующих тестах расхождение ещё не проявилось.

## 2. Предлагаемая система: Seal–Delta–Witness

Это рабочие названия инженерных механизмов для Golda, **не заявление о новой
научной теории**. Архитектура опирается на известные идеи immutable IR,
incremental analysis, proof-carrying rewrites и differential execution.

```text
source + imports + semantic options
            │
            ▼
    Raw SIR / checked builder
            │ full boundary validation
            ▼
    Sealed immutable revision ────────────┐
            │ transaction                │ reusable verified dependencies
            ▼                            │
    candidate + actual delta             │
            │                            │
     structural/type/effect checks ◀─────┘
            │
     witness checker OR bounded differential evidence
            │                     │
      accept candidate       reject / inconclusive policy
            │
            ▼
    new sealed revision
            │ target + encoding checks
            ▼
         machine code
```

Отсутствие полной semantic evidence не делает автоматически invalid структурно
корректный IR. Но это отдельный вид результата с явной политикой допуска
оптимизаций; нельзя подменять structural validity доказательством эквивалентности.

### 2.1. Модель стоимости и условие окупаемости

Обозначения: N — размер SIR, K — число gates, Δᵢ — dependency closure изменения
на i-м проходе, Wᵢ — работа checker для witness, S — число шагов oracle,
M — обслуживание metadata/snapshots/cache. Это не wall-time prediction:

```text
повторные full checks ≈ Σ scan(Nᵢ) + eager snapshot copy + full oracle work
новая схема          ≈ initial_scan(N) + Σ verify(Δᵢ) + Σ Wᵢ + capsule_work(S) + M
```

Слагаемые dataflow/fixed-point и layout checks учитываются дополнительно там,
где они требуются; их нельзя выдать за линейный structural scan. Повторяющиеся
изменения одной области оплачиваются повторно — объединение dirty sets между
независимыми gates не даёт права перепрыгнуть промежуточную обязательную проверку.

Пример без выдуманного ускорения: если из 100 функций rewrite меняет одну,
то signature/environment не менялись и зависимости действительно замкнуты,
достаточно нового seal этой функции и проверки её зависимых uses. Остальные 99
не обходятся заново. Но если поменялся layout общего aggregate, затронутыми могут
оказаться все 100 — тогда стоимость законно возвращается к full verification.

Bytecode/memoization окупаются, только если сэкономленное повторное исполнение
превысило подготовку, key checking и память. В cold tiny CLI это может не случиться.
Поэтому первые выигрыши ищем в устранении allocations, линейных поисков и
соседних повторных scans, а не в дорогом «умном кеше на всякий случай».

## 3. Метод A — Seal Once: проверять неизменённые данные один раз

### 3.1. Закрытые verified views

Предлагаемые Rust API, не существующий код:

```rust
fn verify(raw: RawProgram, env: &FrozenEnv) -> Result<VerifiedProgram, Diagnostic>;
fn emit(program: &TargetVerifiedProgram, out: &mut Vec<u8>) -> Result<(), Diagnostic>;
fn edit(base: &VerifiedProgram) -> EditTransaction;
```

- `VerifiedProgram`, `VerifiedFunc`, `TargetVerifiedProgram` имеют закрытые поля.
- Verified view владеет immutable данными: извне нет `&mut`, `RefCell`/Mutex для
  скрытого изменения SIR или публичного конструктора «уже проверено».
- Receipt связан с **конкретным immutable объектом**, verifier schema,
  semantic environment, target/ABI и feature set, когда проверка от них зависит.
- Для доверенного живого объекта повторный structural gate проверяет receipt и
  необходимые revision IDs, а не хеширует/обходит всё дерево заново.
- Старый публичный API, принимающий raw SIR, остаётся проверяющей границей:
  вызывающий не получает бесплатный bypass, передав произвольную структуру.
- Внутренние функции эмиссии принимают verified view; layout-dependent range
  checks всё равно выполняются после layout. Structural receipt их не покрывает.

**Почему пропуск повторного обхода обоснован:** данные и всё окружение,
от которого зависел результат, неизменяемы и совпадают с уже проверенными.
Это не доказательство корректности самого verifier; его реализация входит в TCB.

### 3.2. Гранулярность и стоимость

Начать с immutable **функции**, не с persistent-графа каждого выражения:
`Arc<FunctionRevision>` и небольшой immutable program directory. Это уменьшает
стоимость внедрения и число atomic refcount операций. Переход к block/chunk sharing
делать только при измеренной выгоде. Не добавлять `Arc` на каждый scalar node.

Первое seal новой функции остаётся O(nodes + edges + нужный dataflow).
Переиспользование identity может быть O(1) только для действительно immutable
замкнутого объекта. Если нужно проверить таблицу зависимостей размера D — O(D),
а не «магическое O(1)». Смена глобального environment epoch сначала инвалидирует
консервативно; точные dependency sets вводятся позднее.

## 4. Метод B — Delta Frontier: проверять реальный фронтир изменения

### 4.1. Изменения только транзакциями

`EditTransaction` предоставляет `replace_expr`, `insert_stmt`, `replace_term`,
`change_signature`, `remove_local`, `change_layout` и другие узкие операции.
Каждая операция **сама** регистрирует старые/новые сущности и зависимости.
Проход не должен вручную выставлять `changed = false` или `preserves_all = true`.

В переходный период любой проход с доступом к произвольному `&mut SirFunc`
считается изменившим всю функцию. Проход с `&mut CompiledProgram` инвалидирует
весь затронутый environment; при неясном охвате — всю программу. Непереведённые
проходы не получают incremental fast path по обещанию автора.

### 4.2. Dependency domains

Не один общий dirty bit, а явные домены зависимостей:

- expression structure и operand/result types;
- locals/storage layouts и initialization;
- CFG predecessors/successors, reachability, dominators;
- signatures/call edges/ABI и target capabilities;
- memory regions, alias/effects/borrow facts;
- arithmetic facts с semantic mode, шириной и signedness;
- backend layout, branch/call ranges и relocations.

Пример: замена integer constant требует проверки parent/use sites и зависящих
range facts, но сама по себе не меняет callee signatures. Изменение signature
инвалидирует входные call sites и транзитивно использующие её summaries.
Изменение function body также может менять purity/effects без смены signature:
для effects нужны отдельные reverse call dependencies.

### 4.3. Нелокальные случаи — не скрывать

- CFG edge insertion/deletion может изменить dominance и initialization далеко
  от редактируемого блока. Начальная безопасная политика — полный CFG/dataflow
  анализ этой функции; локальный алгоритм вводить отдельно и сверять с полным.
- Удаление определения/блока требует пересмотра всех uses, не только новых узлов.
- Для must-analysis initialization удаление edge и добавление edge меняют
  пересечения по-разному. Нельзя только добавлять новые положительные факты:
  затронутые SCC нужно переинициализировать и решить fixed point заново.
- Изменение aggregate layout инвалидирует field offsets, ABI, storage и
  зависящие functions/instantiations, даже если их собственный текст не менялся.
- Неизвестный indirect call/alias widening инвалидирует консервативно весь
  зависящий domain. До появления точной модели — full function fallback.

Сложность — работа на dependency closure плюс solver work, не всегда размер
редактируемого фрагмента. В худшем случае это полный обход. Это нормальный,
необходимый fallback, а не провал архитектуры.

### 4.4. Аудит механизма инвалидирования

В CI каждый incremental результат сравнивается с полным verifier, который
**не читает incremental summaries и dirty sets**. Mutation tests намеренно
пропускают события редактирования и меняют внешние зависимости. Отдельно
проверяются deletions, ID reuse, recursive SCC, call effects и cache hits.

Совпадение на тестах не доказывает полноту invalidation; формализуем также
инвариант: у любого использованного факта перечислены все читаемые зависимости,
и ни одна не могла измениться без смены identity/version в его ключе.

## 5. Метод C — Dense Facts: дешёвый полный путь, а не только кеш

Это первая оптимизация реализации, ещё до сложного incremental движка:

1. Заменить `expr_children -> Vec` на exhaustive visitor/iterator с borrowed
   slices и фиксированными вариантами для 0–4 children. Не прятать новый heap Vec
   внутри «итератора». Единственный reusable scratch stack — на задачу/function.
2. Итеративный traversal с лимитами depth/nodes/work, без зависимости от host
   recursion. Сохранять короткий path к ошибке; строки Diagnostic создавать
   только на error path.
3. Один symbol-resolution проход: имя → `FuncId`; затем сигнатуры по typed index.
   При неизбежном raw string API — один map на program, не поиск для каждого call.
4. Type IDs и bottom-up result facts: проверять и вычислять result type узла один
   раз за revision, не рекурсировать по выражению заново из каждого use site.
5. Dense bitsets для initialized locals, visited blocks и switch/CFG metadata,
   если диапазон плотный; HashSet только для реально разреженных ключей.
6. Переиспользовать capacity scratch vectors/bitsets между функциями с верхним
   пределом удерживаемой памяти; не обнулять гигантский scratch ради крошечной
   функции. Epoch-mark arrays допустимы только с обработкой wraparound/reset.
7. Проверки arity/target/intrinsic signatures — exhaustive typed tables без
   wildcard «unknown means valid». Неизвестность — отдельный результат.
8. Совместить совместимые чтения: type/storage/arity/effects/capabilities получать
   за один traversal там, где не страдает разделение checker и producer.
9. Валидировать размеры/счётчики до reserve/allocation, учитывать переполнение
   `nodes * bytes`, frame alignment, offset accumulation и resource ceilings.

Ожидание: линейный structural проход с последовательным доступом к памяти и
без per-node allocations. Никакого обещания конкретных наносекунд без профиля.
Не заменять bounds checks в Rust на unchecked indexing ради этого результата.

## 6. Метод D — Witness Gate: дешёвая проверка основания rewrite

Большинство локальных преобразований не требует запуска `main`. Проход
возвращает candidate и компактный witness, а маленький отдельный checker
проверяет **основание** преобразования.

### 6.1. Примеры свидетельств

| Rewrite | Что проверяет checker |
|---|---|
| `x + 0 -> x` | Операция/тип/overflow mode, порядок и количество evaluation; нет пропущенных effects |
| `x * 0 -> 0` | Дополнительно допустимость удаления вычисления `x`: нет effects, traps, observable divergence |
| Удаление bounds check | Проверенная длина/область памяти, invariant и путь применения, нет invalidation |
| Load forwarding | Та же memory region/version, точные byte ranges, нет intervening aliasing write, volatile/atomic restrictions |
| Dead store elimination | Store не наблюдаем, не volatile/atomic/MMIO; корректность всех путей до следующего overwrite/exit |
| Tail-call lowering | Argument evaluation и parallel moves, return ABI, cleanup/defer, ресурсы и stack lifetime |
| Vectorization | Диапазоны, overlap, alignment или unaligned support, tails, integer/FP mode, ordering и effects |
| Closed-form loop | Инициализация/шаг/граница, overflow semantics, side effects, termination и правильный exit state |

`is_pure` не означает автоматически «можно удалить»: чистое выражение может
завершаться trap или не завершаться. FP reassociation нельзя обосновывать
целочисленной алгеброй; NaN, signed zero, rounding и FMA учитываются отдельно.

### 6.2. Границы доверия

- Witness — untrusted input для checker. Оптимизатор не выдаёт себе receipt.
- Range/alias fact обязан иметь проверяемое происхождение. Повторить
  `lhs_iv.non_zero == true`, установленное проходом, — не доказательство.
- Для loop invariants нужны establishment + preservation + exit obligations;
  одного запуска цикла или подстановки нескольких чисел недостаточно.
- Rewrite schema связывается с точной operation width/signedness, trap/overflow
  mode, effects и актуальными entity revisions. Правило для u8 нельзя объявлять
  доказательством для i64.
- Сначала внедрить небольшой whitelist простых правил с прямым checker.
  Не строить собственный большой SMT solver ради «бесплатности».
- Если правило сложнее, чем его понятный checker: сохранить старый вариант,
  либо использовать explicit experimental policy; не выдавать unsupported
  witness за verified rewrite.

Проверка короткого witness не всегда короткая по времени: memory dependence или
инвариант цикла может потребовать анализа всей функции. Кешируем обоснованные
факты, но стоимость их первого получения учитываем.

## 7. Метод E — Independent Capsules: oracle для замкнутого изменения

### 7.1. Что такое capsule

Для изменённого чистого helper или closed region сохраняются:

- immutable baseline region **до** rewrite и candidate после него;
- live-in values и точные widths/types;
- live-out values и observations;
- reachable callee revisions, globals/layouts, semantic mode;
- при работе с памятью — полная допустимая модель regions/alias relations;
- deterministic test inputs, limits и происхождение выбранной области.

Сначала поддерживаются целые скалярные функции с известными direct calls.
Произвольное извлечение CFG region откладывается до проверки closure/live-ins/
live-outs: неправильная экстракция сама может спрятать ошибку оптимизации.
Если замкнуть region нельзя — проверяем целую функцию/программу либо сообщаем
`Inconclusive`, а не молча считаем «эффектов нет».

### 7.2. Как действительно ускорять независимое исполнение

- Resolve callees один раз; иметь прямые typed handles на interpreter functions.
- Подготовить компактный **oracle bytecode**: tagged ops, explicit branches,
  const pool, fixed-width values, заранее рассчитанные frame sizes.
- Bytecode создавать отдельным простым lowering, **без** production optimizer,
  regalloc, machine emitter и CTFE arithmetic routines. Новый lowering — новая
  часть TCB, его корректность не предполагается автоматически.
- Сохранить простой tree interpreter как медленный контрольный вариант в CI;
  сравнивать tree ↔ oracle bytecode ↔ O0/O3 native на одном corpus.
- Один reusable checked value stack и frame stack; explicit call loop вместо
  host recursion. Frames очищаются/помечаются как uninitialized, не наследуют
  старые значения. Reuse не должен скрывать read-before-init.
- Fuel считать в единицах baseline semantic work либо отдельно показывать
  разные единицы engines. Более короткий bytecode не должен нечестно получать
  больше покрытия из-за другой системы счёта.
- Использовать быстрый path tagged int/bool; memory/FP — отдельные точные модели,
  а не «универсальный i64» и не реальная host I/O.

Prepared bytecode окупается при повторном исполнении. Для одноразовой крошечной
функции tree interpreter может быть быстрее с учётом подготовки — порог выбирать
по данным. JIT oracle на первом этапе не нужен: дублировать backend слишком дорого
и повышает риск общих ошибок.

### 7.3. Входы, observations и результаты

Обязательные классы входов: 0, ±1, min/max, границы refinement, shifts 0/width−1/
width/negative по зафиксированной семантике, empty/singleton, boundary indices,
alias/overlap cases, branch boundaries; затем deterministic generated inputs.
Число комбинаций растёт — ограниченный набор остаётся тестированием, не proof.

Сравнивать не только return value: observable writes, stderr/stdout events,
trap kind, allocation/free/liveness effects в модели, порядок observable events.
Pointer observations сравнивать по logical allocation IDs/offsets с проверяемым
соответствием, а не по host-адресам. Не сравнивать padding/uninitialized bytes как
значения языка. Для nontermination fuel даёт Unknown, а не доказанный Diverges.

Предлагаемый result API:

```text
Execution = Returned(value, observations)
          | Trapped(specified_kind, observations)
          | Unsupported(feature)
          | Exhausted(resource)
          | InvalidInput(reason)
          | InterpreterFailure(invariant)

Comparison = AgreeOnCases(case_ids, observation_schema)
           | Mismatch(minimal_reproducer)
           | Inconclusive(reason, completed_cases)
```

Сравнение определённых языком traps допускается только при точной семантике
этого trap. Два `InterpreterFailure` или два `Unsupported` — не Agree.
Сравнивать bit patterns strict FP там, где язык требует точности; tolerance
разрешён только явно специфицированным режимом, не «для зелёных тестов».

## 8. Метод F — Replay Ledger: переиспользовать evidence без самообмана

### 8.1. Разделить кеши

1. **Optimizer result cache:** candidate IR, который ещё нужно допустить.
2. **Validity receipt cache:** структурные/типовые факты конкретной revision.
3. **Rule evidence cache:** проверенные schema/instances с preconditions.
4. **Oracle execution cache:** результат конкретного независимого исполнения.
5. **Prepared oracle cache:** bytecode, не semantic evidence само по себе.

Не переносить статус одного кеша в другой. «Код раньше оптимизировался» не
означает «новая версия прошла проверку».

### 8.2. Полный ключ зависимости

По применимости: exact IR identity/content, schema/verifier/rule/oracle version,
language semantics revision, resolved type/layout IDs, callee dependency closure,
globals, memory model, target/ABI/features, FP/overflow mode, optimization options,
input values и их alias graph, observation schema, deterministic environment.
Recursive call graph — SCC versioning; изменение тела участника инвалидирует
transitive execution summaries, даже если функция сохранила имя/сигнатуру.

Кешируется не «pure f(7)» по имени, а конкретная версия транзитивно замкнутого
вычисления. Не кешировать nondeterministic/MMIO/atomic/I/O execution без точной
модели окружения. Для memory reads ключ должен включать зависимое содержимое
regions; сначала безопаснее не memoize такие вызовы вообще.

### 8.3. Хеш — только индекс

- In-memory путь: immutable identity + closed dependency revisions; hash bucket
  при необходимости с exact-key equality.
- Одинаковый FNV64 не даёт права вернуть чужой candidate/receipt.
- Forced-collision tests обязательны; никаких claims о cryptographic защите FNV.
- Persistent cache считается untrusted input: versioned format, resource bounds,
  parse/structure checks, зависимости и перепроверка evidence. Checksum защищает
  от части порчи, но не доказывает корректность и не аутентифицирует содержимое.
- Пока нет надёжной схемы replay checking, receipts остаются process-local.
  Холодная CLI-компиляция не получает незаслуженное ускорение из старого receipt.
- Eviction влияет только на скорость; miss всегда приводит к recompute.
- Не хранить mutable shared summaries между worker threads. Immutable snapshots,
  локальные scratch areas, контролируемая публикация после проверки; измерять
  lock contention текущего глобального Mutex cache.

## 9. Политика gates: что делаем при лимите или неизвестности

Режимы ниже **предлагаемые**, ещё не CLI-флаги. Внедрение — отдельное изменение
поведения с документированием, не скрытое отключение нынешних O3 checks.

| Ситуация | Обычная сборка | Diagnostic / CI / release validation |
|---|---|---|
| Invalid IR / unsupported backend | Ошибка, бинарника нет | То же |
| Structural delta нельзя проверить локально | Полный function/program verifier | То же + сравнение incremental/full |
| Обязательный анализ исчерпал лимит | Resource diagnostic либо отказ от необязательного rewrite с сохранением проверенного baseline | Полная диагностика |
| Witness поддержан и проверен | Candidate может быть принят в рамках правила | Дополнительно differential tests |
| Witness отвергнут / semantic mismatch | Fail closed: диагностировать bug; не публиковать candidate | Сохранить repro, остановить gate |
| Oracle unsupported/fuel | Inconclusive; не добавлять «проверено» | Отчёт coverage gap; обязательный case блокирует gate |
| Optimization без witness | Только явная legacy/experimental policy либо отказ от rewrite в certified policy | Обязательное расширение evidence по принятому policy |
| Cache miss/corruption | Recompute; повреждённые данные не использовать | То же + regression |

Нельзя одновременно обещать «любая прежняя оптимизация», «тот же tiny latency» и
«все преобразования доказаны». Поэтому certified policy сначала имеет небольшой
whitelist и может давать более медленный бинарник. Расширение whitelist делается
по правилам/evidence, а не снятием требований.

Ограниченный oracle — дополнительная защита даже после witness, а не основание
забыть unsupported semantics. Выборочный oracle в fast mode **не даёт** той же
гарантии, что проверка всех нужных cases. Nightly sampling — поиск ошибок, не gate
с эквивалентной полнотой. Фоновая проверка опубликованного артефакта — telemetry,
а не синхронная гарантия корректности этого артефакта.

## 10. Закрыть оставшееся в языке и SIR, а не только ускорить обходы

### 10.1. Typed IDs и arena ownership

- Ввести разные `FuncId`, `LocalId`, `BlockId`, `ExprId`, `TypeId`, `StringId`,
  `RegionId`, `BorrowId`. Не один alias `type LocalId = usize`.
- Привязать local/block IDs к owner function/revision: один `LocalId` type сам
  по себе не исключает подстановку local из другой функции. Конструкторы закрыты,
  boundary checks проверяют owner; scoped views не выпускают чужие handles.
- Для append-only immutable phase arenas — простые typed indices с закрытым
  owner, без лишней generation-проверки на каждом доступе.
- Для delete/reuse mutable arenas — checked identity/index/generation, retire
  при exhaustion, исключить ABA. Существующий `CheckedArena<T>` — отправная точка.
- При freeze/remap таблицы переноса проверяются; нельзя переносить старый receipt
  на remapped IDs без проверки соответствия.
- Width reduction до u32 допустим только с limit/checked conversion; не делать
  capacity silently wrap ради компактности. Размеры handles измерять.

### 10.2. Collections / slices: политика safe-by-construction

Начальный, консервативный контракт для Golda:

- Пока жив borrow/view, запрещена операция, которая может invalidate его
  storage/элементы/порядок. В частности, growth/reserve/reallocation/free и
  structural removal нельзя легализовать одной проверкой capacity.
- Mutable borrow эксклюзивен для пересекающейся области; immutable borrows
  совместимы, пока нет конфликтующих mutation. Disjoint split допускается только
  через проверенный API с явными диапазонами и происхождением.
- `reserve` → затем borrow → работа без structural changes → конец borrow —
  основной быстрый idiom. Borrow снимается по корректному liveness/NLL анализу,
  не только по последнему текстовому use в одном блоке.
- Exported slice хранит/несёт проверяемое происхождение region и lifetime;
  aggregate/Option/Result/call return не должны стирать эту информацию.
- Owned allocation не escape-ится за frame/owner; move передаёт обязательства,
  free разрешён один раз после окончания borrow. Defer/error paths учитываются.
- Для динамических patterns, которые нельзя статически доказать, сначала явный
  checked-handle API с runtime generation/range checks, не неявный unsafe escape.
- Если structural invalidation запрещена статически, не нужна runtime generation
  проверка при каждом обычном slice read. Но bounds/alias proofs всё ещё нужны.

Это **предложение семантики**, а не описание уже реализованного borrow checker.
До утверждения контракта нужны positive/negative fixtures и список несовместимых
прежде принимаемых программ. Нельзя обещать нулевой runtime cost всем patterns.

### 10.3. Initialization, types, ABI, regions

- Отдельные логические types и physical storage: `Bool` не превращается в `Int`
  из-за SRET. Для raw aggregate words нужны explicit pack/unpack operations,
  schemas и provenance. Убрать широкую Bool↔Int совместимость verifier только
  после исправления producer/lowering, а не сломав существующие корректные cases.
- Полный список intrinsic signatures: arity, widths, memory/effects, target support.
- Definite initialization: параметры initialized, locals uninitialized, merge
  через пересечение достижимых predecessor facts, корректные loops/backedges,
  read-before-write, cleanup/exception-like exits. Если нет SSA, не выдавать
  обычный local-slot анализ за SSA dominance proof.
- Value definitions/use sites и dominance проверяются после настоящего SSA
  lowering; для non-SSA SIR проверять соответствующие ему инварианты отдельно.
- Region/borrow facts проходят через CFG/calls и summaries; recursive summaries
  считаются fixed point. Неизвестный callee получает conservative effects.
- ABI checker проверяет actual calling convention, fat pointers, aggregate return,
  alignment, saved registers, stack arguments, parameter limits и target layouts.
  Одного совпадения числа arguments недостаточно.

### 10.4. Зафиксировать численную и observable семантику

До расширения правил записать таблицу: constant/runtime/CTFE overflow, signed/
unsigned casts, width truncation, shifts, `/`, `%`, `/?`, MIN/−1, float NaN/zero/
rounding/denormals/FMA, endian/alignment, trap kind, eval order, cleanup order,
I/O/MMIO/atomics и concurrency. Нынешнее расхождение constant/runtime overflow
нужно явно решить, а не переносить случайное поведение x86 в новую спецификацию.

Отдельный аудит emitters: все offset/size additions, checked align, branch/call
ranges, relocation patch bounds, immediate encodings, file format sizes, runtime
helpers и allocator exhaustion. Machine-output gate валидирует layout-dependent
ограничения даже при полностью sealed SIR. ARM/RV capability расширять только
с oracle + emulator/real-hardware tests; header checks остаются только format tests.

## 11. Почему это может ускорить и compiler, и готовые программы

| Механизм | Compiler win | Native win | Условие / возможная цена |
|---|---|---|---|
| Seal Once | Нет соседних повторных full scans | Сам по себе отсутствует | Цена первого seal, immutable snapshots |
| Dense Facts | Меньше allocations/search/repeated inference | Сам по себе отсутствует | Metadata memory и maintenance |
| Delta Frontier | Recompute только dependency closure | Сам по себе отсутствует | Нелокальное изменение всё ещё дорого |
| Witness Gate | Меньше full executions на простых rewrites | Позволяет безопасно принимать rewrite | Checker может требовать dataflow |
| Capsules + replay | Меньше повторного semantic work | Нет прямого ускорения | Coverage ограничено cases |
| Проверенные ranges/borrows | Повторное использование analysis | Bounds-check elimination, noalias-based optimizations | Только действительные proofs, не hints |
| Compact typed IR | Кеш-локальность, меньше string work | Косвенно через доступные opts | Migration complexity, owner checks |

Действительный выигрыш считается как сэкономленная работа **минус** metadata,
checking, snapshot, synchronization и memory traffic. Если оптимизация verifier
ухудшает весь compile pipeline, она не проходит performance gate.

## 12. Измеримые бюджеты: цели, не полученные результаты

### 12.1. Baseline и метрики

B0 — нынешняя hardening-версия с repeated full verification и текущим oracle.
B1 — тот же набор гарантий с новым механизмом. Дополнительно мерить нижнюю границу
compile-only без validation **только как benchmark experiment**, не поставляемый
пользователю unsafe mode. Нельзя сравнивать B1 с B0, отключив часть обязательств.

Корпус: tiny programs, все examples/tests, generated functions с 1k/10k/100k
узлов, call-dense code, CFG-dense code, deep expressions, aggregate-heavy/generic
programs, большие проекты, invalid/adversarial inputs, cache-collision fixtures.
Отдельные сценарии: cold process, warm same input, one-constant edit, signature/
layout edit, recursive callee edit, whole-program rewrite, cache disabled.

Метрики:

- total compilation wall/CPU time; verifier/oracle/index/snapshot time;
- nodes read/rechecked, allocations/count/bytes, peak RSS;
- exact reuse hits и причины invalidation, lock contention;
- oracle preparation/steps/cases/comparisons/unknown reasons;
- code size и native runtime отдельно по O-level и target;
- denominator coverage: eligible cases/functions/operations и реально проверенные;
- p50/p95, variance и cold/warm различие, не только лучший запуск.

Протокол: фиксированные compiler binary/features/corpus seeds, release builds,
раздельная сборка и запуск benchmark, прогрев только warm сценариев, чередование
B0/B1 серий, достаточные повторения до устойчивых интервалов. CLI startup/file I/O
и in-process compilation измерять раздельно. Не загрязнять Git большими dumps.

### 12.2. Начальные performance targets

Эти числа — **гипотезы для acceptance gate**, пересматриваемые после baseline:

| Область | Цель |
|---|---|
| Structural fast path | 0 per-node heap allocations; отсутствие repeated callee scans |
| Повторный gate того же sealed объекта | Нет IR traversal; только receipt/dependency checks |
| Full compiler с mandatory validity checks | Целиться в overhead ≤3% p50 / ≤5% p95 на medium/large corpus относительно benchmark lower bound |
| Tiny compile | Отдельная absolute overhead цель ≤10 мкс для mandatory checks; не переносить её на arbitrary-size input |
| Incremental constant edit | Не читать неизменённые function bodies, если dependency closure их не затрагивает |
| Oracle в обычном fast policy | Отдельный экспериментальный потолок min(2% compile budget, 100 мкс) для дополнительного исполнения; при нехватке — Inconclusive/отказ от rewrite согласно policy |
| Полный independent oracle | Нет обещания constant-time или ≤2%; запускается с явными лимитами и отчётом |
| Native code после verifier-only refactor | Одинаковые bytes при тех же настройках, если не исправляется отдельный compiler bug |
| Memory | Предварительная цель metadata+snapshots ≤15% peak RSS на representative corpus; отдельно стресс/oversized cases |

Для бюджета oracle сначала нужна оценка стоимости без дорогого «измерить каждую
инструкцию часами». Использовать deterministic work units и калибровать wall time
на benchmark; OS sandbox с wall/memory ceiling — дополнительный предел, не
детерминированная семантика. Превышение цели скорости не оправдывает пропуск
mandatory checks. Если цель не достигнута — публикуем реальные цифры/пересматриваем
архитектуру, а не меняем значение «проверено».

«Общий overhead почти нулевой» допустимо утверждать только по whole-pipeline
замерам: например, экономия повторных обходов/клонирования действительно
компенсировала новую работу. Не обещать это заранее и не скрывать отдельную цену
oracle за ускорением другого этапа.

## 13. Этапы внедрения и критерии закрытия

Все этапы — будущие задачи. Галочки ставятся по артефактам и тестам, не по наличию
красивого названия модуля. Первые этапы можно делать без полной перестройки SIR.

| Этап | Действия / основные файлы | Gate завершения |
|---|---|---|
| P0 — Measure & cache correctness | Bench counters; `tiers.rs` exact cache key/dependencies/collision handling; baseline report | Reproducible B0, forced collision + struct/CPU invalidation tests |
| P1 — Cheap full verifier | `sir_verify.rs`: no-allocation traversal, preindexed calls, bottom-up types, bounded iterative work; полный intrinsic schema | Тот же или усиленный rejection corpus, 0 per-node alloc, benchmark B1 |
| P2 — Seal boundaries | Verified wrappers; `lib.rs`, emitters; immutable environment; raw adapters остаются checked | Нельзя изменить sealed data через public API; repeated gates без traversal; range checks сохранены |
| P3 — Typed IDs | `ast.rs`, frontend, passes, codegen; owner/revision binding; checked remap | Compile-fail kind tests, foreign-owner/stale/remap/exhaustion negative tests; все consumers migrated |
| P4 — Complete validity | Logic/storage split, types/ABI/intrinsics, initialization, CFG, effect/region summaries | Corrupt-IR corpus для каждого инварианта, no Unknown-as-valid в заявленной модели |
| P5 — Transactional deltas | Rewrite APIs, dependencies, reverse uses/calls, conservative legacy invalidation | Incremental/full comparison на всех pass boundaries и generated edit sequences |
| P6 — Oracle engine | `reference_eval.rs`, новый bounded bytecode engine, explicit outcomes, independent semantics | Tree/bytecode/native differential + traps/fuel/uninitialized/memory limits corpus |
| P7 — Witness + capsules | Простой rule whitelist, checker, function capsules; `trust.rs`, `tiers.rs` | Каждое enabled certified rule имеет checker/negative witness tests; unknown policy tested |
| P8 — Collections/lifetimes | `SPEC.md`, frontend borrow/escape, std collections/arena API | Approved invalidation semantics; source-level grow/free/remove/escape/alias/defer tests |
| P9 — Memory/FP/machine | Oracle regions/observations/FP, allocator+encoding audit, target execution CI | Native vs oracle по supported matrix; ARM/RV execution, не только emit |
| P10 — Release & migration gate | Perf/coverage report, docs, diagnostics; сохраняем Rust oracle | Нет silent skips, regression budgets соблюдены либо явно приняты; только затем component self-hosting |

Частичный порядок: P0 → P1 → P2. P3 и спецификацию P8 можно вести параллельно
после P0; P4 уточняется вместе с ними. P5 требует достаточно стабильных P2–P4.
P6 можно начинать от текущего SIR, но bytecode adapter нужно обновлять вместе с
семантикой. P7 опирается на проверенные dependencies/effects и P6. P9 растёт по
операциям, не одним обещанием «полная поддержка». P10 требует закрытых gates всех
заявляемых областей; непокрытые области явно unsupported, не «наверное безопасны».

## 14. Обязательные adversarial/regression проверки

- Неверный cached key, forced hash collision, stale receipt, смена verifier/schema/
  target/features/layout при тех же именах и числе узлов.
- Изменение callee body/effects внутри recursive SCC, без смены signature.
- Нарочно незарегистрированная mutation, удаление def, reused entity ID,
  неизвестный alias, новый predecessor, unreachable→reachable block.
- Stack-safe обработка deep trees, bounded memory на огромных counts/frames,
  generation/epoch/counter wraparound и resource diagnostics.
- Witness с ложным range, неверной width, пропущенным trap/effect, старой revision;
  `x * 0` с observable/diverging x; unsafe FP reassociation.
- Oracle poisoned recycled frame, неверная capsule closure, different alias graph,
  opaque callee, nondeterministic input, corrupt bytecode, interpreter internal error.
- Collection growth/remove/free при живых nested/returned/aggregate-stored slices;
  alias conflict через calls/branches/loops, early return/defer/error cleanup.
- Все численные крайние случаи, bounds-check hoisting с меняющимся length,
  integer wrap в induction, tail/overlap/alignment при SIMD.
- Reducer/minimizer сохраняет mismatch и необходимые preconditions/alias graph;
  reproducible seed, pre/post SIR, rule/pass/options/semantics versions в repro.
- Быстрый production checker и медленный reference checker должны иметь отдельные
  solver/traversal paths; общий parser/AST допустим с документированным риском
  common-mode bug. Для frontend correctness — отдельные lexer/type fixtures.

## 15. Критерий «сделано хорошо», а не «идеально на словах»

Закрытие плана означает: у каждой заявленной гарантии есть спецификация, gate,
отрицательные тесты, измеренная стоимость и честная граница покрытия. У каждой
оптимизации проверки есть аргумент, почему пропущенная работа уже была выполнена
на тех же immutable данных или заменена достаточной проверкой основания.

Самая дешёвая корректная проверка — та, которую не нужно повторять, потому что
её результат всё ещё действителен. Самая опасная «бесплатная» проверка — та,
которую перестали выполнять, но продолжают считать успешной.
