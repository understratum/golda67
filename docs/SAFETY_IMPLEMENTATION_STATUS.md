# Выполнение safety/performance roadmap

Дата: 2026-11-28. План: [SAFETY_PERFORMANCE_PLAN.md](SAFETY_PERFORMANCE_PLAN.md).
Текущие гарантии: [SAFETY.md](SAFETY.md). Измерения: [SAFETY_BENCHMARK.md](SAFETY_BENCHMARK.md).

**План не закрыт. Self-hosting gate остаётся закрытым.**
Здесь фиксируется выполненная работа, а не обещание полной формальной безопасности.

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
- [ ] Полный cold/warm whole-compiler baseline, память/аллокации, interleaved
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
- [ ] Полный exhaustive intrinsic signature/schema catalogue.
- [ ] Завершённый аудит budget accounting для всех metadata и внешних входов;
  frontend/codegen/oracle stack/resource limits — отдельные незакрытые задачи.
- [ ] Полный reference-vs-fast checker corpus и performance acceptance gates.

### P2 — начальная borrowed-seal граница, этап не закрыт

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

### Подготовительная часть P6

- [x] Структурированный oracle API `Comparison::{AgreeOnCase,Mismatch,Inconclusive}`.
- [x] Inconclusive сохраняет результаты/причины обоих запусков; две одинаковые
  ошибки или fuel exhaustion не становятся equality proof.
- [x] Независимые одинаковые fuel budgets обоих запусков; legacy trust adapter
  использует этот API и сохраняет прежнюю семантику 0=inconclusive.
- [ ] Oracle bytecode engine, explicit execution/frame stacks, полные observations,
  memory/FP models, capsules и replay ещё не реализованы.

## Остальные этапы

| Этап | Статус |
|---|---|
| P3 Typed IDs с owner/revision во всём SIR | Не закрыт; существующая checked arena — только инфраструктура |
| P4 Complete validity / logical vs physical types | Не закрыт |
| P5 Transactional delta dependencies | Не реализован |
| P6 Independent oracle engine | Только scalar interpreter и structured comparison; не закрыт |
| P7 Witness checker / capsules | Не реализован |
| P8 Collections / invalidation / lifetimes | Не закрыт; новая семантика языка не введена |
| P9 Memory/FP/machine execution coverage | Не закрыт; ARM/RV execution CI отсутствует |
| P10 Release/performance/coverage + migration gate | Заблокирован незавершёнными этапами выше |

## Следующий шаг по зависимостям плана

Довести P0 measurement corpus и P1 schemas/reference tests, прежде чем объявлять
их завершёнными. Затем развивать P2 на уровне immutable function revisions и
согласованного environment. Не заменять оставшиеся full scans произвольными
`changed=false` flags и не выдавать раннюю borrowed-seal оптимизацию за P5.

## Проверка этой итерации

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
