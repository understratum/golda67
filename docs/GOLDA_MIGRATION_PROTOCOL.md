# R0: контракт migration receipts и IR interchange

Дата: 2026-11-28. Версия контракта: 1.

Это контракт для R1–R10, **не заявление о готовом универсальном IR codec**.
Текущий B0 возвращает Rust `CompiledProgram`; `Debug`/`inspect` не являются
стабильным машинным interchange. `ScalarCapsule` — process-local snapshots,
а не сериализованный переносимый proof. Реализация codec и malformed-input
loader относится к R3; до неё raw-IR cases исполняются существующими Rust tests.

## 1. Исполняемый R0 receipt

Producer: `selfhost/tools/r0_baseline.py`. Независимый структурный/freshness
checker: `selfhost/tools/r0_verify.py`. Оба временные Python B0 tools,
с Golda destinations в rewrite manifest; конечная система не зависит от них.

- Полный JSON: `schema = golda.r0.receipt.v1`; raw stdout/stderr и argv каждого
  subprocess, expected/actual exit, monotonic wall duration, дополнительные checks.
- Compact JSON: `schema = golda.r0.summary.v1`; те же observations без raw streams,
  SHA-256 streams и полного raw receipt, source/binary hashes, benchmark summary.
- `full_build_tests=false` — только discovery; нельзя принять как полный baseline.
- `stable_sources=false`, timeout (`exit=null`), отсутствующий child или failed
  assertion не являются success. Expected negative compile/exit записываются явно.
- Все источники измеряются до и после запуска. Сравнение с текущим checkout
  проверяет checker. Изменение инструмента или fixture требует нового receipt.
- `passed=true` означает воспроизведённые **наблюдения**, включая документированные
  blockers. Это не означает отсутствия language/runtime limitations.
- Paths/elapsed/stdout временных каталогов могут отличаться. Бинарные hashes,
  источники, код диагностики и outcome не заменяются совпадением названия теста.

Raw logs и бинарники находятся в ignored `tmp_bench/`/`target/`.
Versioned compact receipt: `docs/GOLDA_R0_BASELINE.json`.

## 2. Вход migration case: `golda.migration.case.v1`

Обязательные поля:

| Поле | Контракт |
|---|---|
| `id` | Уникальный UTF-8 identifier, не адрес и не cache key по имени функции |
| `kind` | `source` или `raw_sir`; другие значения reject |
| `target`, `cpu_profile`, `tier` | Явные значения; default не наследуется от host |
| `source_files` | Для source: упорядоченный список `{path, utf8, sha256}`; entry path отдельно |
| `program` | Для raw_sir: tagged tree ниже; никаких host pointers |
| `entry`, `arguments` | Функция и явно типизированные значения |
| `limits` | Fuel, max nodes/bytes/depth, wall timeout; отсутствие не значит unlimited |
| `expectation` | Compile accept/reject + code; native return/stdout/artifacts или oracle outcome |

Файлы с одинаковым path, отсутствующий entry, неверный hash/UTF-8, неизвестная
schema/tag и превышенный размер отклоняются до исполнения. Пути импортов
разрешаются относительно case root, а не произвольного cwd. Это sandbox
migration harness, не разрешение менять существующий CLI silently.

## 3. `golda.sir.v1`: детерминированное представление

`selfhost/r0/interfaces.json:ir_declarations` фиксирует **19 текущих исходных
объявлений** B0, включая `Type`, expressions/statements/CFG, functions, program,
nominal definitions и report. Snapshot исходного текста не считается wire encoder.
В R3 каждому variant/field соответствует запись следующего вида:

- struct: `{ "kind": "SirFunc", "fields": { ...все поля... } }`;
- enum: `{ "kind": "SirExpr", "tag": "Int", "fields": [ ...payload... ] }`;
- unit enum: тот же вид, `fields: []`;
- tuple variant сохраняет порядок payload; named variant — имена полей;
- sequence сохраняет порядок; map имеет лексикографически сортированные ключи;
- signed/unsigned integers представлены десятичными **строками** без потери
  точности JSON-number, с явным semantic type/width там, где он есть в SIR;
- float: исходные IEEE bits в fixed-width hex, не decimal/NaN JSON numbers;
- optional: явный tagged `None`/`Some`, не неоднозначный ноль;
- bytes: hex с длиной; UTF-8 strings не конвертируются в host pointers;
- ссылки на locals/functions/blocks/types/strings — typed integer IDs в таблицах;
- nominal names, array extents, ownership/view lanes, CFG successors, result types,
  ABI, regions/effects и все прочие semantic fields не выбрасываются ради сравнения.

Canonical bytes: UTF-8 JSON, sorted object keys, compact separators, no BOM,
no duplicate keys, one trailing newline. Hash включает schema version, target,
CPU profile, tier и весь program. Program order и semantic IDs не сортируются
произвольно. Presentation-only timing/report fields хранятся отдельно от
semantic digest; их исключение перечисляется явно, не blacklist «лишних полей».

Import **не восстанавливает `VerifiedProgram` из флага/hash**. Decoder проверяет
структуру и лимиты; verifiers независимо проверяют типы, init/lifetimes,
layout/ABI, revision dependencies и target gate перед emission. Unknown field/tag
не игнорируется. IR/schema changes требуют version bump либо explicit adapter.

### Raw malformed-IR corpus

Порт каждого существующего verifier test сохраняет намеренно испорченный IR,
не прогоняя его через frontend, который мог бы исправить corruption. Минимальные
семейства: неизвестный local/callee/label; неправильный intrinsic arity/type;
несовместимый ABI/SRET и nominal type; uninitialized/moved/free'd place;
невалидный extent/offset/alignment; dangling view/owner generation;
неполная CFG/неверный successor; stale revision/target seal; числовой overflow;
превышение decoder/solver budgets. `tests/*contract*`, `p4_verify_tests`,
`revision_tests`, `storage_contract_tests` и прочие suites остаются источником
конкретных cases, а не заменяются этим кратким списком.

## 4. Differential outcome: `golda.migration.outcome.v1`

Записываются отдельно parse/type/verify/optimize/emit/run/oracle phases, structured
diagnostic code + byte spans и raw rendering. Native result включает exit/signal,
stdout/stderr bytes, artifact hashes и target execution environment.

Oracle outcome — одно из `Value`, `Trap`, `Unsupported`, `FuelExhausted`,
`ResourceLimit`, `OracleDisagreement`. Согласие двух errors, unsupported targets,
timeouts и нулевое число проверок **никогда не переводятся в `Agree`**.
`AgreeOnCase` требует успешных сопоставимых значений независимых engines;
это не доказательство всех входов и не сертификат memory safety.

Бинарная identity проверяется отдельно от семантического совпадения: optimizer
может менять bytes при сохранении результата. G1/G2/G3 reproducibility gate
имеет собственные требования и не подменяет независимый oracle.
