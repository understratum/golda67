# R1 — Linux child execution, wait status и file-backed capture

Дата: 2026-11-28. Статус: **increment реализован; R1 IN_PROGRESS**.
Предыдущий increment: [OS-backed OwnedBuf / Golda resize](GOLDA_R1_ALLOCATOR.md).
Это не завершение Windows runtime или самостоятельного Golda compiler driver.

> Продолжение: [Linux directories и byte paths](GOLDA_R1_DIRECTORY.md).
> Числа и hashes ниже — исторический результат process increment, не
> freshness certificate текущего checkout.

## Новые native контракты

| API | Signature | Результат |
|---|---|---|
| `host_run` / `std.process.host_run` | `(path: str, argv: &[u8], stdin_fd: int, stdout_fd: int, stderr_fd: int) -> int` | raw Linux wait status ≥0; host failure → negative errno |
| `host_chmod` / `std.fs.host_chmod` | `(path: str, mode: int) -> int` | 0 либо negative errno |

`host_run` — **синхронный** launch–exec–wait boundary. Он не выдаёт pid как
управляемый handle, не добавляет async spawn/kill/cancel API и не запускает shell.
Child code 127 → **32512**, а не −errno. Ошибки exec ENOENT/EACCES/ENOEXEC →
−2/−13/−8; termination by SIGKILL → raw status 9. Нельзя читать raw status просто
как exit code: Golda wrapper декодирует его в ADT.

### Explicit policy

- Executable задаётся точным path: **нет PATH search, quoting или shell parsing**.
- Environment ребёнка **пустой**, а не неявно скопированный от host.
- cwd, uid/gid, umask, resource limits и OS signal policy наследуются. Это **не
  sandbox**, не privilege boundary и не обещание hermetic execution.
- stdin/stdout/stderr назначаются supplied descriptors. Остальные descriptors
  становятся close-on-exec **только в child**; parent flags не меняются.
- Нужны Linux x86-64 fork/execve/wait4/pipe2/fcntl/dup2 и
  `close_range(..., CLOSE_RANGE_CLOEXEC)` (Linux ≥5.11, если syscall не запрещён
  sandbox/seccomp). Неподдерживаемая операция возвращает ошибку, не fake success.
- Windows x86-64, AArch64 и RISC-V получают E0902 для обеих новых операций.

### Paths / arguments / descriptors

`path` — не-NUL-terminated str view: helper копирует до **4095 bytes** в private
stack buffer и добавляет NUL. Interior NUL → −22; превышение bound → −36. UTF-8
не навязывается: Unix paths/argv остаются bytes.

`argv` — checked, fully initialized **u8 slice**, readonly либо mutable. Это
последовательность NUL-terminated arguments, **включая argv[0]**. Пробелы не
разделяют аргументы; пустые аргументы сохраняются. Empty blob или отсутствие
последнего NUL → −22. Bound **65536 bytes / 4096 entries** → −7 при превышении.
Kernel может дополнительно отказать по собственным exec limits. Interior NUL
разделяет entries, а не является способом передать NUL внутри одного аргумента.

Scalar fd должен лежать в 0..INT_MAX до Linux int truncation. Затем F_GETFD
проверяет существование **всех трёх originals до создания любых новых fds**:
ранний duplicate не может случайно сделать поздний invalid input валидным.
Read/write capability supplied fd не подменяется обещанием helper: child может
получить EBADF при чтении write-only stdin и т.п.

Каждый original дублируется CLOEXEC выше fd 2. Error pipe тоже переносится выше
fd 2, если standard slots были закрыты. Поэтому dup2 не уничтожает другую
stdio source или error channel. EINTR при fcntl/read/write/dup2/wait повторяется;
close не повторяется после EINTR. Temporary fds закрываются и в error paths.

Child exec failure передаётся через отдельный CLOEXEC error pipe. Parent вызывает wait для
**конкретного forked pid**, включая failed-exec child, и повторяет EINTR. При
успешном wait child reaped; неожиданная ошибка wait не доказывает reaping.
Ошибка чтения error pipe имеет приоритет над ошибкой wait, а ошибки внутренних
close не гарантированно публикуются.
Нет выдачи exec failure за обычный child exit 127 или оставленного zombie в
проверенных error cases. Raw wait/exec errors сохраняются, не маскируются нулём.

## Реальная логика на Golda

`runtime/host/linux_process.gld`:

