# P9 execution inventory

Статус описывает wiring CI, а не утверждает успешный CI run. Исторические `NOT_RUN`-receipt отдельно сохранены в исходных grep-выводах ниже.

Легенда: `исполняется в CI` — есть вызов в workflow; `только emit` — только генерация/emit/byte-level проверка без native execution; `пропущено` — явно не выполнено/отклонено; `неизвестно` — недостаточно ссылок для однозначного статуса.

## Таблица

| Проверка/receipt | Где упомянут (файл:строка) | Статус |
|---|---|---|
| Linux disconnected-cwd/chroot `getcwd_bytes` real-kernel gate | `.github/workflows/unreachable-cwd.yml:38`, `:95-106` | исполняется в CI |
| Windows memory native PE images | `.github/workflows/windows-memory.yml:9`, `:22-23` | исполняется в CI |
| Windows checked file I/O native gate | `.github/workflows/windows-memory.yml:24-25` | исполняется в CI |
| Windows argv/environment context native gate | `.github/workflows/windows-memory.yml:26-27` | исполняется в CI |
| Windows descriptor metadata/random access native gate | `.github/workflows/windows-memory.yml:28-29` | исполняется в CI |
| Windows no-follow paths/no-replace publication native gate | `.github/workflows/windows-memory.yml:30-31` | исполняется в CI |
| Windows handle-based directory iteration native gate | `.github/workflows/windows-memory.yml:32-33` | исполняется в CI |
| Windows process native execution receipt | `docs/GOLDA_R1_PROCESS.md:195-196`; `docs/GOLDA_R1_WINDOWS_PROCESS_RECEIPT.json:16` | пропущено |
| `native_windows_executes_process_images_and_compares_exit_codes` | `tests/windows_process_tests.rs`; `.github/workflows/windows-process.yml`; CI run `52144504832`, job `161240841854`, head `f8b9ba31fbaf3a9b9f50291ce89e2252cf4a92c0` | **PASS/executed**: exact test via `windows-process.yml`; V1/V2 assertions passed for all 16 native images |
| Windows process native execution (windows-process workflow) | `.github/workflows/windows-process.yml`; CI run `52144504832`, job `161240841854`, head `f8b9ba31fbaf3a9b9f50291ce89e2252cf4a92c0` | **PASS/executed**: native execution via `windows-process.yml`; asserting V1/V2 ladder passed for all 16 native images |
| Windows process Rust PE/layout/imports gate | `docs/GOLDA_R1_PROCESS.md:186-188`; `tests/windows_process_tests.rs:75-103` | только emit |
| Windows process Unicorn shim | `docs/GOLDA_R1_PROCESS.md:189-196`; `docs/GOLDA_R1_WINDOWS_PROCESS_EMULATION.json:2-5` | неизвестно |
| Windows scheduler generated-byte checks | `docs/WINDOWS_SCHEDULER.md:11` | только emit |
| Windows scheduler x86 emulator run | `docs/WINDOWS_SCHEDULER.md:11` | неизвестно |
| Real Windows scheduler/kernel/driver/bare-metal execution | `docs/WINDOWS_SCHEDULER.md:11` | пропущено |
| Windows/bare-metal Linux process `fork/mmap/wait` operations | `docs/WINDOWS_SCHEDULER.md:9` | пропущено |
| ARM/RV native execution | `docs/SAFETY.md:123-125`; `docs/SAFETY_IMPLEMENTATION_STATUS.md:571` | пропущено |
| ARM/RV emit only — `page_mapping.gld` / aarch64 | `benchmarks/p9_qemu/page_mapping.gld`; `tests/page_mapping_runtime_tests.rs:55-79`; `.github/workflows/qemu-targets.yml:57-70`; `benchmarks/p9_qemu/README.md` | emit only: локальная сборка exit `0`, ELF machine `183`; CI build и machine check PASS в run `51932099968`; QEMU execution учитывается отдельно |
| ARM/RV emit only — `page_mapping.gld` / riscv64 | `benchmarks/p9_qemu/page_mapping.gld`; `tests/page_mapping_runtime_tests.rs:55-79`; `.github/workflows/qemu-targets.yml:57-70`; `benchmarks/p9_qemu/README.md` | emit only: локальная сборка exit `0`, ELF machine `243`; CI build и machine check PASS в run `51932099968`; QEMU execution учитывается отдельно |
| ARM/RV QEMU user execution (workflow qemu-targets) — `page_mapping.gld` / aarch64 | `.github/workflows/qemu-targets.yml:71-82`; CI run `52137685535`, job `161219052109`; artifact `qemu-targets-evidence-linux-aarch64` (`17986394745`); `benchmarks/p9_qemu/README.md` | **PASS**: QEMU step succeeded (expected exit `0`); assertion steps passed (cross=`45`, page_mapping=`0`); numeric `exit-codes.log` unavailable (EOF on signed endpoints); `exit code unavailable`; evidence upload succeeded |
| ARM/RV QEMU user execution (workflow qemu-targets) — `page_mapping.gld` / riscv64 | `.github/workflows/qemu-targets.yml:71-82`; CI run `52137685535`, job `161219051701`; artifact `qemu-targets-evidence-linux-riscv64` (`17987591284`); `benchmarks/p9_qemu/README.md` | **PASS**: QEMU step succeeded (expected exit `0`); assertion steps passed (cross=`45`, page_mapping=`0`); numeric `exit-codes.log` unavailable (EOF on signed endpoints); `exit code unavailable`; evidence upload succeeded |
| ARM/RV emit only — `cross_add_mul.gld` / aarch64 | `benchmarks/p9_qemu/cross_add_mul.gld`; `tests/compiler_tests.rs:1582-1595`; `.github/workflows/qemu-targets.yml:39-44`; `benchmarks/p9_qemu/README.md` | `PASS` в CI: `-O0` build succeeded в run `51932099968`; историческая локальная default-O3 сборка exit `1` (`E0902`); native execution не утверждается |
| ARM/RV emit only — `cross_add_mul.gld` / riscv64 | `benchmarks/p9_qemu/cross_add_mul.gld`; `tests/compiler_tests.rs:1582-1595`; `.github/workflows/qemu-targets.yml:39-44`; `benchmarks/p9_qemu/README.md` | `PASS` в CI: `-O0` build succeeded в run `51932099968`; историческая локальная default-O3 сборка exit `1` (`E0902`); native execution не утверждается |
| ARM/RV QEMU user execution (workflow qemu-targets) — `cross_add_mul.gld` / aarch64 | `.github/workflows/qemu-targets.yml:45-56`; CI job `160563210209`; PR comment `8090386973`; `benchmarks/p9_qemu/README.md` | **PASS**: QEMU step succeeded (expected exit `45`); numeric exit `45` из PR comment; evidence upload succeeded |
| ARM/RV QEMU user execution (workflow qemu-targets) — `cross_add_mul.gld` / riscv64 | `.github/workflows/qemu-targets.yml:45-56`; CI job `160563210473`; PR comment `8090387011`; `benchmarks/p9_qemu/README.md` | **PASS**: QEMU step succeeded (expected exit `45`); numeric exit `45` из PR comment; evidence upload succeeded |
| P9 Memory/FP/machine execution coverage gate | `docs/SAFETY_IMPLEMENTATION_STATUS.md:475-479`, `:571` | неизвестно |

