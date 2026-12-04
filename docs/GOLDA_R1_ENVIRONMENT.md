# R1 — inherited environment: immutable bytes и Golda lookup

Дата: 2026-11-28. Статус: **increment реализован; R1 IN_PROGRESS**.
Продолжение [directories / byte paths](GOLDA_R1_DIRECTORY.md).
Это не Windows environment layer, setenv или настройка environment дочернего
процесса. `host_run` **по-прежнему запускает child с пустой средой**.

## Контракты

| API | Signature | Результат |
|---|---|---|
| `host_env_count` / `std.process.host_env_count` | `() -> int` | Число raw entries в inherited Linux envp |
| `host_env_at` / `std.process.host_env_at` | `(index: int) -> str` | Readonly process-lifetime bytes соответствующей entry; negative/OOB index → empty str |
| `host_env_lookup` — Golda library | `(key: str) -> Result[Option[str], int]` | `Ok(None)` missing; `Ok(Some(""))` present empty; `Err(-22)` invalid key |

Первые два — Linux x86-64 native primitives. Они читают **исходный Linux entry
stack**, не libc `environ/getenv`, Rust/Python wrapper или compiler-host
configuration. Исходный RSP сохраняется до alignment в отдельном BSS slot,
включая binaries, использующие **только environment**, без argv intrinsics.

Raw envp vector вычисляется после `argc`, `argv[]` и завершающего NULL.
EnvAt проходит vector до NULL: huge index не становится unchecked pointer
index. Длина entry сканируется до NUL внутри kernel-provided string.
Native helpers сохраняют Golda live/scratch registers и возвращают обычный
string `(pointer,length)` ABI. Дополнительных allocations/копий значений нет.

## Явная policy

- Environment доступна как **byte snapshot inherited при exec**. В языке нет
  API, изменяющего эти entries; возвращённые views readonly, process-lifetime.
  Это не copied owned buffer и не гарантия против внешнего debugger/process.
- Raw count учитывает в том числе пустые или malformed entries без `=`.
  Для EnvAt валидная пустая entry и OOB дают одинаковый empty str: различать
  наличие index нужно через count. Lookup отсутствие значения с пустым не путает.
- Lookup case-sensitive, без Unicode normalization, decoding, whitespace trim,
  expansion, PATH search, shell substitution или неявных defaults.
- Ключ обязан быть непустым и не содержать NUL или `=`. Value может быть пустым,
  содержать `=`, spaces/newline, UTF-8 или invalid UTF-8 bytes. OS environment
  strings не предоставляют способа передать NUL внутри value.
- Duplicate keys: **первая matching entry в raw envp order выигрывает**.
  Malformed entry без `=` и entry с пустым именем не дают valid lookup match.
- Нет setenv/unsetenv, configurable child env, implicit inheritance в host_run
  или обещания безопасно использовать переменную как trusted path/permissions.
  Чтение окружения может раскрывать секреты: probe печатает только явно
  запрошенный key; библиотека сама ничего не логирует.
- Windows x86-64, AArch64 и RISC-V получают **E0902** для обоих intrinsics.
  Case/encoding semantics Windows не подменяются Linux implementation.

## Логика на Golda

`runtime/host/linux_environment.gld` реализует key validation, iteration,
byte-exact comparison, duplicate policy и construction `Result[Option[str],int]`.
Возвращённое value — checked str slice **kernel-provided env entry**, а не view
на локальный scratch key или временный array. Вложенные Result/Option и str
проходят обычный typed ABI и interprocedural lifetime pipeline.

`runtime/host/environment_probe.gld` — multi-file native Golda consumer:

```sh
golda build -O2 runtime/host/environment_probe.gld -o /tmp/golda-environment
/tmp/golda-environment NAME
golda test -O2 runtime/host/linux_environment.gld
cargo test --test environment_runtime_tests
```

Protocol stdout: `present:` + exact value bytes, `missing`, либо `error:-22`.
Usage error → code 64, invalid key → code 1; missing и present empty дают code 0,
но разные tags. Это diagnostic probe, не serializer всех inherited secrets.

## Verifier / backend / oracle

Добавлены source/lowered signatures и arity, resolver names, explicit runtime
support/target gate, frontend str typing, readonly global descriptor и
interprocedural memory result, numeric/global region classification и lowering.

Для EnvAt используется global immutable byte descriptor, как для argv. Ни
physical fat register class, ни repack не разрешают выдать его за mutable u8
storage. Source и malformed SIR negatives проверяют этот boundary. Global view
можно вернуть через helper/Result/Option без ложного local-loan escape.

