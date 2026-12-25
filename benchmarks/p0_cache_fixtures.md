# P0 — adversarial fixtures для инвалидации incremental function cache

Инвентаризация только; `src/` не изменялся.

## Источник и критерий покрытия

- `src/tiers.rs`: `CACHE_SCHEMA = 2`; `fnv1a_hash_func` hashes `CACHE_SCHEMA`, `SirFunc`, `structs`, `tier` и `CpuFeatures`; `FunctionCache::lookup` additionally requires exact `tier`, `cpu`, `structs` and `input`.
- `FunctionCache::insert` refuses an entry when `entries >= 2048`.
- **Покрыто** means that an existing test directly exercises the listed mutation (or the forced-collision equivalent) and asserts a cache miss, a changed hash, or no substitution. Merely mentioning a field or testing an optimizer pass is not enough.
- **НЕ покрыто** means that no such direct test exists; the last column gives one missing test case.
- For `tier`, O2 and O3 are covered only by the explicit O2/O3 cache-key pair. O0 and O1 have no direct cache-key invalidation fixture. This is not a claim that all pairwise tier transitions are tested.

## Таблица измерений ключа кеша

| ID | Категория | Adversarial fixture / измерение | Статус | Существующий тест (дословно) или недостающий тест-кейс |
|---|---|---|---|---|
| schema-01 | CACHE_SCHEMA | Изменить `CACHE_SCHEMA` (сейчас `2`); ключ должен измениться и entry должен miss | НЕ покрыто | Добавить тест, проверяющий, что изменение `CACHE_SCHEMA` меняет ключ и вызывает cache miss. |
| tier-00 | tier | `O0` как cache-key относительно O2; ключ/lookup должны различаться | НЕ покрыто | Добавить тест, вставляющий entry при O2 и проверяющий miss и различие ключей при lookup с O0. |
| tier-01 | tier | `O1` как cache-key относительно O2; ключ/lookup должны различаться | НЕ покрыто | Добавить тест, вставляющий entry при O2 и проверяющий miss и различие ключей при lookup с O1. |
| tier-02 | tier | `O2` как cache-key; exact O2 lookup и сторона O2/O3 пары | Покрыто | `collisions_never_substitute_another_input` |
| tier-03 | tier | `O3` lookup при entry, вставленном с O2; lookup должен miss | Покрыто | `collisions_never_substitute_another_input` |
| cpu-bool-01 | CPU bool | Переключить `is_native`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-02 | CPU bool | Переключить `sse4_2`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-03 | CPU bool | Переключить `popcnt`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-04 | CPU bool | Переключить `lzcnt`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-05 | CPU bool | Переключить `bmi1`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-06 | CPU bool | Переключить `bmi2`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-07 | CPU bool | Переключить `avx2`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-08 | CPU bool | Переключить `fma`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-09 | CPU bool | Переключить `avx512f`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-10 | CPU bool | Переключить `avx512vl`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-11 | CPU bool | Переключить `avx512dq`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-12 | CPU bool | Переключить `avx512bw`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-13 | CPU bool | Переключить `avx512_vpopcntdq`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-14 | CPU bool | Переключить `movbe`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-15 | CPU bool | Переключить `adx`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-bool-16 | CPU bool | Переключить `erms`; hash должен измениться и lookup miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| cpu-str-01 | CPU string | Изменить `profile_name`; hash должен измениться и lookup miss | НЕ покрыто | Добавить тест, меняющий `profile_name` и проверяющий новый ключ и cache miss. |
| cpu-str-02 | CPU string | Изменить `model_name`; hash должен измениться и lookup miss | НЕ покрыто | Добавить тест, меняющий `model_name` и проверяющий новый ключ и cache miss. |
| cpu-str-03 | CPU string | Изменить `vendor`; hash должен измениться и lookup miss | НЕ покрыто | Добавить тест, меняющий `vendor` и проверяющий новый ключ и cache miss. |
| structs-01 | structs | Добавить второй `StructDef` в `structs`; ключ/lookup должны различаться | НЕ покрыто | Добавить тест с двумя `StructDef`, проверяющий новый ключ и cache miss после добавления. |
| structs-02 | structs | Удалить единственный `StructDef` (`structs = []`); lookup должен miss | Покрыто | `layouts_and_cpu_bits_are_exact_dependencies` |
| structs-03 | structs | Переставить два `StructDef` в `structs`; ключ/lookup должны различаться | НЕ покрыто | Добавить тест, переставляющий два `StructDef` и проверяющий новый ключ и cache miss. |
| structs-04 | structs | Переименовать `fields[i].0`; ключ/lookup должны различаться | НЕ покрыто | Добавить тест, переименовывающий поле `StructDef` и проверяющий новый ключ и cache miss. |
| structs-05 | structs | Сменить тип `fields[i].1`; ключ/lookup должны различаться | НЕ покрыто | Добавить тест, меняющий тип поля `StructDef` и проверяющий новый ключ и cache miss. |
| structs-06 | structs | Изменить `StructDef.span`; ключ/lookup должны различаться | НЕ покрыто | Добавить тест, меняющий `StructDef.span` и проверяющий новый ключ и cache miss. |
| sirfunc-01 | input SirFunc | Изменить `SirFunc.name`; при forced hash=7 lookup старого entry должен miss | Покрыто | `collisions_never_substitute_another_input` |
| sirfunc-02 | input SirFunc | Изменить `SirFunc.params` (name/type/slot index); ключ/lookup должны различаться | НЕ покрыто | Добавить тест, меняющий параметр функции и проверяющий новый ключ и cache miss. |
| sirfunc-03 | input SirFunc | Изменить `SirFunc.locals`; ключ/lookup должны различаться | НЕ покрыто | Добавить тест, меняющий локальную переменную функции и проверяющий новый ключ и cache miss. |
| sirfunc-04 | input SirFunc | Изменить `SirFunc.body` (Return 7 → Return 19); entry не должны подменяться | Покрыто | `collisions_never_substitute_another_input` |
| sirfunc-05 | input SirFunc | Изменить `SirFunc.span`; ключ/lookup должны различаться | НЕ покрыто | Добавить тест, меняющий `SirFunc.span` и проверяющий новый ключ и cache miss. |
| collision-01 | forced collision | Два entry с одинаковым `hash=7`; каждый lookup должен вернуть свой input, а изменённый input — miss | Покрыто | `collisions_never_substitute_another_input` |
| cap-01 | cap | Заполнить cache до `2048`; 2049-е entry должно быть отброшено без потери старых entries | НЕ покрыто | Добавить тест, вставляющий 2049 entries в локальный `FunctionCache` и проверяющий ограничение `2048`. |

