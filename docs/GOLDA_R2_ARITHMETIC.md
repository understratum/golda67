# GOLDA R2 — arithmetic foundation (zone A2)

Status: срез 1 (checked i64 div/mod + receipts). Остальное — см. «Не входит в срез».

Решения: журнал `arena/2b627d7a-golda67`, `docs/AGENT_COORDINATION.md`,
`D-R2-ARITH` (коммит `895a5b1`) и `D-R2-ARITH-2` (коммит `036be72`).

## Семантика языка (не меняется в R2)

- Сырые `/`, `%` и `@div_trunc` — total: деление на 0 и `MIN / -1` дают `0`.
  Это определение языка; пересмотр возможен только в R5.
- Внутри `selfhost/core/` сырые `/`, `%` и `@div_trunc` на операндах, которые
  могут быть нулём или парой (`MIN`, `-1`), запрещены. Использовать checked-API.
- Сырое `a / b` с недоказанным делителем отвергается фронтендом (E0101),
  `MIN / -1` при возможном `-1` — E0105. Это существующие диагностики.

## Checked-API (`selfhost/core/arith.gld`)

Каждая операция возвращает квитанцию `Chk { ok: bool, value: int }`.
При `ok == false` значение не используется. Новых кодов ошибок нет.

| функция | условие `ok == false` | при `ok == true` |
|---|---|---|
| `chk_add(a, b)` | переполнение i64 | `a + b` |
| `chk_sub(a, b)` | переполнение i64 | `a - b` |
| `chk_mul(a, b)` | переполнение i64 | `a * b` |
| `chk_div(a, b)` | `b == 0` или `(MIN, -1)` | совпадает с сырым `a / b` |
| `chk_mod(a, b)` | `b == 0` или `(MIN, -1)` | совпадает с сырым `a % b` |

Деление разбито по знаку делителя (`b > 0`, `b < -1`, `b == -1` отдельно), чтобы
интервал делителя не содержал `0` и `-1` и фронтенд принимал сырое `/`.

## Пины (`tests/r2_arith_core_tests.rs`)

- native O0 и O2 — значения и `ok` по всем 26 случаям.
- `reference_eval` и `oracle_vm` — `ok` и значения для `div`/`mod`.
- `add`/`sub`/`mul` — в движках `Unsupported` (см. ниже), пин как есть.

## Известные пробелы движков (зона A4)

