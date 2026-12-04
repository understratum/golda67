# R1 — checked bulk byte I/O

> Windows follow-up: [checked Unicode file I/O](GOLDA_R1_WINDOWS_FILE.md).
> Ниже сохранён Linux/historical increment contract; Windows имеет отдельные
> descriptor/path/error rules и пока не прошёл actual native acceptance.

Дата: 2026-11-28. Статус: **increment реализован; R1 IN_PROGRESS**.
Продолжение [первого host increment](GOLDA_R1_HOST_RUNTIME.md), а не завершённый
Golda compiler driver или отказ от временного Rust B0 уже сегодня.

> Следующий increment: [Linux OwnedBuf / Golda resize](GOLDA_R1_ALLOCATOR.md).
> Числа и hashes ниже — исторический результат bulk increment. Для нового
> полного запуска нужен current R1 capability manifest: прежнее ожидаемое
> allocator_reuse=103 из R0 больше не соответствует Linux runtime.

## Контракты

| Intrinsic | Signature | Результат |
|---|---|---|
| `host_read` | `(fd: int, data: &mut [u8], offset: int, count: int) -> int` | ≥0: прочитано bytes, 0: EOF либо empty request; <0: Linux −errno |
| `host_write` | `(fd: int, data: &[u8], offset: int, count: int) -> int` | ≥0: записано bytes, возможно меньше count; <0: Linux −errno |

Доступны в prelude и как `std.fs.host_read/host_write`. Mutable u8 slice можно
передать и в write. **Не** принимаются strings, bool/i8/u16/word slices,
OwnedBuf, erased FatPtr и подмена encoding одним лишь скалярным GPR ABI.

- `fd` проверяется как unsigned ≤ INT_MAX до Linux int truncation; иначе −9.
- Требуется `0 ≤ offset ≤ len(data)` и `0 ≤ count ≤ len(data) − offset`.
  Нарушение → −22, без clamping и без overflow-prone `offset + count`.
- Для валидного по диапазону fd empty request возвращает 0 без syscall. Это
  проверка диапазона fd, **не** утверждение, что такой fd открыт в ОС.
- Один syscall может быть коротким. `EINTR` повторяется; `EAGAIN` и прочие errno
  возвращаются вызывающему коду. Нет busy-wait по EAGAIN, нет обещания atomic I/O.
- Native Linux x86-64 lowering напрямую вызывает `read`/`write`; runtime не
  использует Rust/C/Python wrappers. Golda callee-live и expression scratch
  registers сохраняются, operands staged слева направо, slice передаёт ptr+len.
- Windows x86-64, AArch64 и RISC-V: E0902, без fake successful implementations.
- Intrinsics impure/runtime-only, offline tree/VM/byte-memory oracles возвращают
  **Unsupported**. Их отказ не считается независимым подтверждением результата.

## Memory safety и оптимизация

Обе операции требуют **полностью инициализированный переданный view до вызова**,
даже read и даже запрос нулевой длины. Это намеренно более строгий контракт,
чем возможная будущая result-dependent initialization. Можно передать меньший
checked subslice; он проверяется по абсолютным byte offsets исходного объекта.

Read не добавляет definite initialized bytes: при EOF/error/short read весь
оставшийся хвост сохраняет прежние initialization facts, а не становится
фиктивно валидным. Extent, stride и writable flag сами по себе не initialization
certificate. Nominal u8 type проверяется отдельно от descriptor encoding;
обязательны live generation, checked descriptor, readonly/frozen-alias checks.

Изменения проведены через source signatures, logical и physical SIR typing,
descriptors, lifetime/byte masks, interprocedural memory replay, transitive effect
summaries, regions, backend target gate и lowering. Чистый numeric syscall result
не получает pointer provenance входного slice. Старый bounded parameter-plan
extractor не выдаёт сертификат для неизвестной ему формы: применяется проверяемый
memory replay либо conservative fallback, не пустой «успешный контракт».

SSA memory GVN/LICM инвалидирует потенциально aliased local storage при HostRead.
Static-memory driving/Futamura пока не моделируют частичную внешнюю запись:
соответствующие functions/call chains остаются неспециализированными в этих
passes. Если directory неполон, неизвестный callee консервативно may-write.
Остальные passes и **все mandatory pre/post verifiers остаются включены**.
Это ограничение оптимизации, а не отмена safety checks; ускорение не обещается.

## Логика на Golda

`runtime/host/linux_bulk_io.gld`:

- `host_read_some` / `host_write_some` → `Result[int, int]`;
- `host_write_all` проверяет диапазон и повторяет **короткие успешные** writes;
  нулевой progress при ненулевом остатке → −5, errno сохраняется;
- два встроенных test blocks для invalid bounds, fd и zero-length policy.

