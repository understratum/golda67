# R1 — argv и checked byte I/O: первый implementation increment

> Windows follow-up: [checked Unicode file I/O](GOLDA_R1_WINDOWS_FILE.md).
> Ниже сохранён Linux/historical increment contract; Windows имеет отдельные
> descriptor/path/error rules и пока не прошёл actual native acceptance.

Дата: 2026-11-28. Статус: **R1 IN_PROGRESS**, не R1 complete.

Начата реализация runtime prerequisites для полного Golda rewrite.
Это не Golda-обёртка над Rust service: собранные программы выполняют Linux
syscalls напрямую и не запускают Cargo/Python/C helpers. Временные additions в
Rust B0 нужны, чтобы выразить эти операции в Golda; их Golda destinations
зафиксированы в rewrite ledger. Rust B0 ещё не удаляется.

> Продолжение: [checked bulk byte I/O](GOLDA_R1_BULK_IO.md), Golda buffered
> copy и новый отдельный receipt. Числа и source hashes ниже — исторический
> результат **первого** increment, не freshness certificate текущих sources.
> Ещё новее: [OS-backed OwnedBuf / Golda resize](GOLDA_R1_ALLOCATOR.md) и
> versioned R1 capability expectations; frozen R0 allocator trap уже устранён для Linux OwnedBuf.

## Уже реализовано

| API (prelude) | Signature | Контракт |
|---|---|---|
| `host_arg_count()` | `() -> int` | Linux argc, включая argv[0] |
| `host_arg_at(index)` | `(int) -> str` | Immutable process-lifetime bytes; invalid/negative index → empty str |
| `host_open(path, mode)` | `(str, int) -> int` | mode 0 = read; 1 = create/truncate write; fd ≥ 0 либо negative Linux errno |
| `host_read_byte(fd)` | `(int) -> int` | 0..255 = byte; **256 = EOF**; negative errno = error |
| `host_write_byte(fd, value)` | `(int, int) -> int` | value 0..255; 0 = one byte written; negative errno = error |
| `host_close(fd)` | `(int) -> int` | 0 = success; negative errno = error |

Aliases: argv через `std.process.host_arg_count/host_arg_at`, I/O через
`std.fs.host_open/host_read_byte/host_write_byte/host_close`. Это новые APIs;
прежние `write_file`/`file_exists`/`file_size` и их ограничения не переопределены.

`str` здесь — byte view: argv может содержать invalid UTF-8; conversion в Unicode
не предполагается. ArgAt не различает valid empty argument и invalid index:
для этого вызывающий проверяет `0 <= index < host_arg_count()`.

### Boundary guarantees этого increment

- Исходный Linux entry stack сохраняется **до** alignment/CPUID/push; argc/argv
  не вычисляются из текущего stack frame. Storage argv живёт до process exit.
- Runtime helper и startup addition эмитятся только при использовании;
  binaries без новых операций не получают весь host layer.
- Индекс argv проверяется unsigned-сравнением с argc (negative также reject).
- Путь копируется в private stack buffer с length check и trailing NUL.
  **Не предполагается**, что произвольный `str_slice` NUL-terminated.
  Interior NUL → −22 (`EINVAL`), больше 4095 bytes → −36 (`ENAMETOOLONG`).
- Неизвестный/отрицательный mode → −22; empty path передаётся ОС и даёт −2.
- fd вне `[0, INT_MAX]` отклоняется **до syscall truncation**, возвращая −9
  (`EBADF`). Значение `2^32` не может случайно закрыть stdin.
- Byte вне `[0,255]` → −22, без записи. Запись нуля отличается от EOF.
- Open/read/write повторяются при `EINTR`. Close **не** повторяется: Linux уже
  освобождает fd при этой ошибке; повтор мог бы закрыть переиспользованный номер.
- Zero-byte write считается −5 (`EIO`), а не success. Реальная ошибка ОС,
  например `/dev/full` → −28 (`ENOSPC`), сохраняется.
- Нативные helpers сохраняют Golda callee-live registers и expression scratch;
  argv возвращает обычную checked `(pointer,length)` string ABI.
- Intrinsics impure: CTFE/DCE не имеют права выдумывать результат или стирать I/O.
  Memory effect summaries консервативны. Arity и operand/result schemas входят
  в exhaustive intrinsic contracts, включая malformed raw SIR.
- ArgAt получает отдельный readonly global descriptor в lifetime и
  interprocedural memory models. Нельзя выдать его за mutable slice или
  произвольный восстановленный `FatPtr`.
- Windows/AArch64/RISC-V получают **E0902** для этих новых runtime операций.
  Windows-implementation пока нет; fake return values запрещены target gate.
- Offline tree/VM/memory oracles возвращают **Unsupported**, не имитируют ОС
  нулём и не засчитываются как независимое согласие двух ошибок.

## Реальная логика на Golda

`runtime/host/linux_io.gld` — error/EOF layer:

- `host_open_input/output` → `Result[int, int]`;
- `host_next_byte` → `Result[Option[u8], int]`;
- `host_put_byte(fd, u8)` и `host_close_checked` → `Result[int, int]`;
- три встроенных Golda `test` blocks для errors/EOF/wide fd boundaries.

