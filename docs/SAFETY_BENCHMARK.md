# Safety verifier — первые измерения P0/P1

Дата: 2026-11-28. **Microbenchmark, не завершённый performance gate плана.**
Не измеряет native runtime и не доказывает ускорение whole-pipeline compilation.

## Воспроизведение

```sh
cargo run --release --quiet --example safety_bench
./target/release/examples/safety_bench
```

Среда этого измерения: Linux x86_64, Intel Xeon Processor @ 2.60GHz,
`rustc 1.92.0-nightly (caccb4d03 2025-09-24)`, release profile репозитория
(`opt-level=3`, thin LTO, codegen-units=1). Sandbox без закрепления за ядром;
нагрузка хоста не контролировалась. Все значения ниже — наносекунды на один
полный `verify_program`, не на один IR node.

В каждом процессе: 21 sample, 50 000 проверок/sample для tiny и 500/sample для
остальных fixtures. p50 — sample index 10, p95 — index 19 после сортировки.
Подготовка/парсинг SIR не входит в timed region. Обязательные проверки не отключены.

## B0: до изменений текущей итерации

Снято до исправления кеша, замены recursive verifier и введения borrowed seals:

| Fixture | p50 ns | p95 ns |
|---|---:|---:|
| tiny | 60 | 100 |
| linear1000 | 43 455 | 55 691 |
| functions128 (первоначально ошибочно назван calls128) | 21 967 | 23 493 |

В исходном fixture функции были pure и вызваны с константами. Frontend мог
свернуть calls: это **function-directory fixture, не retained-call benchmark**.
Имя исправлено, добавлен отдельный retained-call fixture с `black_box` и assertion
на число signature lookups. Старые числа не приписываются новому fixture.

## B1: iterative verifier + checked scalar fast path + preindexed calls

Три последовательных финальных запуска одного executable:

| Fixture | p50 run 1 | p50 run 2 | p50 run 3 | p95 run 1 / 2 / 3 |
|---|---:|---:|---:|---|
| tiny | 92 | 92 | 93 | 94 / 93 / 127 |
| linear1000 | 30 025 | 30 088 | 31 385 | 30 270 / 31 557 / 37 893 |
| functions128 | 11 057 | 11 042 | 14 153 | 11 487 / 12 437 / 20 835 |
| retained calls128 | 22 238 | 23 038 | 26 253 | 22 478 / 26 526 / 35 899 |

Проверяемый workload B1:

| Fixture | Functions | Expressions | Statements | Signature lookups | Max pending tasks |
|---|---:|---:|---:|---:|---:|
| tiny | 1 | 1 | 1 | 0 | 2 |
| linear1000 | 2 | 3003 | 1003 | 0 | 1003 |
| functions128 | 129 | 513 | 257 | 0 | 130 |
| retained calls128 | 129 | 769 | 257 | 256 | 132 |

Signature lookup считается отдельно при проверке arity и при проверке argument/
return classes: два indexed lookups на retained call, а не два линейных поиска.

### Что можно заключить

- В этих замерах linear1000 и functions128 проверяются быстрее B0.
- Tiny стал **медленнее**: примерно +32–33 ns в median, а не «бесплатное ускорение».
- У retained calls128 нет B0 для той же версии fixture; относительный выигрыш
  для него не заявляется.
- Первоначальная полностью generic iterative реализация была медленнее старой
  на linear1000 (p50 82 324 ns). Проверенный two-leaf Binary fast path устранил
  большую часть overhead без пропуска slot/type/depth/work checks.
- Sealed emitter gate больше не запускает structural traversal повторно на том
  же заимствованном объекте. Это свойство API, не измерение всей компиляции.
- Большее число проверок и добавленные work/depth limits означают, что B1 не
  является буквально тем же объёмом работы, что B0; отказ от части проверок
  источником выигрыша не был.

### Что пока не измерено / не закрыто

Нет interleaved B0/B1 серий, доверительных интервалов, cold/warm whole-compiler
benchmark, распределения allocator/RSS costs, adversarial corpus timings и
native-runtime замеров. Корректный cache key теперь хранит исходный input и layouts;
это имеет цену clone/hash/memory, которая должна войти в whole-pipeline benchmark.

Поэтому цели ≤3%/≤5% общего overhead из плана **не объявляются достигнутыми**.
Микрозамеры показывают направление и обнаруживают регрессии, но не закрывают P0/P1.
