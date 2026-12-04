# R1 — random-access file I/O и descriptor metadata

Дата: 2026-11-28. Статус: **реализован increment; R1 IN_PROGRESS**.
Продолжение [Linux path metadata](GOLDA_R1_METADATA.md).

## Контракты новых native primitives

Все три доступны как prelude names и `std.fs.<name>`; Linux x86-64 only,
без libc/Rust runtime wrappers в emitted binaries:

| API | Signature | Результат |
|---|---|---|
| `host_seek` | `(fd: int, offset: int, whence: int) -> int` | Absolute file position или negative Linux errno |
| `host_truncate` | `(fd: int, length: int) -> int` | 0 либо negative Linux errno |
| `host_fstat` | `(fd: int, bytes: &mut [u8]) -> int` | 144 либо negative Linux errno |

### fd и integer policy

До syscall проверяется **0 ≤ fd ≤ INT_MAX**. Negative/wide handles → -9,
без Linux int truncation и случайной операции над stdin/stdout. Это проверка
представимости, не доказательство, что handle открыт или обладает нужными rights.
Все native параметры имеют signed 64-bit Golda `int`; widths OS `int` не
используются для арифметики file offsets.

`host_seek` поддерживает только whence **0=SET, 1=CUR, 2=END**; остальные,
включая negative и 2^32, → -22. Offset signed, включая negative CUR/END offsets;
результат вычисляет OS, **не** wrapping arithmetic в wrapper. Negative resulting
position/overflow возвращаются как OS errno; unsupported stream → ESPIPE (-29).
SEEK_DATA/SEEK_HOLE не добавлены. Seek за EOF сам не расширяет файл.

`host_truncate` требует **length ≥0**, иначе -22; вызывает `ftruncate` с полной
64-bit длиной, без 32-bit truncation. Truncate меняет размер, **не current file
position**. Shrink отбрасывает suffix; grow даёт zero-readable extension по OS
semantics; физическая sparse allocation, quota/space/durability не гарантируются.
Readonly fd возвращает OS error, а не successful no-op. fd validation имеет
приоритет над whence/length validation.

### Descriptor metadata

`host_fstat` вызывает `fstat` над **уже открытым descriptor**, не открывает path
повторно. Returned fields относятся к тому же open object после rename/unlink
или pathname replacement. При unlink `links` может стать 0, но object остаётся
доступным до закрытия последнего handle. Сам fstat не меняет current position.

Output — fully initialized mutable **nominal u8 slice ≥144 bytes**. Короткий
slice → -22; неправильная mutability/encoding — verifier error. После проверки
fd и length helper использует private zeroed `stat[144]` и saved output pointer
(152 stack bytes); на успехе копирует ровно 144 bytes, на validation/syscall error
caller bytes остаются нетронутыми. Unaligned subslices допустимы; prefix/suffix
сохраняются. Padding/reserved bytes не раскрывают старое содержимое stack.
Layout точно тот же Linux x86-64 ABI, что у `host_lstat` из предыдущего increment.

Все три helpers повторяют syscall при EINTR, не при EAGAIN/другой ошибке.
Ни buffer allocation, ни private runtime fd не остаются после вызова.

## Логика на Golda

`runtime/host/linux_random_io.gld` импортирует существующий metadata decoder:

- `HostSeekFrom::{Start(int), Current(int), End(int)}` — sum type вместо raw
  whence в прикладной логике. `host_seek_checked(fd, origin)` pattern-match-ит
  origin и возвращает `Result[int,int]`.
- `host_truncate_checked(fd, length) -> Result[int,int]` сохраняет error payload.
- `host_descriptor_metadata(fd) -> Result[HostMetadata,int]` использует локальный
  initialized array и общий Golda LE decoder. Возвращает **nominal value**, не
  escaping borrow local scratch. Поля и widths не продублированы в Rust wrapper.

### Native binary writing probe

`runtime/host/random_file_probe.gld` импортирует random-I/O и bulk-I/O библиотеки,
читает argv, открывает output, пишет placeholder header и binary payload, делает
seek к началу, patch header, truncate-grow до 16 bytes и fstat. `defer` закрывает
fd как при success, так и при early-return error. Это обычные Golda
imports/ADT/Result/match/defer, а не специальная compiler command.

**ВНИМАНИЕ: probe создаёт или обнуляет указанный файл.**

```sh
golda build -O2 runtime/host/random_file_probe.gld -o /tmp/golda-random-file
/tmp/golda-random-file /tmp/explicit-scratch-output.bin
golda test -O2 runtime/host/linux_random_io.gld
cargo test --test random_io_runtime_tests
```

Успех: stdout `16`, exit 0; bytes:
`47 4c 44 00 04 00 00 00 00 ff 0a 41 00 00 00 00`.
Usage error →64; open failure →1 с raw negative errno; остальные failures имеют
отдельные exit codes. Это tiny binary fixture, **не executable project compiler**.

## Verifier / effects / lowering / oracles

Добавлены signatures/arity/resolver/all_names, Linux-only gate и native helper
mapping. Полная intrinsic schema collection теперь содержит **178** entries;
mandatory all-intrinsics schema/arity/unsupported-target tests остаются включены.

Seek/truncate/fstat impure/OS-dependent; первые два меняют external file state,
fstat пишет caller memory. Отсутствие memory pointer arguments у seek/truncate
не делает их CTFE-pure. Source constants с seek/truncate отклонены с **E0402**;
другие target OS/arch с любым новым primitive — **E0902**.