`runtime/host/copy_probe.gld` — multi-file Golda-программа. Получает input/output
из argv, открывает их через `?`, копирует binary bytes, обрабатывает read/write и
close errors, печатает количество скопированных bytes. Output-open failure не
оставляет source fd открытым. Успешные close проверяются явно, а не прячутся в
`defer`, который не мог бы вернуть close error.

```sh
golda build -O2 runtime/host/copy_probe.gld -o /tmp/golda-copy
/tmp/golda-copy 'вход с пробелами.bin' 'выход с пробелами.bin'
golda test -O2 runtime/host/linux_io.gld
```

Исполнение `/tmp/golda-copy` не использует Rust/Python/C helpers. Компиляция пока
выполняется временным Rust B0. Сам copy probe не является compiler/build driver.

## Проверки

Итоговый свежий запуск завершился успешно:

| Gate | Результат |
|---|---|
| Полный debug suite | **571 passed**, 0 failed, 0 ignored |
| Полный release suite | **571 passed**, 0 failed, 0 ignored |
| Новые host regression tests | 8 passed в каждом profile; включены в 571 |
| Golda built-in host tests | 3 tests × O0–O3 = **12 успешных исполнений** |
| Полный regression runner | **287 records**, 0 unexpected outcomes |
| Source/binary freshness | 175 source hashes, стабильные inputs; checker прошёл |
| Остальной corpus | 17 O3 examples, LL(1), CLI/target/capability matrix, 726 benchmark samples |
| Tooling tests | 10 новых B0 receipt tests + 3 старых Python harness tests прошли |
| Ledger | 119 migration rows + 3 явно учтённых новых Golda assets |

Отдельный raw receipt Golda tests: `tmp_bench/r1_host/golda_tests.json`;
его source hash совпадает с полным regression receipt. Исторические 563 теста
R0 не выданы за свежий запуск: прибавились 8 новых, оба profiles выполнены заново.
Expected allocator/ownership/target limitations старых probes по-прежнему
классифицированы как ограничения, а не «реализованные возможности».

`tests/host_runtime_tests.rs`: 8 новых Rust regression tests, временных до переноса
harness в Golda. Внутри — all-tier/native/diagnostic matrices, а не восемь samples:

1. Signatures/arity/types, resolver aliases, purity, запрет CTFE.
2. Каждый из 6 intrinsics на 3 unsupported targets × 4 tiers → E0902.
3. Corrupt arity/type/mutable-argv raw SIR и target seals.
4. Offline oracles явно Unsupported (VM может подготовить Fail instruction,
   но возвращает Unsupported при execute, а не обязана отказать на prepare).
5. argv: empty, negative/OOB/huge index, пробелы, invalid UTF-8 bytes, interprocedural
   string return и register pressure; normal/diagnostic emission × O0–O3.
6. Копирование 8193 bytes со всеми 256 значениями, UTF-8/space paths, empty input,
   truncate existing output, missing input и usage error на всех tiers.
7. Non-NUL-terminated path slice, embedded NUL, long/empty paths, invalid mode,
   EOF/read-after-close/double-close, fd truncation boundaries, /dev/full error.
8. Сохранение live integer/string parameters через syscalls под register pressure
   на всех tiers в normal/diagnostic modes.

Полный regression receipt: [GOLDA_R1_HOST_RECEIPT.json](GOLDA_R1_HOST_RECEIPT.json).
Raw logs: ignored `tmp_bench/r1_host/receipt.json`.
R0 runner переиспользуется как regression harness, **исторический R0 receipt не
перезаписывается**. Внутри нового receipt используется та же versioned R0-format
schema; это не утверждение, что R1 завершён. Текущие интерфейсы экспортируются в
`selfhost/r1/interfaces.json`; `selfhost/r0/interfaces.json` остаётся frozen.

Воспроизведение:

```sh
python3 selfhost/tools/rewrite_inventory.py --check
cargo test --test host_runtime_tests
cargo test
cargo test --release
# При локальном toolchain этой среды:
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --output tmp_bench/r1_host \
  --summary docs/GOLDA_R1_HOST_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_host/receipt.json
```

## Что ещё не сделано в R1

Этот increment **не закрывает** общий acceptance из полного rewrite plan:

- [bulk byte I/O и bounded-memory streaming](GOLDA_R1_BULK_IO.md) добавлены вторым increment; growable source/binary buffers ещё не реализованы;
- reuse/grow allocator вне старого ограниченного bump pool;
- Windows native host layer;
- child launch/wait/exit/stdout/stderr capture, executable permissions;
- directories и завершённая path/error/environment policy;
- declaration phase для forward/mutual references и полный module model;
- самостоятельный Golda project build/test driver, объединяющий всё выше.

FD пока обычный OS integer, **не linear owner**: программа может забыть close или
закрыть переиспользованный fd. Этот слой не обещает resource/permission security,
не меняет inherited descriptors/environment, не перехватывает SIGPIPE, не
защищает от aliases input/output одного файла. Обычная OS signal policy остаётся.
Побайтовые syscalls — correctness foundation, **не performance solution**.

Nested owned aggregates/field moves, changing-heap recursion, byte provenance и
boundary audit P4 сохраняются в R6. Никакие mandatory checks не отключались ради
новых host операций.