## Workflow: `head -5` и назначение

### `.github/workflows/unreachable-cwd.yml`

Команда: `head -5 .github/workflows/unreachable-cwd.yml`. Вывод дословно:

```text
name: Linux unreachable cwd gate
# Mandatory real-kernel gate for the disconnected-cwd (chroot) regression
# of getcwd_bytes: the deterministic ptrace injections prove wrapper
# behavior given substituted results, but only this job proves the real
# namespace+chroot case on an actual Linux kernel. GOLDA_FORCE_UNREACHABLE_TEST
```

Workflow запускает обязательный real-kernel gate для disconnected-cwd/chroot regression `getcwd_bytes` на `ubuntu-latest`; обычный запуск вызывает `.github/scripts/unreachable-cwd-gate.sh` и его `--negative` mode (`.github/workflows/unreachable-cwd.yml:38`, `:95-106`).

### `.github/workflows/windows-memory.yml`

Команда: `head -5 .github/workflows/windows-memory.yml`. Вывод дословно:

```text
name: Windows runtime native gates
on:
  workflow_dispatch:
  pull_request:
permissions:
```

Workflow использует `windows-2022` и вызывает six native gates: memory, file I/O, context, metadata, path и directory (`.github/workflows/windows-memory.yml:9`, `:22-33`). Process gate в этих шагах не указан.

## Исходные grep-выводы

### `grep -rn "NOT_RUN" docs/`

