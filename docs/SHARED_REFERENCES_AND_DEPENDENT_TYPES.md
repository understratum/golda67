# P4 continuation: shared references и dependent core

Дата: 2026-11-28. **Это реализация очередного шага, не завершение P4 или
полной интеграции dependent types во все runtime-типы Golda.**

Пример: [17_shared_references_and_dependent_core.gld](../examples/17_shared_references_and_dependent_core.gld).

## 1. Неизменяемое заимствование `&T`

```golda
fn read[T](p: &T) -> T { return *p }
fn main() -> int {
    let mut x = black_box(7)
    let r: &int = &x
    let s = &x
    let sum = read(r) + *s
    // Оба последних использования уже завершены.
    x = 9
    return sum + x
}
```

Поддержаны ссылки на стабильные инициализированные **scalar locals**: `int`,
`i/u1..64`, `bool`, `float`/`f64`, `f32`; копирование ссылки, generic inference,
аргументы и возврат ссылки на объект вызывающего. Несколько читающих ссылок
разрешены. Создание ссылки на temporary expression запрещено; `&mut T` не добавлен.

Пока ссылка может быть использована, запись в её исходный local запрещена.
Копии/возвращённые aliases продолжают удерживать исходный объект. После последнего
использования или замены ссылки другим origin исходный local снова доступен для
записи. Ветки и backedges учитываются, а не обрабатываются линейным source scan.
Возврат ссылки на local frame отклоняется. New reference type не принимается
raw-pointer/erased fat-pointer intrinsics и не может стать mutable slice.

**Ограничения:** ссылки на aggregates, references-to-references, поля/элементы,
OwnedBuf/DMA и другие линейные ресурсы пока не реализованы. Поэтому это ещё не
полная модель borrow всех типов, moves и frees. Existing `&[T]`/`&mut [T]` остаются
отдельными slice types с прежними ограничениями; эта работа не объявляет их
унифицированной моделью shared/exclusive references. В частности, полной freeze
семантики для всех старых immutable slice/erased ABI paths пока нет.

`&int[lo..hi]` пока явно отвергается: чтение через ссылку не должно создавать
непроверенное nonzero/range доказательство. Borrow integer local стирает singleton
refinement в read type до `int`. Для проверки значения нужно прочитать его и
выполнить проверку либо использовать total operations, например `div_or`.
Dependent core ниже пока не выдаёт runtime refinement contracts.

### Реализация и обязательные границы

- Новый logical `Type::Ref` отделён от slice/Fat/Int ABI classes. Совместимость
  referent storage encoding проверяется независимо от scalar register class.
- `SharedBorrow` требует Var scalar local, `SharedRead` проверяет logical kind;
  подмена read Int/Bool/Float, uninitialized referent или forged Fat carrier
  отвергаются mandatory verifier, не только frontend.
- x86 reference ABI сейчас двухсловный `(ptr, 1)`. Referent — register-word
  local storage, включая scalar f32; это **не** packed array storage. Native
  tests проверяют этот случай отдельно. ARM/RV reference execution не заявлено.
- В общем lifetime CFG добавлены shared-origin facts и backward value liveness.
  Последняя строится только для функций с новыми references, использует union
  на branches и общий fail-closed work budget. Liveness facts ограничены 16 MiB
  и вместе с borrow-state facts должны помещаться в существующие 64 MiB.
- Проверяются direct/indirect/vector writes и callee may-write conflicts для
  отслеживаемых origins. Interprocedural aliases консервативны; unrelated
  external objects могут оказаться неразличимыми. Это не field-sensitive proof.
- Address operand нельзя подменять scalar constant/copy. Исправлены GVN,
  single-use forwarding и supercompiler driving. Inlining callee с address-taken
  scalar local консервативно отключён до корректного remapping parameter storage;
  остальные passes и **все** mandatory verifier boundaries сохранены.
- Borrowed scalar storage принудительно остаётся stack word на весь frame:
  его нельзя держать только в регистре или переиспользовать через slot coloring
  после последнего direct read адреса. ABI signature map учитывает обе words
  Ref, в том числе когда параметры переходят из регистров на стек.


## 2. Настоящее зависимое ядро, не только const-generics

Добавлены `src/dependent.rs` и source-level `dependent` declarations. Это
предикативное total dependent calculus с:

- universes `U0`, `U1`, …, без `Type : Type` и без неявной cumulativity;
- зависимыми функциями `Pi[x:A] B`, lambda `lam[x:A] body`, `app(f, x)`;
- зависимыми парами `Sigma[x:A] B`, `pair(S, x, proof)`, `fst`, `snd`;
- identity types `Eq(A, x, y)`, `refl(A, x)` и equality elimination `transport`;
- `Nat`, `zero`/`0`, `succ`, natural induction `ind(motive, base, step, n)`;
- beta/projection/induction/transport definitional conversion и capture-avoiding
  substitution под binders.