**Уточнение по structs:** `layouts_and_cpu_bits_are_exact_dependencies` также проверяет добавление *поля* через `fields.push`; это не засчитано как добавление нового `StructDef` в строке `structs-01`. Порядок `fields` отдельным тестом также не проверяется.

## Счётчики по категориям

| Категория | Покрыто | НЕ покрыто | Всего |
|---|---:|---:|---:|
| CACHE_SCHEMA | 0 | 1 | 1 |
| tier (O0..O3) | 2 | 2 | 4 |
| CPU bool (16 полей) | 16 | 0 | 16 |
| CPU string (3 поля) | 0 | 3 | 3 |
| structs | 1 | 5 | 6 |
| input SirFunc | 2 | 3 | 5 |
| forced collision | 1 | 0 | 1 |
| cap | 0 | 1 | 1 |
| **Итого** | **22** | **15** | **37** |

## Проверка существования и запуска тестов

Имена найдены grep по `src/` и `tests/`; не выдуманы:

- `src/tiers.rs:502` — `collisions_never_substitute_another_input`
- `src/tiers.rs:515` — `layouts_and_cpu_bits_are_exact_dependencies`
- `tests/compiler_tests.rs:1513` — `test_v03_swisstable_eytzinger_and_opt_tiers_o0_to_o3_parity`

Выполнено с установленным Cargo 1.100.1:

- `cargo test --lib cache_regressions -- --nocapture` — **4 passed, 0 failed**. В том числе оба ключевых cache-теста; также прошли `separate_scoped_optimizer_fence_rejects_before_any_mutation` и `scoped_functions_bypass_cache_and_function_optimization_at_every_tier`, но они проверяют fence/bypass и не засчитаны как invalidation-покрытие.
- `cargo test --test compiler_tests test_v03_swisstable_eytzinger_and_opt_tiers_o0_to_o3_parity -- --exact --nocapture` — **1 passed, 0 failed**. Это проверка repeat cache hit при O3, а не adversarial invalidation fixture, поэтому она не увеличивает счётчики покрытия.
