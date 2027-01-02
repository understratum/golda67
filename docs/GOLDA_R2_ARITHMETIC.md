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
по той же сетке). `@overflow_*`/`@wrap_*` — сетка 11×11=121 граничных пар
(замер #285, `native_black_box_runtime_o0_o2_spec`, все четыре движка exact).
Эталон — Rust-спецификация. Класс: spec-exact / Unsupported / расхождение.

| форма | native O0/O2 | reference_eval | oracle_vm | memory_oracle | класс |
|---|---|---|---|---|---|
| `@mul_hi64(a, b)` (int) | 256/256 exact | 256 exact | 256 exact | 256 exact | spec-exact |
| `@umul_hi64(a, b)` (int) | 256/256 exact | 256 exact | 256 exact | 256 exact | spec-exact |
| `mul_hi64(a, b)` без `@` | E0012 unknown function | — | — | — | пробел вызова (каталог `@`) |
| `@overflow_add(a, b)` (int) | 256/256 exact | 121/121 exact | 121/121 exact | 121 exact | spec-exact (замер #285, сетка 11×11) |
| `@overflow_sub(a, b)` (int) | 256/256 exact | 121/121 exact | 121/121 exact | 121 exact | spec-exact (замер #285, сетка 11×11) |
| `@overflow_mul(a, b)` (int) | 256/256 exact | 121/121 exact | 121/121 exact | 121 exact | spec-exact (замер #285, сетка 11×11) |
| `@wrap_add`, `@wrap_mul` (int) | 256/256 exact | 121/121 exact | 121/121 exact | 121 exact | spec-exact (замер #285, сетка 11×11) |
| `u64` identity `a` | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact (скалярная BitInt-граница; struct-квитанции — struct-return gap) |
| `u64` `a + b`, `a * b` (wrap) | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact (wrap, тихий) |
| `u64` `a & b`, `a \| b`, `a ^ b`, `~a`, `a == b` | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact |
| `u64` `a < b` (сырой) | 110/256 расхождение | 110/256 расхождение | 110/256 расхождение | 110/256 расхождение | **расхождение: знаковое сравнение** (движки согласованы с native/memory) |
| `u64` `a >> 63` (сырой) | 80/256 расхождение | 80/256 расхождение | 80/256 расхождение | 80/256 расхождение | **расхождение: арифметический сдвиг** (движки согласованы с native/memory) |
| `u64` `(a >> 63) == 1` | 80/256 расхождение | 80/256 расхождение | 80/256 расхождение | 80/256 расхождение | следствие сдвига |
| `u64` `(a >> 63) & 1` | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact |
| `u64` флип знака + signed `<` | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact (используется как `u64_lt`) |
| `u64` перенос `a + b` (флип) | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact |
| `u64` заём `a < b` (флип) | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact |
| `u64` переполнение `a * b` (`@umul_hi64 != 0`) | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact |
| `u64` `a * b` через int (`@int_cast`) | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact |
| `@int_cast(u64, @umul_hi64(...))` | 256/256 exact | 256/256 exact | 256/256 exact | 256 exact | spec-exact |
| `u128`, `i128` (тип) | E0012 unsupported bit-width `128` | — | — | — | **нет типа** |
| `u64` деление `/`, `%` | не замерено | — | — | — | пробел: intrinsics только для int |

Причины оставшегося `Unsupported` (измерено): функции, возвращающие struct, в
`reference_eval`/`oracle_vm` не поддержаны (struct-return gap, `struct_new_return_field`,
PR #289), поэтому struct-квитанции `chk_*_u64`/`wide_*` на движках недоступны, хотя их
скалярные внутренности (u64 `+ - *`, флип-сравнение, `@umul_hi64`) теперь spec-exact на
границах (validate-only BitInt-check, срез Agent 4).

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
  256 кортежей); скалярные u64-кернелы — ref/vm/replay по сетке 256 пар против Rust-spec
  и memory-кросс-чек; struct-квитанции на движках — `Unsupported` (struct-return gap).

## Срез 3: деление u64 и signed wide-128 (PR #293)

### Замер (probe, удалён cleanup-коммитом)
Методика как в срезе 2: native O0/O2, reference_eval, oracle_vm, memory_oracle по сетке
16×16 (делители включают 0, 1, 2^63, MAX). Эталон — Rust-спецификация.

| форма | результат | класс |
|---|---|---|
| `u64` `a / b` (сырой) | E0101 «potential division by zero» (с guard `if b == 0` тоже) | отвергается фронтендом |
| `u64` `a % b` (сырой) | E0101 «potential modulo by zero» (с guard тоже) | отвергается фронтендом |
| `@div_trunc(a, b)` на u64 | native O0/O2: 169 exact, 87 расхождение (`(1, MAX)` → `MAX`, ожидалось `0`); memory_oracle то же; reference/oracle Unsupported | **расхождение: знаковое деление** |
| `@int_cast(u64, @div_trunc(int a, int b))` | как выше: 169 exact, 87 расхождение | **расхождение: знаковое** |
| `@mod_floor(a, b)` на u64 | native: 151 exact, 105 расхождение (знаковое) | **расхождение: знаковое** |
| `@mod_trunc` | E0012 «unknown compile-time intrinsic» (нет в каталоге) | пробел |
| `if b == 0 {0} else {guard-конверсия}` на u64 | E0901 «independent ranges» (refinement) | отвергается фронтендом |
| `int` `a + b`, `a * b` (сырые) | 256/256 exact во всех четырёх движках | spec-exact |
| `int` `if b == 0 {0} else {@div_trunc(a, b)}` | native **O0** 256 exact, движки exact; native **O2** — E0901 «read before definite initialization of `__if_effect`» | **находка: O2 не компилирует if-выражение с @div_trunc** |
| `u128`, `i128` | E0012 «unsupported bit-width 128» | нет типа |

Вывод замера: точного u64-деления в каталоге нет. Знаковые `@div_trunc`/`@mod_floor` на
u64 дают расхождение со spec (B0-класс), в core не используются.

### Что вошло (`selfhost/core/arith.gld`)
- `chk_div_u64(a, b)`, `chk_mod_u64(a, b)` → `ChkU64 {ok, value}`; `b == 0` → `ok = false`, `value = 0`.
  Реализованы **restoring division** на примитивах, измеренных exact в срезе 2 и здесь:
  u64 `+ - & |`, `==`, флип-сравнение `u64_lt`, `(x >> 63) & 1`. 64 шага, разбиты на 8 чанков
  по 8 (фронтенд: 64 struct-`let` в одной функции → E0901 «memory-place budget exceeded (127)»).
  Native O0/O2 exact по сетке (включая делители 0, 1, 2^63, MAX, MAX/MAX).
  memory_oracle для struct-возвратов замерен в срезе 4 (см. ниже).
- `wide_mul_i64(a, b)` → `WideI64 {hi: int, lo: u64}`: значение = `hi·2^64 + lo`, hi — знаковая
  старшая половина (`@mul_hi64`), lo — низкие 64 бита (wrapping int-умножение). Native exact.
- `wide_add_i128(ah, al, bh, bl)` → `ChkWideI {ok, hi: int, lo: u64}`. Перенос из lo —
  битовой формулой (`>> 63 & 1`), переполнение 128-бит — правило знаков
  (`sign(ah)==sign(bh) ∧ sign(res)≠sign(ah)`, `res = ah + bh + carry`). Native exact по 256 кортежам.
- Пины (`tests/r2_arith_u64_tests.rs`, тот же таргет): native O0/O2 против Rust-эталона;
  reference_eval и oracle_vm — `Unsupported` для новых struct-возвратов (причина та же, что в срезе 2).

## Срез 4: memory_oracle на struct- и u64-квитанциях (PR #298)

### Замер (probe `10dab40`, удалён cleanup-коммитом)
Каждое поле квитанции — отдельная `main` из `selfhost/core/arith.gld`; вызов через
`memory_oracle::execute` (поле `return_code`), сетка 16×16 (GRID из 16 граничных значений),
эталон — Rust-спецификация. Всего 20 программ (полей).

| поле | программы | memory_oracle |
|---|---|---|
| `chk_add_u64`, `chk_sub_u64`, `chk_mul_u64`: `ok`, `value` | 6 | 256/256 exact |
| `chk_div_u64`, `chk_mod_u64`: `ok`, `value` | 4 | 256/256 exact |
| `wide_mul_u64`: `hi`, `lo` | 2 | 256/256 exact |
| `wide_add_u128`: `ok`, `hi`, `lo` | 3 | 256/256 exact |
| `wide_mul_i64`: `hi`, `lo` | 2 | 256/256 exact |
| `wide_add_i128`: `ok`, `hi`, `lo` | 3 | 256/256 exact |

Итог: memory_oracle возвращает значения (не `Unsupported`) на всей u64/wide-поверхности
срезов 2–3 и совпадает со спецификацией. Ошибок и `Unsupported` не зафиксировано.

### Пины
- `tests/r2_arith_u64_tests.rs`, модуль `memory_pins`: для каждого из 20 полей
  `memory_oracle` обязан дать `ok=256, mismatch=0, unsupported=0, other=0`.
- reference_eval и oracle_vm для struct-возвратов и u64 — по-прежнему `Unsupported`
  (замер срезов 2–3, причина та же); пины не менялись.

### Что не входит
- Новых квитанций не добавлено; `src/` не менялся; партиция не менялась.
- Находка native O2 E0901 `__if_effect` для `if`-выражения с `@div_trunc` — остаётся в пробелах.

## Срез 5: покрытие native по тирам (PR #300)

`tests/r2_arith_u64_tests.rs`: сетка 16×16 receipts срезов 2–3 сравнивается с тем же Rust-эталоном на
**всех тирах native**: O0, O1, O2, O3 (`run_engines` → `check_native` по каждому тиру). Ожидания не менялись.
Покрытие сетки: `c_n` — `chk_add/sub/mul_u64`, `wide_mul_u64`, `wide_add_u128`; `d_n` — `chk_div/mod_u64`,
`wide_mul_i64`, `wide_add_i128` (знаковые, включая ok-рецепт). Все 256 кортежей утверждаются assert'ом.

| поверхность | O0 | O1 | O2 | O3 |
|---|---|---|---|---|
| `c_n`: chk add/sub/mul u64, wide_mul_u64, wide_add_u128 | exact (256 кортежей) | exact | exact | exact |
| `d_n`: chk div/mod u64, wide_mul_i64, wide_add_i128 | exact (256 кортежей) | exact | exact | exact |

Расхождений на O1/O3 не обнаружено, пинов тиров не добавлено. Измерение — CI `8c1ff8b` (22/22 pass).
Пробелы не изменились; новых находок тиров нет.

## Срез 6: деление 128/64 (PR #305)

### Квитанции (`selfhost/core/arith.gld`)
- `chk_div128_u64(hi: u64, lo: u64, d: u64) -> ChkDiv128U {ok, qhi, qlo, r}`: беззнаковое (hi:lo)/d.
  `ok = (d != 0)`; при d = 0 все поля 0.
- `chk_div128_i64(hi: int, lo: u64, d: int) -> ChkDiv128I {ok, qhi: int, qlo, r: int}`: trunc-семантика
  (`@div_trunc`-форма): частное по модулям, знак частного = sign(a) xor sign(d), знак остатка = sign(a).
  `ok = false` при d = 0 и при (-2^127)/(-1) (единственный overflow); все поля 0.
  Модуль делителя i64::MIN считается в u64 без переполнения (`cneg` на u64-битах).
- Алгоритм: длинное деление по словам. `q_hi, r1 = div(hi, d)`; `q_lo, r = div(r1:lo, d)` —
  обе стадии — восьмичанковое restoring-деление среза 3 (`div_u64_core`; вторая —
  `div_u64_from` с стартовым остатком `r1 < d`). Строка `div_u64_core` не изменена.
- Отброшенная форма: 128-битное состояние (5 полей, шаги по 8 и 4 в листьях) — см. «Находки тиров».

### Покрытие сетки (`tests/r2_arith_u64_tests.rs`, модуль `div128`)
- Кортежи: 8×8 пар (hi, lo) из GRID (чётные индексы), делитель `GRID[(i+5j)%16]`, плюс 27 edge-кортежей
  (делитель 0, 1, MAX = -1 signed, MIN, hi-only, -2^127/-1, -2^127/MIN, наибольшее положительное делимое).
  Всего 91 кортеж; каждый даёт 8 полей (4 unsigned + 4 signed). Эталон — Rust `u128`/`i128`.
- Native по тирам (отдельный `#[test]` на тир, ожидания не менялись):

| тест | O0 | O1 | O2 | O3 |
|---|---|---|---|---|
| native div128 (8 полей × 91 кортеж) | pass, 29 с | pass, 140 с | pass, 165 с | pass, 218 с |

  Время — диагностический прогон на `5703a76` (форма двух слов, тот же код, что финальный; без параллели CI). Финальный прогон — CI `cargo-tests`.
- memory_oracle (по полю: u_ok, u_qhi, u_qlo, u_r, i_ok, i_qhi, i_qlo, i_r): exact 91/91 по каждому полю;
  unsigned 16 с, signed 13 с (тесты `r2_div128_memory_oracle_{unsigned,signed}_matches_spec`).

### Пины движков (engine gap, struct-return)
Измерено (диагностика, одна программа на функцию):

| функция | reference_eval | oracle_vm |
|---|---|---|
| `pin_u_ok` (bool из `chk_div128_u64(...).ok`) | Unsupported | Unsupported |
| `pin_u_r` (u64 из `.r`) | Unsupported | Unsupported |
| `pin_i_r` (int из `chk_div128_i64(...).r`) | Unsupported | Unsupported |

Причина та же, что в срезе 2 (struct-возвраты квитанций). Пины не снимались; поддержка — A4.
Первый замер ошибочно дал `MissingFunction` (непроизвольно недостижимая из `main` функция) — исправлено
отдельной программой на функцию.

### Находки тиров (фактические)
- 128-битное состояние, лист 8 шагов: native O2/O3 → E0901 «memory contract in `div128_s8`: replay state
  memory budget exceeded» (O0/O1 проходят).
- 128-битное состояние, лист 4 шага, среднее 4 вызова: native O2/O3 → E0901 «resource lifetime in
  `div128_s16`: borrow solver work limit» (O0/O1 проходят).
- Форма «два 64-битных слова» (div_u64_core + div_u64_from): native O0–O3 проходят, memory_oracle exact.
- Native O1 на сетке 286 кортежей: 642 с; на 91 кортеже: 140 с — сетка уменьшена ради времени CI.

## Пробелы (обновлено после среза 6)

- **Деление 128/128:** не реализовано (не входит в срез; запрошено только 128/64). Остаток зарегистрирован.
- **Деление u64:** точного intrinsic нет; сырые `/`, `%` отвергаются (E0101); `@div_trunc`/`@mod_floor`
  знаковые; `@mod_trunc` отсутствует. Квитанции собраны из примитивов (см. срезы 3 и 6).
- **i128/u128:** типов нет (E0012). Signed wide представлен парой `(hi: int, lo: u64)`.
- **Native O2:** E0901 `__if_effect` для `if`-выражения с `@div_trunc` (находка, не исправлена; src вне среза).
- **Native O2/O3, 128-битное состояние деления:** E0901 (см. «Находки тиров» среза 6); форма отброшена.
- **Фронтенд:** одна функция с 64 struct-`let` → E0901 memory-place budget (127). Обход — чанки.
- **memory_oracle** на struct-возвратах: срез 4 (exact по всем полям), срез 6 (128/64, exact).
- **Расхождения B0 (не исправляются в R2):** сырые знаковые `<`, `>>`, `@div_trunc`/`@mod_floor` на u64.
- **Пины Unsupported:** reference_eval и oracle_vm для u64, int и struct-возвратов (включая срез 6) —
  поддержка в движках (design/probe у A4) ещё в работе; до её появления пины остаются.

## Не входит в срез (остаётся R2)

- Деление `128/128`: не реализовано (см. «Пробелы»).
- Деление `u64` через движки: пробел (см. «Пробелы»).
- `i128`/`u128` как типы: нет в языке.
- Снятие пинов `Unsupported` в `reference_eval`/`oracle_vm` — design/probe поддержки u64/struct в движках у A4, в работе.
- Квитанции `@overflow_*` на u64 через движки — зона A4.