```text
docs/GOLDA_FULL_REWRITE_PLAN.md:303:Memory CPU/Win64-shim 56/56 повторно PASS; **actual Windows native execution NOT_RUN**.
docs/GOLDA_FULL_REWRITE_PLAN.md:309:file 160/160 и memory 56/56 повторно PASS. Native Windows NOT_RUN.
docs/GOLDA_FULL_REWRITE_PLAN.md:315:Actual Windows native NOT_RUN. Это исторический snapshot четвёртого increment.
docs/GOLDA_FULL_REWRITE_PLAN.md:323:Actual Windows native NOT_RUN. Workflow с шестью native gates подготовлен,
docs/GOLDA_FULL_REWRITE_PLAN.md:331:hashes валиден. Actual Windows native NOT_RUN.
docs/GOLDA_FULL_REWRITE_PLAN.md:339:`GOLDA_R1_WINDOWS_PROCESS_EMULATION.json`. Actual Windows native NOT_RUN —
docs/GOLDA_R1_PROCESS.md:195:- **Native Windows execution NOT_RUN** (нет Windows host в sandbox): shims —
docs/GOLDA_R1_WINDOWS_CONTEXT.md:3:Дата: 2026-11-28. **Этап 5 — IN_PROGRESS. Actual Windows native — NOT_RUN.**
docs/GOLDA_R1_WINDOWS_CONTEXT.md:188:| Actual Windows native execution | **NOT_RUN; required** |
docs/GOLDA_R1_WINDOWS_CONTEXT.md:223:acceptance изменённого compiler. Native Windows **NOT_RUN**, весь этап 5 открыт.
docs/GOLDA_R1_WINDOWS_CONTEXT_RECEIPT.json:5895:    "scope": "Windows x86-64 strict UTF-16/UTF-8 lazy immutable argv/environment snapshots, defined command-line grammar and exact-key Golda lookup. Uniform argv[0] parsing, NOT all CRT/shell dialects. Native Windows NOT_RUN; metadata/directory/publication/process/project driver remain unsupported. NOT full R1/self-hosting.",
docs/GOLDA_R1_WINDOWS_DIRECTORY.md:3:**Этап 5 — IN_PROGRESS. Actual Windows native — NOT_RUN.**
docs/GOLDA_R1_WINDOWS_DIRECTORY.md:154:Actual Windows native results для всех шести increments по-прежнему **NOT_RUN**.
docs/GOLDA_R1_WINDOWS_DIRECTORY_RECEIPT.json:5922:    "scope": "GWD1 handle-based Windows directory iteration: dedicated directory descriptors 256..383, 64 KiB FILE_FULL_DIR_INFO ABI, strict UTF-16/UTF-8, retained short-buffer pending records, latched EOF/error, explicit close and cleanup. NOT POSIX directory equivalence, snapshot/order guarantee, safe source loader, process/project driver or full R1/self-hosting. Actual Windows NOT_RUN.",
docs/GOLDA_R1_WINDOWS_FILE.md:3:Дата: 2026-11-28. **Этап 5 — IN_PROGRESS. Native Windows — NOT_RUN.**
docs/GOLDA_R1_WINDOWS_FILE.md:203:| Actual Windows native execution | **NOT_RUN; required** |
docs/GOLDA_R1_WINDOWS_FILE_RECEIPT.json:5886:    "scope": "Checked Windows x86-64 UTF-8/UTF-16 file open/create/read/write/close and Golda Result/Option wrappers only. Raw byte intrinsics, argv/env/metadata/directory/publication/process/project driver remain unsupported. Actual Windows NOT_RUN; NOT full R1/self-hosting.",
docs/GOLDA_R1_WINDOWS_MEMORY.md:5:**Native Windows execution — NOT_RUN.** Это исторический memory-increment snapshot;
docs/GOLDA_R1_WINDOWS_MEMORY.md:123:### 3. Actual Windows execution — **NOT_RUN / required**
docs/GOLDA_R1_WINDOWS_MEMORY.md:164:| Actual Windows native execution | **NOT_RUN; required** |
docs/GOLDA_R1_WINDOWS_MEMORY.md:189:Linux и отдельно отмечен NOT_RUN, а не спрятан за ignored/pass.
docs/GOLDA_R1_WINDOWS_MEMORY_RECEIPT.json:5876:    "scope": "Windows x86-64 memory foundation only: VirtualAlloc/VirtualFree transactional OwnedBuf lowering and PE import layout. Native Windows NOT_RUN; checked Windows host I/O/process/project driver not implemented. Linux regression PASS is not Windows native parity.",
docs/GOLDA_R1_WINDOWS_METADATA.md:3:Дата: 2026-11-28. **Этап 5 — IN_PROGRESS, actual Windows native — NOT_RUN.**
docs/GOLDA_R1_WINDOWS_METADATA.md:184:| Actual Windows native execution | **NOT_RUN; required** |
docs/GOLDA_R1_WINDOWS_METADATA_RECEIPT.json:5904:    "scope": "Windows private disk-fd GWM1 descriptor metadata, 64-bit seek and cursor-preserving FileEndOfFileInfo only; NOT Linux struct stat or zero-filled EOF extension guarantee. No-follow path metadata/directories/publication/process/project driver remain unsupported. Actual Windows NOT_RUN; NOT full R1/self-hosting.",
docs/GOLDA_R1_WINDOWS_PATH.md:3:**Этап 5 — IN_PROGRESS. Actual Windows native — NOT_RUN.**
docs/GOLDA_R1_WINDOWS_PATH.md:185:Actual Windows native results для всех пяти increments по-прежнему **NOT_RUN**.
docs/GOLDA_R1_WINDOWS_PATH_RECEIPT.json:5913:    "scope": "GWP1 Windows final-component no-follow path metadata, default-DACL mkdir, file/empty-dir removal, trusted-parent same-volume no-replace publication. NOT POSIX equivalence, safe source loader, directory iteration, process/project driver or full R1/self-hosting. Actual Windows NOT_RUN.",
docs/GOLDA_R1_WINDOWS_PROCESS_RECEIPT.json:16:  "native_windows_execution": "NOT_RUN (no Windows host in this sandbox); shims are CPU/Win64 emulation, not native acceptance",
docs/LINUX_HOST_API_INVENTORY.md:52:| Child process and signals | Existing `host_run`/`host_run_checked`; new `std.os.run`, `argv_append`, `current_pid`, `process_id_from_int`, `send_signal`, `ProcessId`, `ProcessStatus`, `Signal` | `run` wraps Linux x86-64 fork/execve/wait4 synchronously and reaps on successful exact-child wait; non-EINTR wait errors cannot guarantee reaping; `send_signal` is checked positive-PID `kill` with a closed signal enum. Direct fork/exec/wait and handler installation remain unavailable. Windows process implementation remains separate; OS-facing `std.os` process/signal calls reject other targets with E0902; `argv_append` and `process_id_from_int` are data-only helpers | `tests/process_runtime_tests.rs`, `tests/linux_process_stage5_tests.rs`, `tests/std_os_linux_tests.rs`; `docs/GOLDA_R1_PROCESS.md`, `docs/STD_OS_LINUX.md`; Windows receipts explicitly mark native Windows NOT_RUN | No async child/PID ownership, process groups, configurable environment, signal masks/handlers or native AArch64/RISC-V64 process runtime claim. |
docs/LINUX_HOST_API_INVENTORY.md:75:4. **Тесты — раздельные по feature и target.** Имеющиеся integration tests покрывают реальные runtime сценарии; некоторые cross-target suites подтверждают ожидаемое E0902. Native Windows executions в receipts помечены NOT_RUN, поэтому Windows эмуляция не является доказательством native parity.
```