```golda
dependent identity : Pi[A:U0] Pi[x:A] A = lam[A:U0] lam[x:A] x

dependent Witness : U0 = Sigma[n:Nat] Eq(Nat,n,2)
dependent witness : Witness = pair(Witness,2,refl(Nat,2))
dependent evidence : Eq(Nat,fst(witness),2) = snd(witness)

dependent add : Pi[n:Nat] Pi[m:Nat] Nat = lam[n:Nat] lam[m:Nat] ind(lam[k:Nat] Nat,m,lam[k:Nat] lam[ih:Nat] succ(ih),n)
dependent checked_sum : Eq(Nat,app(app(add,2),3),5) = refl(Nat,5)
```

Здесь motive индукции действительно может зависеть от значения `n`. Также
проверяется полиморфное доказательство симметрии Eq через transport, без аксиомы.
Неверное `refl`, свободная переменная, неверный step, sigma component или
universe level завершаются `E0910`. Нет механизма `assume`, общей рекурсии или
выдачи доказательства при timeout/unsupported.

`dependent name : type = term` проверяет **и type, и term** как closed expressions;
имя доступно следующим declarations. Биндеры разрешаются в de Bruijn indices,
а не заменой строк. Синтаксис и `*` dereference добавлены в LL(1) grammar;
существующий grammar conflict test проходит.

### Trust boundary и budgets

Terms находятся в append-only bounded DAG. `Id` содержит owner identity, поля
закрыты; child handles проверяются до вставки, forward edges/cycles невозможны.
`Checked` receipt нельзя сконструировать извне; он привязан к owner-bound term
и type. Foreign handles, invalid universes, исчерпание node/depth/fuel budgets
дают ошибку, не сертификат. Нормализация не использует Golda optimizer, CTFE
machine integer annotations или oracle VM как основание доказательства.

Текущие limits: 100000 nodes и 1000000 shared work fuel на compiler instance,
DAG depth 128, parser depth 96, universe levels до 32 (верхний universe не
является типом самого себя). Числовой sugar ограничен 0..256, но также обязан
поместиться в DAG/normalization depth; большие термы могут явно исчерпать budget.
Сами Nat — unary inductive terms, не wrapping i64.

### Что НЕ реализовано

Это ещё **не полноценная зависимая система runtime-языка**. Dependent namespace
отделён от обычных fn/types. Сейчас нельзя объявить runtime `Vec[T,n]` с runtime
`n`, получить bound certificate для произвольного runtime index, передать
доказательство в обычную функцию или автоматически снять bounds/refinement
checks. Доказательства проверяются при разборе declarations и не становятся
новыми SIR safety facts. Их отсутствие в SIR не даёт дополнительных разрешений
backend или `VerifiedProgram`.

Открыты интеграция dependent signatures/value indices с Golda runtime,
proof-preserving lowering/ABI, effects/lifetimes в dependent contexts, indexed
inductive families (например Vec/Fin), general eliminators, erasure policy и
дальнейший независимый audit kernel. Конечные tests не являются доказательством
метатеоретической soundness/consistency реализации. Выбранный пользователем
полный dependent scope остаётся целью, а не переименован в const-generics.

## 3. Проверки и оставшиеся P4 gates

На этой точке: **331 Rust tests debug/release**; новые suites —
`shared_reference_tests.rs` (18) и `dependent_type_tests.rs` (12).
Reference suites содержат 48 native binaries в сумме по O0..O3: scalar reads,
fat ABI, f32/subword, address-taken constants/parameters, переход через
  register argument limit и register/stack-slot lifetime regressions. Пример 17 дополнительно
исполняется на всех четырёх tiers. Все 17 examples проходят `golda check`,
3 Python benchmark-harness tests проходят. Новый performance/RSS A/B не проводился.

Dependent suite включает 36 пар положительных/отрицательных сложений,
polymorphism, shadowing/capture avoidance, зависимые projections/motives,
transport, malformed universes/types и fail-closed budgets/foreign owners.
Reference suite включает aliases/return/rebinding, branches/backedges, last-use,
encoding corruption, uninitialized storage, forged carriers и запрет refined-ref
nonzero laundering.

Полные descriptors/generation/flattened ABI и indirect byte-init masks/effects
по-прежнему не завершены: [DESCRIPTOR_BYTE_VALIDITY.md](DESCRIPTOR_BYTE_VALIDITY.md),
[P4_COMPLETION_GATES.md](P4_COMPLETION_GATES.md). Добавление theorem checker не
закрывает автоматически ни один из отсутствующих runtime invariants.
