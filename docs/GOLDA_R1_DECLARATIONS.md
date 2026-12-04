# R1 — sealed explicit function declarations

Дата: 2026-11-28. Статус: **increment реализован; R1 IN_PROGRESS**.
Продолжение [random-access I/O](GOLDA_R1_RANDOM_IO.md).

Исторический snapshot этого increment: последующие source changes и актуальная
регрессия описаны в [source I/O increment](GOLDA_R1_SOURCE_IO.md). Hashes ниже
относятся к завершённому declarations snapshot, не к более новым исходникам.

## Scope и синтаксис

B0 уже принимал `fn f(...);`, но просто перезаписывал signatures. Теперь этот
синтаксис имеет проверяемый контракт: **одна global function identity, совместимые
повторные объявления и ровно одно тело**. Это не external linkage и не новая
OS intrinsic. Декларация позволяет forward/mutual calls без неявного pre-scan:

```golda
fn odd(n: int) -> bool;
fn even(n: int) -> bool {
    if n <= 0 { return true }
    return odd(n - 1)
}
fn odd(value: int) -> bool {
    if value <= 0 { return false }
    return even(value - 1)
}
```

Без предварительного объявления later-defined call по-прежнему **E0012**.
Исторический R0 `forward_call` probe не переписан и не стал ложным positive.
Это выбор **явной декларационной фазы**, не arbitrary order-independent parsing.
Типы/константы/generic templates должны быть доступны в существующем порядке.

## Identity и matching

Новый B0 ledger в `frontend.rs` хранит исходную signature, declared-pure flag,
наличие definition и span первого объявления. Matching проверяет:

- число, порядок и **точные nominal/refined типы** параметров;
- comptime-parameter flags, точный return type;
- explicit `pure` / `irq_safe` annotations;
- requires/ensures: порядок clauses и expression trees.

Имена параметров можно менять: contract variables сравниваются по **позициям
параметров**, а не по spelling. Formatting/spans не участвуют. В `ensures` функции с non-void return
`result` — reserved return binding и не приравнивается параметру с тем же именем.
Для void-return functions параметр с именем `result` остаётся обычным параметром
и сравнивается по позиции; отдельный negative test проверяет его перенос на
другую позицию. Сравнение использует iterative prefix encoding expression trees; это не
символьное доказательство эквивалентности. Например, `x >= 0` и `x > -1` не
объявлены одинаковыми contracts только потому, что могут быть эквивалентны.

Repeated matching prototypes разрешены до/после body. Поздний prototype **не
стирает inferred purity** и сведения о существующем body. Заменить body вторым,
даже текстуально одинаковым, нельзя. Generic templates тоже не могут молча
перезаписать одноимённую function/template. Generic **prototypes** пока не
поддерживаются: требуют template body перед instantiation, fail closed.
Это не завершённая coherence policy traits/impls — она остаётся в R5.

| Ошибка | Policy |
|---|---|
| E0112 | Conflicting declaration, duplicate body/function-template identity либо unsupported generic prototype |
| E0113 | Declaration без definition, в том числе unused или main |
| E0012 | Call до объявления, как раньше |
| E0402 | Constant call не имеет доступного вычислимого body |

Unresolved selection детерминирован: минимальный `(span.start, name)`, не
HashMap iteration order. Проверка происходит после разбора проекта, **до**
публикации CompiledProgram и синтеза native test main. `golda test` по-прежнему
заменяет полноценный user main, удаляя и его ledger entry перед synth main.

## Safety, lowering и CTFE

Prototype даёт call signature, **не** доказанное тело или нулевое значение.
Pure prototype может использоваться в pure call graph, но matching pure body
обязан пройти прежние purity checks. Снять annotation в definition нельзя.
Requires проверяются на calls; ensures и lifetime/ownership — на definition и
mandatory SIR verifiers. Drop/change contract не является допустимой заменой.

Forward nominal return использует обычный typed aggregate/SRET ABI;
borrowed `str` и `&[u5]` сохраняют descriptor/lifetime rules. Ни новые pointer
casts, ни unchecked lowering, ни внешние stubs не добавлены. Declarations сами
не создают machine-code functions; call relocations связываются с единственным
обычным body. Новых backend encodings/OS target capabilities здесь нет.

Const call **до body** не выполняет будущий body и отклоняется с E0402.
После body прежнее CTFE работает. Repeated prototype после body не отключает
inferred-pure CTFE. Это не новый fixed-point CTFE evaluator.

## Golda multi-file project fixture

`selfhost/r1/declarations/`:

- `interface.gld`: nominal `DeclToken {kind:u5,payload:int}` и три prototypes;
- `even.gld` / `odd.gld`: импортируют интерфейс, определяют mutually recursive
  функции в разных файлах;
- `probe.gld`: импортирует оба, вызывает forward-defined nominal constructor,
  содержит два встроенных Golda test blocks.

```sh
golda run -O2 selfhost/r1/declarations/probe.gld
golda test -O2 selfhost/r1/declarations/probe.gld
cargo test --test declaration_runtime_tests
```