### `grep -rn "not executed" docs/`

```text
docs/LAZY_ANALYSIS.md:130:assertions/errors in an unused deferred function are not executed. Free names
```

### `grep -rn "не исполня" docs/`

```text
docs/DESCRIPTOR_BYTE_VALIDITY.md:56:expressions. Он не исполняет и не спекулирует memory loads неактивного ADT arm.
docs/GOLDA_R0_BASELINE.md:116:| `compile_source` | O2, portable CPU; возвращает `BuildArtifact`, не исполняет binary |
docs/LINUX_HOST_API_INVENTORY.md:12:В Golda уже есть широкая Linux x86-64 host поверхность: аргументы и окружение процесса, checked file/byte I/O, bulk I/O, каталог и metadata, запуск процессов, часы, owned buffers, scheduler/I/O polling, channels и отдельные multiprocess primitives. `std.os` syscall catalog — только compile-time номера и константы; он не исполняет системные вызовы. Следовательно, следующий Linux increment должен закрывать конкретный пробел на уровне типизированного API, а не добавлять универсальный `syscall(n, ...)`.
docs/SAFETY.md:123:на ARM/RV. В текущем тестовом окружении эти архитектуры не исполнялись.
docs/SAFETY_PERFORMANCE_PLAN.md:30:минимальную корректно определённую область изменения и не исполнять всю программу
docs/TYPED_AGGREGATE_OWNER_CONTRACTS.md:56:Conditional indirect memory plans не исполняются спекулятивно с обеих ветвей.
docs/comptime-v1.md:41:В заведомо невыбранной ветке `if` при такой специализации диагностика не исполняется.
docs/comptime-v1.md:177:| `@TypeOf(expr)` | Статический тип выражения, включая refinement; выражение не исполняется |
```