`host_write_all` при ошибке возвращает Err даже после записанного префикса.
Это **не транзакция**: по одному Err нельзя определить длину префикса или
безопасно повторить всю запись. Для resumable/nonblocking state machine нужны
`host_write_some` и учёт progress вызывающим кодом; новый API этого не скрывает.

`runtime/host/bulk_copy_probe.gld` — multi-file Golda binary copy с буфером
8192 bytes на stack, проверкой read/write/close errors и размером в stdout.
Input/output пути идут из argv. Empty input обрабатывается, старый output
truncates. Это bounded-memory streaming больших файлов, **не** growable buffer
и не allocator reuse. Старый byte-copy probe сохранён как отдельный regression.

```sh
golda build -O2 runtime/host/bulk_copy_probe.gld -o /tmp/golda-bulk-copy
/tmp/golda-bulk-copy 'вход с пробелами.bin' 'выход с пробелами.bin'
golda test -O2 runtime/host/linux_bulk_io.gld
cargo test --test host_bulk_tests
```

## Проверки

`tests/host_bulk_tests.rs`: 8 новых tests, включающих native O0–O3 matrices:

1. Exact u8 encoding/mutability/arity, resolver names, impurity/CTFE и 2 APIs ×
   3 unsupported targets × 4 tiers.
2. Malformed raw SIR не обходит initialization и mutable byte type requirements.
3. Initialized byte внутри qword не разрешает соседние bytes или frame padding;
   меньший initialized checked subslice разрешён, неполный view отклонён.
4. Все три offline oracles явно Unsupported.
5. Точное копирование **2 097 155 bytes** со всеми 256 byte values, короткого и
   пустого файлов; UTF-8/space paths, truncation, missing input и usage errors.
6. Реальный short read из socket: nonzero destination offset, сохранение
   sentinel bytes до/после, EOF, invalid ranges, wide fd; interprocedural helper
   и pre-read array constants; normal/diagnostic emission на каждом tier.
7. Реальный nonblocking socket: короткая запись префикса, затем EAGAIN; Golda
   write_all возвращает errno, не зависает и не дублирует префикс.
8. Выборочный binary output с 0/255, /dev/full → ENOSPC, invalid bounds,
   register pressure и live parameters через syscall helper.

Свежий полный запуск завершён успешно:

| Gate | Результат |
|---|---|
| Debug suite | **579 passed**, 0 failed, 0 ignored |
| Release suite | **579 passed**, 0 failed, 0 ignored |
| Новая bulk suite | **8/8** в каждом profile, включены в 579 |
| Golda host tests | (3 byte + 2 bulk) × O0–O3 = **20 успешных исполнений** |
| Полный regression runner | **287 records**, 0 unexpected outcomes |
| Freshness | **178 source hashes**, stable inputs; independent receipt checker прошёл |
| Остальной corpus | 17 O3 examples, LL(1), prove/fuzz/CLI/target matrix, 726 benchmark samples |
| Tooling | 10 receipt harness tests + 3 benchmark harness tests прошли |

Полный regression и freshness: [GOLDA_R1_BULK_RECEIPT.json](GOLDA_R1_BULK_RECEIPT.json).
Raw receipt/logs: ignored `tmp_bench/r1_bulk/`; отдельный Golda execution receipt:
`tmp_bench/r1_bulk/golda_tests.json`. Проверены raw SHA256 компактного receipt,
все 178 hashes текущих inputs и соответствие source/compiler hashes отдельного
Golda receipt полному запуску. Предыдущие 571/profile оставлены как исторический
результат первого increment, не выданы за проверку новых sources.

Воспроизведение полного запуска без изменения frozen R0 receipt:

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --output tmp_bench/r1_bulk \
  --summary docs/GOLDA_R1_BULK_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_bulk/receipt.json
```

## Migration / оставшийся R1

Новые Golda wrappers и buffered copy сохраняются в G. Новые B0 encodings
`src/host_runtime_x86.rs` → `runtime/host/linux.gld` при R7; signatures/type/effect
rules → Golda intrinsic/compiler/verifier modules по тем же ledger destinations.
`tests/host_bulk_tests.rs` → `selfhost/tests/host_bulk_tests.gld` и Golda test driver;
Python receipt/inventory harness остаётся временным до R10–R11.
[Пофайловая ведомость](GOLDA_REWRITE_INVENTORY.md): 120 rows, включая новую test
suite; manifest явно учитывает 5 R1 Golda assets. Это не процент готовности.

**R1 ещё открыт:** reuse/grow/free allocator, Windows native host, process
launch/wait/status/stdout/stderr capture, environment/directories/permissions
policy, module declarations/forward-mutual references и самостоятельный native
project build driver. Не закрыты и перенесённые в R6 P4 residuals.

FD остаются integers, не linear owners. Унаследованные descriptors и SIGPIPE
policy не меняются; защиты от совпадения input/output файла нет. Ни correctness
copy test, ни меньшее число syscalls не доказывают ускорение compiler rewrite.