Memory-effect summary — readonly, но intrinsics **не CTFE-pure**. Environment
цели не читается во время сборки и не константно встраивается в binary. `const
N=host_env_count()` отклонён с E0402. Все mandatory pre/post verifiers остаются
включены. Offline tree/VM/memory OS oracles возвращают **Unsupported**, а не
выдуманную пустую environment или successful no-op.

## Проверки

`tests/environment_runtime_tests.rs`: 8 новых tests, включающих O0–O3 matrices:

1. Signatures/arity/types/resolver, impurity, E0402 и 2 APIs × 3 unsupported
   targets × 4 tiers → E0902.
2. Malformed SIR arity/return type, readonly string → mutable repack rejection
   и target seal. Нельзя изменить inherited env bytes через fabricated view.
3. Все три offline OS oracles явно Unsupported.
4. Empty env, raw count/entries, negative/OOB/huge indices, varying argc;
   environment-only binary (без HostArgAt) в normal/diagnostic emission.
5. Missing vs empty, binary/UTF-8 key/value, case/prefix distinction, `=`/spaces/
   newline, **70 000-byte value**, invalid keys и probe usage.
6. Независимый tiny ELF execve launcher подаёт **raw envp**: duplicate keys,
   entry без `=`, empty entry, empty key, value с `=`. Count включает все 8 entries,
   lookup выбирает первый duplicate. Через `Command.env` такую raw matrix не
   выразить; launcher используется только temporary B0 test harness, не runtime.
7. Process-lifetime views через helper return и вложенные Option/Result,
   local key slice, live integer/string register pressure; normal/diagnostic
   emission на всех tiers, snapshot не заменяется результатом следующего lookup.
8. Parent читает controlled inherited variable; Golda child после host_run видит
   env count 0. Parent snapshot после wait не меняется и не инвалидируется.

Два встроенных Golda test blocks проверяют invalid keys и index bounds на каждом
tier. Полный regression завершён, включая проверку freshness и receipts:

| Проверка | Измеренный результат |
|---|---|
| Cargo debug | **608 passed**, 0 failed, 0 ignored |
| Cargo release | **608 passed**, 0 failed, 0 ignored |
| Новая environment suite | **8/8**, входит в оба профиля выше |
| Встроенные Golda runtime tests | **52 успешных выполнения**: 13 tests × O0–O3 |
| Full baseline | **287 records, 0 unexpected** |
| Freshness | **190 source hashes**, stable_sources=true; все сверены с текущими bytes |
| Tooling | **11** receipt harness tests + 3 benchmark harness tests прошли |

Проверены raw SHA256 компактного receipt и соответствие source/compiler hashes
отдельного Golda receipt полному запуску. Inventory: 68 Rust compiler files /
68 902 physical lines; 31 Rust test files / 9 853 lines. Это текущий размер B0,
не доказательство экономии или ускорения rewrite.

Полный receipt: [GOLDA_R1_ENVIRONMENT_RECEIPT.json](GOLDA_R1_ENVIRONMENT_RECEIPT.json).
Raw receipt/logs: ignored `tmp_bench/r1_environment/`; дополнительный execution
receipt: `tmp_bench/r1_environment/golda_tests.json`. Предыдущие 600/profile —
исторический результат directory increment, не freshness новых sources.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_environment \
  --summary docs/GOLDA_R1_ENVIRONMENT_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_environment/receipt.json
```

## Migration / что осталось

Golda lookup/probe сохраняются в G. B0 entry-stack encodings → Golda native
runtime/backend (R1–R7); signature/typing/descriptor/effect rules → Golda schemas
и verifiers; новая Rust suite и raw execve fixture builder → Golda test driver
и independent OS-boundary fixtures. **124 retirement rows, 12 R1 Golda assets** —
coverage ledger, не процент завершения rewrite.

Frozen R0 files/receipts и current capability expectations не переписаны.
Старые rejected candidate spellings в R0 не являются доказательством отсутствия
новых host APIs; их positive coverage находится в fresh suites/Golda receipts.

**R1 ещё открыт:** Windows host/allocator/filesystem/process/environment parity,
recoverable allocation/byte collections, оставшиеся path/metadata/host операции,
deterministic module/declaration model и самостоятельный native project driver.
Custom child env, environment mutation, timeout/cancel/process groups и linear
fd/process handles пока не добавлены. Выявленные frontend/P4 residuals остаются
в R4/R6, не объявлены исправленными environment increment. Ускорение rewrite не
обещается.

Следующий [file metadata increment](GOLDA_R1_METADATA.md) добавляет Linux lstat
и typed decoder; приведённые выше counts/receipt — исторический environment run.