- `HostTermination::{Exited(u8), Signaled(u7)}`;
- `host_run_checked(...) -> Result[HostTermination, int]` — errno отдельно от
  child outcome, code/signal имеют ширину по домену;
- `host_argv_append(&mut [u8], used, str) -> Result[int, int]` — сначала проверяет
  extent/NUL, затем копирует bytes и terminator; error не меняет buffer;
- `host_run_to_files(...) -> Result[int, int]` — stdin `/dev/null`, stdout/stderr
  в явно названных create/truncate files, close/error cleanup на Golda.

`runtime/host/process_probe.gld` — multi-file native Golda runner. Собирает
child argv из собственного argv, запускает executable, сохраняет оба streams и
печатает raw wait status (либо negative host errno и завершает probe с code 1).

```sh
golda build -O2 runtime/host/process_probe.gld -o /tmp/golda-process
/tmp/golda-process /path/to/executable /tmp/child.stdout /tmp/child.stderr 'arg with spaces' ''
golda test -O2 runtime/host/linux_process.gld
cargo test --test process_runtime_tests
```

File-backed capture позволяет ребёнку писать большие stdout **и** stderr,
не заполняя два pipes, которые parent ошибочно читал бы по очереди. Это не
in-memory capture, не bounded-output policy и не atomic-replace: файлы могут
остаться частичными после ошибок. Input/output aliases, symlinks и TOCTOU не
защищены. Descendants, продолжающие писать после выхода direct child, не
превращаются в управляемую process group.

## Verifier / backend / oracle

У новых variants есть source и lowered signatures, exhaustive arity/runtime
classification, impurity/CTFE restriction, nominal byte typing, descriptor/
initialized-byte/generation reads, interprocedural memory/effect handling,
region rule и x86 lowering. Erased Fat или word/bool slices не становятся argv.
Parent memory не меняется: child получает fork snapshot. Scalar result не
переносит pointer identity/loan argv. Mandatory gates не отключались.

B0 syscall encodings в `src/host_runtime_x86.rs` имеют readable instruction
comments и явный private-frame layout. Native helper сохраняет Golda live и
scratch registers; operands staged слева направо, обе fat values передают
ptr+len. Компилятору и emitted binary не нужен assembler, linker или host
runtime для этих операций. Development assembler scratch не входит в sources,
build path или final runtime; encoding logic должна быть перенесена в G.

Offline tree/VM/memory oracles явно **Unsupported**, не изображают запуск ОС
через нулевые результаты и не засчитываются как error/error agreement.

## Проверки

`tests/process_runtime_tests.rs`: 8 новых tests с O0–O3 native matrices:

1. Arity, exact u8 schema, resolver aliases, impurity/CTFE и unsupported targets.
2. Corrupt raw SIR: неинициализированные argv bytes и неверный element encoding.
3. Все три offline oracles явно Unsupported.
4. Golda child и Golda parent: spaces/empty/invalid UTF-8/UTF-8 args, executable
   path с пробелами/кириллицей, byte-exact stdout/stderr, exit 37;
   normal/diagnostic emission и отдельный callee-live register pressure case.
5. ENOENT/EACCES/ENOEXEC отдельно от child exit127; chmod 0600 → 0755;
   independent tiny Linux SIGKILL child; raw и Result/ADT decoding на всех tiers.
6. **2 097 152 bytes в каждый stream** без pipe-buffer deadlock; все 256 values.
7. Arg byte/count bounds, exact maximum cases, interior NUL path, wide/invalid
   fd; 32 successful и 32 failed exec подряд. `/proc/<pid>/fd` count не растёт,
   `/proc/<pid>/task/<pid>/children` пуст после reap.
8. Все parent standard fds закрыты: low-numbered error pipe корректно переносится;
   capture сохраняется. `/usr/bin/env` используется **только как внешний test
   oracle** пустой среды, не как helper runtime. Child Golda отдельно проверяет
   отсутствие унаследованных fds 3..31.

Native harness ограничивает обычные process-test commands watchdog в 20 секунд;
это свойство временного B0 test harness, **не** timeout feature Golda API.
Два встроенных Golda test blocks выполняются на всех tiers.

Свежий полный запуск завершён успешно:

| Gate | Результат |
|---|---|
| Полный debug suite | **592 passed**, 0 failed, 0 ignored |
| Полный release suite | **592 passed**, 0 failed, 0 ignored |
| Новая process suite | **8/8** в каждом profile, включены в 592 |
| Golda runtime tests | (3 byte + 2 bulk + 2 allocator + 2 process) × O0–O3 = **36 успешных исполнений** |
| Полный regression runner | **287 records**, 0 unexpected outcomes |
| Freshness | **184 source hashes**, stable inputs; checker прошёл |
| Остальной corpus | 17 O3 examples, LL(1), prove/fuzz/CLI/target matrix, 726 benchmark samples |
| Tooling | **11** receipt harness tests + 3 benchmark harness tests прошли |

Свежий полный receipt: [GOLDA_R1_PROCESS_RECEIPT.json](GOLDA_R1_PROCESS_RECEIPT.json).
Raw receipt/logs: ignored `tmp_bench/r1_process/`; дополнительный Golda execution
receipt: `tmp_bench/r1_process/golda_tests.json`. Проверены raw SHA256 компактного
receipt, hashes всех текущих sources и соответствие source/compiler hashes
отдельного Golda receipt полному запуску. Прежние 584/profile оставлены как
исторические результаты allocator increment, не выданы за новый запуск.

```sh
python3 selfhost/tools/rewrite_inventory.py --check
python3 selfhost/tools/r0_baseline.py \
  --cargo .local/rust-wheel/rust/bin/cargo \
  --capabilities selfhost/r1/capabilities.json \
  --output tmp_bench/r1_process \
  --summary docs/GOLDA_R1_PROCESS_RECEIPT.json
python3 selfhost/tools/r0_verify.py tmp_bench/r1_process/receipt.json
```

## Windows process increment (launch/wait/capture) — ЗАВЕРШЁН

Этап 5 Linux/Windows parity plan (`docs/GOLDA_FULL_REWRITE_PLAN.md`): Windows
x86-64 синхронный процесс — CreateProcessW → WaitForSingleObject →
GetExitCodeProcess → CloseHandle → VirtualFree → ExitProcess.

- **Shampion** `runtime/host/windows_process_x86.s` (генерируется
  `selfhost/tools/generate_windows_process.py` → `src/windows_process_x86.rs`):
  полный Win64 ABI, 32 PC32 relocs. Packed argv → UTF-16 command line с
  пробелом между quoted-аргументами (`"child.exe" "arg with spaces"`).
  Error mapping: create/wait/exit-code failures → normalized errno
  (−2/−5/−6); STILL_ACTIVE → −5; fatal CloseHandle/VirtualFree → exit 103
  с частичным освобождением (wide-path остаётся).
- **Rust-gate** `tests/windows_process_tests.rs`: **3/3 PASS**, 160 PE-images,
  20 cases × 4 tiers × 2 modes, manifest `golda.windows-process.images.v1`,
  28 imports.
- **Shim** `tests/support/windows_process_emulate.py`: **160/160 PASS** —
  Unicorn 2.1.4, strict Win64 CreateProcessW/Wait/GetExitCode/HANDLE shims,
  проверки STARTUPINFOW/PROCESS_INFORMATION, cmd-grammar, allocations/handle
  leaks, exit codes (включая child_exit=42).
- Receipts: [GOLDA_R1_WINDOWS_PROCESS_RECEIPT.json](GOLDA_R1_WINDOWS_PROCESS_RECEIPT.json),
  [GOLDA_R1_WINDOWS_PROCESS_EMULATION.json](GOLDA_R1_WINDOWS_PROCESS_EMULATION.json).
- **Native Windows execution NOT_RUN** (нет Windows host в sandbox): shims —
  CPU/Win64 emulation, не native acceptance.

## Migration и открытый R1

Новые Golda module/probe сохраняются в G. B0 encodings → Golda native runtime/
backend (R1–R7); signatures/verifier rules → corresponding Golda schemas и
verifiers; новая Rust suite → `selfhost/tests/process_runtime_tests.gld` и Golda
test driver. Ledger: **122 retirement rows, 8 R1 Golda assets**. Frozen R0
interfaces/capabilities/probes/receipts не переписаны. Старый rejected candidate
`process_run` в capability manifest не переименован задним числом: это проверка
конкретного spelling, не утверждение об отсутствии нового `host_run`.

**R1 не завершён:** Windows host/allocator/process layer, recoverable allocation
policy и compiler collections, directories/path/environment API surface,
forward/mutual declaration/module model и native Golda project build driver.
Async processes, timeout/cancel/process groups, pipe streaming multiplexing,
linear fd/process handles и configurable child environment пока не добавлены.
P4 residuals в R6 остаются открыты. Никакого обещания ускорения rewrite нет.