- `reference_eval` и `oracle_vm` возвращают `Unsupported` для `@overflow_add`,
  `@overflow_sub`, `@overflow_mul`, `@wrap_add`, `@wrap_sub`, `@wrap_mul`.
  Native O0/O2 работает корректно. Измерено probe-ом на `c1b5b5c`/`44a970b`
  (PR #278). Поддержка — отдельный одобренный пакет A4 (прецедент #274 mulhi).
  Пины `Unsupported` в тесте ссылаются на этот пакет и должны быть сняты при его мерже.

## Срез 2: замер (PR #289, probe, не в финальном тесте)

Методика: для каждой формы — SIR-компиляция; native O0/O2 (печать f(a, b) по сетке
16×16 граничных значений u64); `reference_eval`, `oracle_vm`, `memory_oracle` (`main(a, b)`
по той же сетке). Эталон — Rust-спецификация. Класс: spec-exact / Unsupported / расхождение.

| форма | native O0/O2 | reference_eval | oracle_vm | memory_oracle | класс |
|---|---|---|---|---|---|
| `@mul_hi64(a, b)` (int) | 256/256 exact | 256 exact | 256 exact | 256 exact | spec-exact |
| `@umul_hi64(a, b)` (int) | 256/256 exact | 256 exact | 256 exact | 256 exact | spec-exact |
| `mul_hi64(a, b)` без `@` | E0012 unknown function | — | — | — | пробел вызова (каталог `@`) |
| `@overflow_add(a, b)` (int) | 256/256 exact | 256 Unsupported | 256 Unsupported | 256 Unsupported | Unsupported (движки) |
| `@overflow_sub(a, b)` (int) | 256/256 exact | 256 Unsupported | 256 Unsupported | 256 Unsupported | Unsupported (движки) |
| `@overflow_mul(a, b)` (int) | 256/256 exact | 17 exact, 239 Unsupported | 17 exact, 239 Unsupported | 17 exact, 239 Unsupported | частично Unsupported (движки) |
| `@wrap_add`, `@wrap_mul` (int) | 256/256 exact | 256 Unsupported | 256 Unsupported | 256 Unsupported | Unsupported (движки) |
| `u64` identity `a` | 256/256 exact | 256 Unsupported | 256 Unsupported | 256 exact | Unsupported (тип u64 в движках) |
| `u64` `a + b`, `a * b` (wrap) | 256/256 exact | Unsupported | Unsupported | 256 exact | spec-exact (wrap, тихий) |
| `u64` `a & b`, `a \| b`, `a ^ b`, `~a`, `a == b` | 256/256 exact | Unsupported | Unsupported | 256 exact | spec-exact |
| `u64` `a < b` (сырой) | 110/256 расхождение | Unsupported | Unsupported | 110/256 расхождение | **расхождение: знаковое сравнение** |
| `u64` `a >> 63` (сырой) | 80/256 расхождение | Unsupported | Unsupported | 80/256 расхождение | **расхождение: арифметический сдвиг** |
| `u64` `(a >> 63) == 1` | 80/256 расхождение | Unsupported | Unsupported | 80/256 расхождение | следствие сдвига |
| `u64` `(a >> 63) & 1` | 256/256 exact | Unsupported | Unsupported | 256 exact | spec-exact |
| `u64` флип знака + signed `<` | 256/256 exact | Unsupported | Unsupported | 256 exact | spec-exact (используется как `u64_lt`) |
| `u64` перенос `a + b` (флип) | 256/256 exact | Unsupported | Unsupported | 256 exact | spec-exact |
| `u64` заём `a < b` (флип) | 256/256 exact | Unsupported | Unsupported | 256 exact | spec-exact |
| `u64` переполнение `a * b` (`@umul_hi64 != 0`) | 256/256 exact | Unsupported | Unsupported | 256 exact | spec-exact |
| `u64` `a * b` через int (`@int_cast`) | 256/256 exact | Unsupported | Unsupported | 256 exact | spec-exact |
| `@int_cast(u64, @umul_hi64(...))` | 256/256 exact | Unsupported | Unsupported | 256 exact | spec-exact (Unsupported в движках) |
| `u128`, `i128` (тип) | E0012 unsupported bit-width `128` | — | — | — | **нет типа** |
| `u64` деление `/`, `%` | не замерено | — | — | — | пробел: intrinsics только для int |

Причины `Unsupported` (измерено): тип `u64` (BitInt) не поддержан в `reference_eval` и
`oracle_vm` (`u64 identity`); функции, возвращающие struct, тоже `Unsupported`
(`struct_new_return_field`, PR #289); `@overflow_*`/`@wrap_*` — в движках не поддержаны (A4).

### Расхождения (не исправляются в R2: определение языка / src вне среза)

- Сырые `<` и `>>` на `u64` дают знаковый результат (native и memory_oracle
  согласованы между собой, но не со spec unsigned). В `selfhost/core/` не используются;
  вместо `<` — флип знакового бита (`u64_lt`), вместо `>>` — маска.
- Сырые `+` и `*` на `u64` молча оборачиваются. Это не соответствует требованию
  «overflow — явная ошибка»; для core обязательны квитанции `chk_*_u64`.

## Срез 2: квитанции (`selfhost/core/arith.gld`)

- `chk_add_u64`, `chk_sub_u64`, `chk_mul_u64` → `ChkU64 { ok, value: u64 }`.
  Перенос при сложении и заём при вычитании — через `u64_lt` (флип + signed `<`).
  Переполнение умножения — `@umul_hi64(int a, int b) != 0`.
- `wide_mul_u64(a, b)` → `Wide128 { hi, lo }` (точное 128-битное произведение).
- `wide_add_u128(ah, al, bh, bl)` → `ChkWide { ok, hi, lo }` (перенос из lo в hi;
  `ok = false` при переполнении 128 бит).
- Пины (`tests/r2_arith_u64_tests.rs`): native O0/O2 по сетке 16×16 (для `wide_add` —
  256 кортежей); reference_eval и oracle_vm — `Unsupported` с измеренной причиной.

## Не входит в срез (остаётся R2)

- Деление и остаток для `u64` (не замерено; intrinsics только для int).
- Checked-API для `i128`/`u128`: типов нет (E0012), пробел зафиксирован.
- Снятие пинов `Unsupported` в `reference_eval`/`oracle_vm` — после A4 (#285) и поддержки u64/struct.
- Квитанции для `@overflow_*` на u64 через движки — зона A4.
