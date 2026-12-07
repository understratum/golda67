# Независимая проверка scalar integer refinements

Дата: 2026-11-28. **Это расширение P4, не завершение P4.**
Оставшиеся исходные acceptance gates: [P4_COMPLETION_GATES.md](P4_COMPLETION_GATES.md).

## Подключение

`src/sir_ranges.rs` вызывается обязательным `sir_verify::verify_program` после
структурной, logical-type, initialization/lifetime и region проверок. Поэтому
он работает на существующих phase boundaries, при создании immutable revision,
при commit edit transaction и на raw emitter boundary. Проверки предыдущих
этапов не отключены и продолжают применяться ко всем функциям.

Новый анализ покрывает **замкнутую по исходящим user calls scalar часть** call
graph: scalar locals/parameters/results без aggregate/indirect memory и без
скрытых iterator writes `ParReduce`. Функции, вызывающие непокрытые функции,
также непокрыты. Это не делает входящие вызовы из непокрытой части независимо
доказанными: их frontend и прежние verifier gates сохранены, но общий
межпроцедурный refinement gate всё ещё открыт.

`VerificationStats.scalar_range_functions` и `uncovered_range_functions`
показывают покрытие этой проверки. Ненулевой второй счётчик — **не** доказательство
refinements непокрытой части. Даже нулевой счётчик не доказывает все P4 properties,
FP equivalence или корректность каждого optimizer rewrite.

## Проверяемые обязательства

- `int[lo..hi]`, nonzero и narrow integer representation constraints на явных
  assignments, calls, returns и tail-self calls. Bool stores сохраняют `0..1`.
- CFG/structured branches, merges, while/backedges и ForRange body bounds.
  Недоказанный факт после widening не превращается в успешное доказательство.
- Делители обычных `/` и `%`: nonzero и исключение `MIN_I64 / -1`.
- Nonnegative-dividend / positive-divider metadata, используемая division
  lowering и runtime-divider hoisting. Эти факты выводятся из тела, не из самих
  `lhs_iv/rhs_iv`. Остальные operand annotations не объявляются доказанными.
- Unsigned domain для `RuntimeDivMagic`; корректность содержимого reciprocal
  multiplier/shift slots этим анализом **не** доказывается.
- Sparse enum discriminants на scalar boundaries: отдельные непрерывные
  сегменты допустимых tags, а не один interval hull через недопустимые tags.
  Nominal forwarding сохраняет уже проверяемый inductive enum invariant.
- ForRange/ParReduce не могут неявно записывать integer iteration values в
  nominal enum slot. Эта structural проверка применяется и вне scalar fragment.
- Type refinements за пределами signed-i64 representation, inverted и пустой
  `[0,0, !=0]` отвергаются metadata preflight для всей программы.

Локальные `requires`-derived unary parameter ranges теперь сохраняются в
lowered parameter/local types; раньше они оставались только во временных parser
scopes, тогда как arithmetic annotations могли использовать более сильные факты.
Новых runtime assertions не добавлено. Общие relational requires/ensures и
proof-to-dependent-kernel bridge этим изменением не реализованы.

## Абстрактное исполнение и ограничения ресурсов

Факты получаются из literals, parameter contracts, machine arithmetic transfer
rules, checked callee result contracts и ветвления. Integer operations учитывают
machine wrapping; mathematical range за i64 не используется как positive proof.
Short-circuit и select анализируют только достижимые arms и соответствующие guards.

Structured control flow переводится в bounded graph, затем вычисляется fixed
point. Widening применяется только к loop-carried definitions: widening всех
locals во внутреннем цикле теряло invariant внешнего iterator и выдумывало его
wraparound. Повторный checked replay выполняется после сходимости.

Лимиты: 200 000 graph nodes/function, 256 nesting/expression depth, 1 000 000
widening-mask words/function, 2 000 000 graph-write-scan steps/function,
20 000 000 range execution steps/program; до 64 MiB учтённых graph/state buffers
и отдельно до 16 MiB временных environment copies. Неограниченный рекурсивный
clone больших environments не допускается. Exhaustion даёт E0901, не receipt.
Enum directory и contiguous-tag segments строятся один раз; проверки принадлежности
используют hash lookup и binary search, не повторный sort всех variants.

## Проверка

- **365 Rust tests проходят в debug и release**, включая doctests.
- 32 новых integration tests: corrupt returns/assignments/parameter contracts,
  nonzero/sign/divider forgery, signed overflow/wrapping, diamonds/CFG/backedges,
  recursion/tail calls, sparse tags, hidden iteration writes, edit invalidation,
  emitter boundary, state-budget rejection и честность coverage counters.
- В них 8 новых native x86-64 binaries (2 sources × O0..O3) проверяют signed
  division и guarded division. Compile-only nested-loop и abs regressions также
  проходят O0..O3; они не выдаются за native executions.
- Два новых unit tests: finite comparison binary transfer rules с отдельным
  evaluator на Rust machine operations (более 500 000 concrete comparisons,
  включая MIN/MAX и wrapping) и intersection/nonzero model.
- Старый storage test, принимавший `return 7` как `int[0..1]`, теперь проверяет
  E0901 и отдельный корректный positive case `return 1`. Scalar register-class
  compatibility и value refinement больше не смешиваются в этом случае.

Логи: `tmp_bench/p4_scalar_range_debug.log`,
`tmp_bench/p4_scalar_range_release.log` (локальные ignored artifacts).
Finite corpus — regression evidence, не универсальное доказательство.
Performance/RSS A/B для этого изменения не проводился.

## Что не закрыто

Aggregate/indirect value ranges и byte masks, guarded recursive memory summaries,
полная descriptor identity/offset/generation связь, все annotations/rewrite
proofs, aggregate ABI, FP matrix и dependent runtime/proof bridge остаются
незавершёнными. Непокрытая часть не переименована в «завершённый P4 subset».