Existing B0 file bundler остаётся textual DFS с canonical-path visited-set и
одним **плоским project function namespace**. Diamond/cyclic imports могут
делить явно объявленные identities, если interface попал до calls. Два тела
одного имени из разных файлов теперь конфликтуют, а не выбираются молча.

**Не реализовано этим increment:** namespaces/export visibility, separate
compilation, отдельный module symbol table, arbitrary forward type declarations,
package resolution, перенос lexer/import scanner на Golda. Import spec policy
и line-based bundling не расширены (в частности, это не обещание произвольных
UTF-8/space module specifiers). Rust file loader пока temporary B0 tool; Golda
fixture — consumer этого loader, не самостоятельный Golda project compiler.

## Проверки

`tests/declaration_runtime_tests.rs`: 8 tests, включая O0–O3:

1. **15 negative signature/template/body cases × 4 tiers**: type/width,
   refinement, arity/return, mutability, comptime flags, purity, duplicate body,
   generic/non-generic collisions и generic prototypes.
2. Unused/missing/main declarations → E0113; повторная проверка diagnostics
   выбирает первое source declaration; implicit forward call остаётся E0012.
3. Alpha-renamed contract parameters принимаются. Drop/change/reorder параметров
   в contracts и `result`/parameter collision не обходят matching.
4. Prototype не выдумывает CTFE result, purity, pre/postcondition proof или
   lifetime local array. Повторный prototype не стирает ранее inferred purity.
5. Native parity: **24 inputs × 4 tiers = 96 executions**, expected value от
   независимой формулы parity. На исходном **unoptimized verified SIR** для
   inputs 0..7 также проверены tree evaluator, VM и memory oracle (32 cases
   каждым). Эти сравнения не объявлены поддержкой всех optimized IR forms.
6. Настоящий multi-file fixture: typed return, normal/diagnostic native emission,
   повторная сборка даёт те же bytes на каждом tier.
7. Temporary cyclic/diamond project: одна definition на canonical imported
   function; duplicate file bodies → E0112, header-only project → E0113.
8. Forward borrowed str/u5-slice ABI и memory safety checks сохраняются.

При первоначальной попытке выполнить **optimized** IR через tree oracle
получены ResourceLimit/Unsupported. Эти ответы **не засчитаны как agreement**.
Oracles проверяют bounded source SIR inputs, native tier matrix отдельно
сравнивается с формулой parity; interpreter/verifier budgets не увеличены.
Golda embedded tests покрывают inputs 0..23 на всех tiers и nominal return.

После debug preflight дополнительно исправлен corner case alpha-matching
`result` в void-return contracts; fresh полный baseline **завершён**:

| Проверка | Измеренный результат |
|---|---|
| Cargo debug | **634 passed**, 0 failed, 0 ignored |
| Cargo release | **634 passed**, 0 failed, 0 ignored |
| Новая declarations suite | **8/8**, входит в оба профиля выше |
| Golda runtime/project executions | **84 успешных выполнения** на O0–O3 |
| Уникальные Golda test blocks | **19**: 76 tier executions + 8 повторов импортированных metadata tests |
| Full baseline | **287 records, 0 unexpected** |
| Freshness | **201 source hashes**, stable_sources=true; все сверены с текущими bytes |
| Tooling | **11** receipt harness tests + 3 benchmark harness tests прошли |

Проверены raw SHA256 компактного receipt, все source hashes (включая 4 файла
нового project fixture) и соответствие source/compiler hashes отдельного Golda
receipt полному запуску. Inventory: 68 Rust compiler files / 69 022 physical
lines; 34 Rust test files / 10 281 lines. Это размер B0, не процент rewrite.

## Receipt / migration / remaining

Полный receipt: [GOLDA_R1_DECLARATIONS_RECEIPT.json](GOLDA_R1_DECLARATIONS_RECEIPT.json).
Raw logs/receipt: ignored `tmp_bench/r1_declarations/`; отдельные Golda runtime +
project-test executions: `tmp_bench/r1_declarations/golda_tests.json`.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_declarations \
  --summary docs/GOLDA_R1_DECLARATIONS_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_declarations/receipt.json
```

Ledger: **127 retirement rows / 20 R1 Golda assets**, не процент rewrite.
Golda project/interface/tests сохраняются в G. B0 ledger/signature/contract keys
→ Golda symbol/declaration phases R1–R4; Rust fixture/negative/oracle driver →
Golda independent tests R1–R10. Frozen R0 и R1 capability expectations не изменены.

**R1 IN_PROGRESS:** Windows host parity, recoverable allocation/collections,
оставшиеся необходимые host операции, Golda module loading и самостоятельный
native multi-file project driver. Этот increment закрепляет explicit function
declaration model, но не закрывает весь deterministic module/dependency scope.
Frontend refinement-LHS defect, bounded borrow-state analysis и P4 blocks 1/2
residuals остаются открытыми в R4/R6. Ускорение rewrite не заявляется.