Fstat включён в typed mutable-byte signature, lifetime initialized-byte checks,
frozen/shared protection, descriptor encoding/writeability checks,
interprocedural payload invalidation и SSA alias invalidation. Предварительно
прочитанный byte нельзя переиспользовать как старую array constant после syscall
или mutating helper. Syscall success не является initialization certificate для
ранее uninitialized raw SIR array. Readonly argv/string нельзя repack-нуть в
writable fstat destination.

Lowering вычисляет operands left-to-right, раскладывает validated scalar/fat
views в helper ABI и сохраняет Golda live/scratch registers. Fstat metadata
через Result/nominal return не привязан lifetime-ом к локальному byte buffer.
Новые operations в tree/VM/memory OS oracles — явно **Unsupported**, не successful
no-op или выдуманное значение. Independent OS/native tests проверяют реальные
эффекты; никакой Unsupported/Unsupported пары за translation evidence не выдано.

## Проверки

`tests/random_io_runtime_tests.rs` — **10** новых tests:

1. Resolver/signature/arity/nominal-byte/impurity/CTFE contracts; **3 APIs ×
   3 unsupported targets × 4 tiers = 36 target-gate cases**.
2. Uninitialized raw SIR, malformed arity, readonly-pointer laundering и explicit
   VerifiedProgram target gate не обходят mandatory checks.
3. Все 3 offline OS oracles отказываются выполнять каждый новый primitive.
4. **12 signed seek operations × O0–O3** сравниваются с отдельным OS file handle
   через Rust `SeekFrom`, включая negative CUR/END, INT64_MIN, INT64_MAX и
   overflow. Дополнительно invalid whence/negative SET проверяются на -22.
5. **5 GiB+17 sparse file**: truncate-grow не меняет position; seek END и write
   последнего byte; отдельный read fd видит zero hole, последний byte и EOF;
   shrink не двигает position, последующий write создаёт hole, grow/shrink и
   final **9 exact bytes** сверяются независимо вне Golda.
6. Pipe → ESPIPE; fstat pipe kind=FIFO и directory kind=directory; readonly,
   closed/wide/negative fd errors; file contents не меняются после failed calls.
7. Open original → unlink → create replacement pathname: fstat сохраняет
   device/inode/size original и links=0, path metadata показывает replacement.
   Fstat не двигает fd position; чтение всё ещё идёт из original object.
8. Short/empty buffers и invalid fds не меняют sentinels; успешный unaligned
   output сохраняет guards и zero padding; direct/helper calls инвалидируют
   pre-read array constants. Normal/diagnostic codegen, все tiers.
9. `HostSeekFrom` cases и `Result[HostMetadata,int]` через helper, live integer/
   string register pressure; seek/fstat/failed truncate сохраняют эти значения.
   Normal/diagnostic emission на всех tiers.
10. Настоящие file imports и native header-patching probe: exact golden bytes,
    invalid UTF-8/space/newline output path, usage/error status, O0–O3.

Библиотека добавляет 2 собственных Golda test blocks; при file API test execution
также включает 2 импортированных metadata blocks. Полный regression завершён:

| Проверка | Измеренный результат |
|---|---|
| Cargo debug | **626 passed**, 0 failed, 0 ignored |
| Cargo release | **626 passed**, 0 failed, 0 ignored |
| Новая random-I/O suite | **10/10**, входит в оба профиля выше |
| Golda runtime executions | **76 успешных выполнений** на O0–O3 |
| Уникальные Golda test blocks | **17**: 68 tier executions + 8 повторов импортированных metadata tests |
| Full baseline | **287 records, 0 unexpected** |
| Freshness | **196 source hashes**, stable_sources=true; все сверены с текущими bytes |
| Tooling | **11** receipt harness tests + 3 benchmark harness tests прошли |

Проверены raw SHA256 компактного receipt, все current source hashes и
соответствие source/compiler hashes отдельного Golda receipt полному запуску.
Inventory: 68 Rust compiler files / 68 971 physical lines; 33 Rust test files /
10 180 lines. Это размер текущего B0, не процент rewrite и не экономия кода.

## Receipt / migration / остаток R1

Полный receipt: [GOLDA_R1_RANDOM_IO_RECEIPT.json](GOLDA_R1_RANDOM_IO_RECEIPT.json).
Raw logs/receipt: ignored `tmp_bench/r1_random_io/`; отдельный runtime receipt:
`tmp_bench/r1_random_io/golda_tests.json`.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_random_io \
  --summary docs/GOLDA_R1_RANDOM_IO_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_random_io/receipt.json
```

Ledger: **126 retirement rows / 16 R1 Golda assets**, не процент завершения.
Golda ADT/wrappers/probe и metadata decoder сохраняются в G. B0 syscall encodings
→ Golda host/native backend R1–R7; signature/effect/descriptor/SSA rules → Golda
schemas/verifiers/optimizers; Rust OS/byte reference suite → независимый Golda
test driver R1–R10. Frozen R0 и R1 capability expectation files не переписаны.
Rust/Cargo/Python пока temporary B0 build/test tooling, не финальный rewrite.

**R1 IN_PROGRESS:** Windows parity, recoverable allocation/collections,
другие необходимые host операции, deterministic module/declaration model и
самостоятельный native multi-file project driver. Новое API не даёт linear fd
ownership, atomic seek+read/write, positional pread/pwrite, fd duplication,
shared-offset concurrency control, fsync durability, secure path opening или
предварительной гарантии disk quota. Borrow-state analysis budget, frontend
refinement-LHS defect и P4 blocks 1/2 residuals остаются открытыми в R4/R6.
Ускорение rewrite и завершение R1 не заявляются.

Следующий [declarations increment](GOLDA_R1_DECLARATIONS.md) закрепляет explicit
function signatures и mutual calls; counts/receipt выше — исторический random-I/O run.
