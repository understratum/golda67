# Linux syscall inventory — этап 1

Этот файл генерируется `python3 tools/linux_syscall_inventory.py`. Проверка:
`python3 tools/linux_syscall_inventory.py --check`. Ручные сопоставления — в
`PATHS` генератора и `tools/linux_syscall_decisions.py`; их нужно пересматривать
при изменениях API/backend. Все 362 x86-64 имени классифицированы явно;
автоматическое назначение статуса по умолчанию запрещено.

## Область и ограничения

Текущий scope развития Linux API — **Linux x86-64**. Существующие AArch64 и
RISC-V64 backend и результаты cross-compilation сохраняются как экспериментальные;
поддержка этих ABI в self-hosted компиляторе — отдельная будущая работа, а не
заявленная parity. Колонки других ABI оставлены для исторической инвентаризации,
обнаруженных расхождений и последующего возвращения к ним.

База — **Linux UAPI 6.1.174**, извлечённая из закреплённых upstream-файлов
в [машиночитаемый snapshot](LINUX_UAPI_6_1_174_SYSCALLS.json). Таблица
сопоставлена с `runtime/std_os_linux.gld`: 362 имени в x86-64 таблице,
по 306 имён в заголовках AArch64 и RISC-V64. Проверка исходных файлов по
SHA-256 и правила извлечения — в `tools/extract_linux_uapi_inventory.py`.
При наличии дерева исходников Linux v6.1.174 проверка воспроизводимости:
`python3 tools/extract_linux_uapi_inventory.py --check /путь/к/linux`.
Требуется C preprocessor; сеть при этой проверке не используется.

Этап 1 завершён в пределах этой фиксированной x86-64 базы: каждому имени задан
найденный путь, направление typed API или решение не предоставлять общий API.
Это инвентаризационное решение, не реализация этапов 3–9 и не доказательство
полноты исполнения, необходимое для этапа 10. Для предложений не существует
runtime-тестов до реализации; их contracts и evidence проверяются отдельно.

Номера в таблице — из UAPI, **не значения констант Golda**. Символ † помечает
строку, где константа Golda для данного ABI отсутствует или расходится с UAPI.
На текущей базе таких расхождений 13 (7 AArch64, 6 RISC-V64), плюс полностью
отсутствующая константа RISC-V `RISCV_FLUSH_ICACHE`. Golda неправильно выдаёт
`-1` для некоторых реально определённых архитектурных номеров; это обнаружено,
но на этапе инвентаризации поведение каталога не меняется. Символ `—` означает
отсутствие имени в используемом UAPI соответствующего ABI, не отсутствие
эквивалентного вызова под другим именем. Номер заголовка не гарантирует,
что syscall включён в конкретное ядро, разрешён политикой или реализован Golda.

Вне baseline: x32, compat ABI, неименованные/зарезервированные слоты и новые
версии UAPI. x86 `_sysctl` оставлен в таблице UAPI, но привязан к
`sys_ni_syscall`; остальные номера не являются доказательством выполнения.
Этап 10 должен отдельно подтвердить реальные пути, target-specific semantics,
условия ядра и подходящие runtime evidence; этот документ их не подменяет.

Источники baseline: [x86-64](https://github.com/gregkh/linux/blob/v6.1.174/arch/x86/entry/syscalls/syscall_64.tbl),
[asm-generic](https://github.com/gregkh/linux/blob/v6.1.174/include/uapi/asm-generic/unistd.h),
[RISC-V](https://github.com/gregkh/linux/blob/v6.1.174/arch/riscv/include/uapi/asm/unistd.h),
[AArch64](https://github.com/gregkh/linux/blob/v6.1.174/arch/arm64/include/uapi/asm/unistd.h).

## Как читать

* **W** — найден ограниченный callable facade/intrinsic; не полный syscall.
* **H** — найден только более высокий или специализированный путь; не обещает
  свободный вызов этого syscall и не является общим syscall wrapper.
* **I** — только внутренняя реализация/codegen, не отдельный публичный API.
* **P** — в изученных публичных facade прямого API не найдено; выбрано
  направление отдельного typed API с указанными предусловиями. Предложение не
  является реализованным API, и не обещает свободный syscall с его raw ABI.
* **D** — общий интерфейс сознательно не предоставляется в текущем scope;
  указана причина или ограниченная альтернатива. Это не вечный запрет: решение
  может быть пересмотрено после отдельного безопасного дизайна.
* **X** — только экспериментальный RISC-V ABI, вне текущего scope x86-64.
  Статус для него не является решением о поддержке self-hosted backend.
* `x86` — описанный callable/внутренний путь Linux x86-64; `pages` — typed page
  mapping на всех трёх ABI; `backend print`/`all backend` — отдельный встроенный
  путь, не перенос `std.os` facade. Для AArch64/RISC-V64 runtime page tests не
  выполнены: ELF cross-compilation не является native/emulated execution.
* Число — номер UAPI, не возможность вызвать syscall; † указывает на
  расхождение `std.os.SYS_*`. На других targets или при `—` не заявляется
  callable wrapper по этому имени.

Доказательства: **L** `tests/linux_links_tests.rs`; **C** `tests/linux_cwd_uname_tests.rs`;
**F** `tests/std_os_linux_tests.rs`, `tests/host_bulk_tests.rs`,
`tests/random_io_runtime_tests.rs`; **D** `tests/directory_runtime_tests.rs`,
`tests/publication_runtime_tests.rs`; **M** `tests/metadata_runtime_tests.rs`;
**P** `tests/process_runtime_tests.rs`, `tests/std_os_linux_tests.rs`;
**N** `tests/std_os_linux_tests.rs`; **FD** `tests/linux_fd_io_tests.rs`; **I8** `tests/linux_specialized_stage8_tests.rs`, `tests/linux_inotify_stage8_tests.rs`, `tests/linux_xattr_stage8_tests.rs`, `tests/linux_epoll_timerfd_tests.rs`; **I9** `tests/linux_getrandom_tests.rs`; **I10** `tests/linux_identity_tests.rs`; **T10** `tests/linux_alloc_time_stage10_tests.rs`; **T13** `tests/linux_vector_io_stage13_tests.rs`; **T16** `tests/linux_xattr_msg_tests.rs`; **T14** `tests/linux_paths_meta_tests.rs`, `tests/linux_process_time_stage14_tests.rs`; **Q** `tests/linux_sysinfo_sched_tests.rs`; **T** `tests/clock_runtime_tests.rs`,`tests/std_os_linux_tests.rs`; **G** `tests/page_mapping_runtime_tests.rs`;
**A** `tests/allocator_runtime_tests.rs`; **S** `src/par_threads_x86.rs`,
`src/async_scheduler_x86.rs`, `tests/scheduler_runtime_regression_tests.rs`;
**X** `src/codegen_x86_64.rs`, `tests/host_runtime_tests.rs`; **B**
`src/codegen_x86_64.rs`, `src/codegen_aarch64.rs`, `src/codegen_riscv64.rs`.
`policy` — [правила безопасных обёрток](LINUX_SAFE_WRAPPER_RULES.md);
`design` — решение этапа 1 о возможном будущем API, а не свидетельство реализации;
`UAPI` — исходный архитектурный заголовок. Это ссылки на существующие тесты/код,
не утверждение, что каждый вариант errno,
ABI или ветка была протестирована. Детальные контракты и gates см. в
[инвентаризации host API](LINUX_HOST_API_INVENTORY.md),
[правилах](LINUX_SAFE_WRAPPER_RULES.md), [std.os](STD_OS_LINUX.md) и
[page mapping](LINUX_PAGE_MAPPING_DESIGN.md).

### Проверенные поверхности

Ручное сопоставление охватывает `runtime/std_os_linux.gld` и регистрацию в
`src/std_catalog.rs`, `StdFn`/resolver в `src/stdlib.rs`,
`src/intrinsic_contracts.rs`, target gates в `src/sir_verify.rs`, исходники
`runtime/host/linux_*.gld`, x86 inline lowering в `src/codegen_x86_64.rs`,
`src/host_runtime_x86.rs` (включая `process_run` и page helpers),
`src/par_threads_x86.rs`, `src/async_scheduler_x86.rs` и channel helpers.
Последние не являются общей заменой Linux IPC. Аргументы и окружение
читаются с entry stack и сами по себе не являются отдельными syscalls.
Результат вручную привязан к семейным тестам выше. Статический поиск не
является формальным доказательством отсутствия любого скрытого пути; при
изменении backend/runtime нужно переаудировать соответствующие решения.

### Контрактные границы при выборе повторного использования

* File/path I/O: borrowed `int` FD, byte paths допускают не-UTF-8, но NUL и
  длинные пути отвергаются; read/write возвращают short count, read 0 — EOF;
  `write_all` сохраняет прогресс, close не повторяется после EINTR. Ошибки
  `std.os` — отрицательный errno в Result, но старые host API имеют собственные
  sentinel/интегральные контракты. `fstat_raw` и `getdents64` — ABI bytes.
* Process: run — синхронный fork/execve/wait4 с пустым env; успешный
  wait reaps child, при иной ошибке wait это не гарантируется;
  errno запуска отличается от статуса child. Отдельные fork/exec/wait не
  экспортируются. PID не является владельцем процесса; fd runner-а внутренние.
* Poll: EINTR возвращается, timeout не продлевается повтором; readiness не
  равнозначна успешному I/O. Clock facade поддерживает realtime/monotonic/boottime; sleep_ms использует zero-FD ppoll без повтора EINTR.
* Socket/eventfd/pidfd: буферы проверяются, ошибки ядра сохраняются; частичные
  передачи допустимы. FD закрывается явно, линейного ownership нет. Доступность
  pidfd и других вызовов зависит также от ядра/политик, не только от компилятора.
* Page mapping: opaque linear owner, ограниченный anonymous private mapping,
  смена защиты с передачей владельца и восстановление owner при ошибке unmap.
  Недеструктивные подсказки advise_pages доступны только на x86-64;
  file-backed/shared/fixed/executable mappings не предоставляются.

Ниже планы **P** — не обещание реализации или допуска произвольных аргументов:
контракты ownership, буферов, errors и test evidence ещё предстоит разработать.
Рассматривать семантические альтернативы (`open` → `openat`, `accept` →
`accept4`, `stat`/`lstat` → `fstat`/`newfstatat`) отдельно, не как полную
эквивалентность произвольных параметров syscall.

## Каталог и существующие пути

| SYS_* | x86-64 | AArch64 | RISC-V64 | Статус | Найденный путь / решение | Gate | Evidence |
|---|---:|---:|---:|---|---|---|---|
| `ACCEPT` | 43 | 202 | 202 | D | Limited higher-level alternative exists; no general raw variant; std.os.socket_accept uses accept4 with CLOEXEC; no peer sockaddr output | — | design |
| `ACCEPT4` | 288 | 242 | 242 | W | std.os.socket_accept (CLOEXEC) | x86 | N |
| `ACCESS` | 21 | — | — | W | std.os.access_bytes (raw mode closed to F_OK/R_OK/W_OK/X_OK, real-uid kernel semantics) | x86 | T14 |
| `ACCT` | 163 | 89 | 89 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `ADD_KEY` | 248 | 217 | 217 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `ADJTIMEX` | 159 | 171 | 171 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `AFS_SYSCALL` | 183 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `ALARM` | 37 | — | — | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `ARCH_PRCTL` | 158 | — | — | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `BIND` | 49 | 200 | 200 | W | std.os.socket_bind_ipv4/socket_bind_ipv6 | x86 | N |
| `BPF` | 321 | 280 | 280 | D | Нет общего API: verifier, privileges и typed memory policy | — | policy |
| `BRK` | 12 | 214 | 214 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `CAPGET` | 125 | 90 | 90 | W | std.os.capget (version 3, 64 capabilities, EINTR retry) | x86 | Q |
| `CAPSET` | 126 | 91 | 91 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `CHDIR` | 80 | 49 | 49 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `CHMOD` | 90 | — | — | H | std.fs.host_chmod | x86 | P |
| `CHOWN` | 92 | — | — | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `CHROOT` | 161 | 51 | 51 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `CLOCK_ADJTIME` | 305 | 266 | 266 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `CLOCK_GETRES` | 229 | 114 | 114 | W | std.os.clock_getres (closed Clock set Realtime/Monotonic/Boottime; EINTR retried) | x86 | T10 |
| `CLOCK_GETTIME` | 228 | 113 | 113 | W | std.os.clock_gettime (realtime/monotonic/boottime); std.time.host_clock_read; clock_ns | x86 facade; other backend paths separate | T,B |
| `CLOCK_NANOSLEEP` | 230 | 115 | 115 | W | std.os.clock_nanosleep (relative only, ns>=0; EINTR surfaced without retry) | x86 | T10 |
| `CLOCK_SETTIME` | 227 | 112 | 112 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `CLONE` | 56 | 220 | 220 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `CLONE3` | 435 | 435† | 435† | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `CLOSE` | 3 | 57 | 57 | W | std.os.close/socket_close/eventfd_close/pidfd_close/memfd_close/inotify_close; host_close; process cleanup | x86 | F,P,N,I8 |
| `CLOSE_RANGE` | 436 | 436 | 436 | I | process runner sets CLOEXEC | x86 | P |
| `CONNECT` | 42 | 203 | 203 | W | std.os.socket_connect_ipv4/socket_connect_ipv6/socket_disconnect | x86 | N |
| `COPY_FILE_RANGE` | 326 | 285 | 285 | W | std.os.copy_file_range (both offsets private, flags=0, short count = Ok(n)) | x86 | T10 |
| `CREAT` | 85 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.os.open_bytes(CreateTruncate) uses openat; modes are restricted | — | design |
| `CREATE_MODULE` | 174 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `DELETE_MODULE` | 176 | 106 | 106 | D | Нет общего API: управление модулями ядра | — | policy |
| `DUP` | 32 | 23 | 23 | H | std.os.dup_cloexec uses fcntl F_DUPFD_CLOEXEC, not dup | x86 | FD |
| `DUP2` | 33 | — | — | I | process runner stdio setup | x86 | P |
| `DUP3` | 292 | 24 | 24 | W | std.os.dup3_cloexec (fixed O_CLOEXEC) | x86 | FD |
| `EPOLL_CREATE` | 213 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement); Legacy epoll_create(2); std.os.epoll_open uses epoll_create1 with CLOEXEC instead | — | design |
| `EPOLL_CREATE1` | 291 | 20 | 20 | W | std.os.epoll_open (epoll handle, CLOEXEC) | x86 | I8 |
| `EPOLL_CTL` | 233 | 21 | 21 | W | std.os.epoll_add/epoll_modify/epoll_remove (typed interest) | x86 | I8 |
| `EPOLL_CTL_OLD` | 214 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `EPOLL_PWAIT` | 281 | 22 | 22 | W | std.os.epoll_pwait (typed signal mask) | x86 | I8 |
| `EPOLL_PWAIT2` | 441 | 441 | 441 | W | std.os.epoll_pwait2 (Epoll handle, typed packed mask, timeout_ns -1=inf, blocked signals; ENOSYS surfaced, no fallback) | x86 | T10 |
| `EPOLL_WAIT` | 232 | — | — | W | std.os.epoll_wait (private packed event buffer) | x86 | I8 |
| `EPOLL_WAIT_OLD` | 215 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `EVENTFD` | 284 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.os.eventfd_open uses eventfd2 with CLOEXEC; blocking and nonblocking modes | — | design |
| `EVENTFD2` | 290 | 19 | 19 | W | std.os.eventfd_open/open_nonblocking (counter/semaphore) | x86 | N |
| `EXECVE` | 59 | 221 | 221 | H | std.os.run (empty environment) | x86 | P |
| `EXECVEAT` | 322 | 281 | 281 | H | std.os.run_at (dirfd-relative synchronous runner over execveat with AT_EMPTY_PATH fallback; closed stdin/stdout/stderr words, empty environment, same status decoding as run) | x86 | T14 |
| `EXIT` | 60 | 93 | 93 | D | Thread exit or thread-directed legacy signal lacks a safe thread lifecycle contract | — | design |
| `EXIT_GROUP` | 231 | 94 | 94 | H | exit intrinsic and backend termination; process runner failure | all backend | P,B |
| `FACCESSAT` | 269 | 48 | 48 | W | std.os.faccessat_bytes (typed DirFd, mode closed, flags closed to AT_EACCESS/AT_SYMLINK_NOFOLLOW/AT_EMPTY_PATH) | x86 | T14 |
| `FACCESSAT2` | 439 | 439 | 439 | W | std.os.faccessat2_bytes (same closed mode/flags as faccessat; kernel evaluates the flag word) | x86 | T14 |
| `FADVISE64` | 221 | 223 | 223 | W | std.os.fadvise64 (Fadvise Normal/Random/Sequential/WillNeed/DontNeed/NoReuse closed to 0..5; length 0 = to EOF) | x86 | T10 |
| `FALLOCATE` | 285 | 47 | 47 | W | std.os.fallocate (FallocateFlags keep_size/punch_hole/collapse_range/zero_range/insert_range closed to kernel bits; punch requires keep_size; kinds>1 -> -EINVAL) | x86 | T10 |
| `FANOTIFY_INIT` | 300 | 262 | 262 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `FANOTIFY_MARK` | 301 | 263 | 263 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `FCHDIR` | 81 | 50 | 50 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `FCHMOD` | 91 | 52 | 52 | W | std.os.fchmod (raw mode closed to 0..=0o7777, borrowed descriptor) | x86 | T14 |
| `FCHMODAT` | 268 | 53 | 53 | W | std.os.fchmodat_bytes (path-based mode change over typed DirFd; flags closed to AT_SYMLINK_NOFOLLOW) | x86 | T14 |
| `FCHOWN` | 93 | 55 | 55 | W | std.os.fchown (-1 keeps uid/gid, otherwise 0..0xFFFFFFFF; EPERM/ESRCH surface) | x86 | T14 |
| `FCHOWNAT` | 260 | 54 | 54 | W | std.os.fchownat_bytes (path ownership over typed DirFd; flags closed to AT_SYMLINK_NOFOLLOW/AT_EMPTY_PATH) | x86 | T14 |
| `FCNTL` | 72 | 25 | 25 | W | std.os.dup_cloexec, memfd_seals/memfd_add_seal, socket_nonblocking/eventfd_nonblocking; process runner validates/duplicates descriptors | x86 | P,N,I8,FD |
| `FDATASYNC` | 75 | 83 | 83 | W | std.os.fdatasync | x86 | FD |
| `FGETXATTR` | 193 | 10 | 10 | W | std.os.xattr_get (user namespace, bounded buffer) | x86 | I8 |
| `FINIT_MODULE` | 313 | 273 | 273 | D | Нет общего API: управление модулями ядра | — | policy |
| `FLISTXATTR` | 196 | 13 | 13 | W | std.os.xattr_list (bounded buffer) | x86 | I8 |
| `FLOCK` | 73 | 32 | 32 | W | std.os.flock (FlockMode shared/exclusive/unlock exactly one + nonblocking; LOCK_NB=4) | x86 | T10 |
| `FORK` | 57 | — | — | H | std.os.run; scheduler fork | x86 | P,S |
| `FREMOVEXATTR` | 199 | 16 | 16 | W | std.os.xattr_remove (user namespace) | x86 | I8 |
| `FSCONFIG` | 431 | 431 | 431 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `FSETXATTR` | 190 | 7 | 7 | W | std.os.xattr_set (user namespace, closed flags) | x86 | I8 |
| `FSMOUNT` | 432 | 432 | 432 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `FSOPEN` | 430 | 430 | 430 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `FSPICK` | 433 | 433 | 433 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `FSTAT` | 5 | 80† | 80† | W | std.os.fstat_raw; std.fs.host_fstat | x86 | F,M |
| `FSTATFS` | 138 | 44 | 44 | W | std.os.fstatfs (typed Statfs from a borrowed descriptor, fd range-checked) | x86 | T14 |
| `FSYNC` | 74 | 82 | 82 | W | std.os.fsync | x86 | FD |
| `FTRUNCATE` | 77 | 46 | 46 | W | std.os.truncate/memfd_set_len; std.fs.host_truncate | x86 | F |
| `FUTEX` | 202 | 98 | 98 | W | std.mem.futex_wake (mapped-slot u32 owner pins the address; count <0 or >INT_MAX -> -EINVAL; wake 0 = 0) | x86 | T14 |
| `FUTEX_WAITV` | 449 | 449 | 449 | W | std.mem.futex_waitv (single entry, private FUTEX_32 waiter; val must pack u32, offset %4 and off+4<=capacity else -EINVAL; count <0 or >INT_MAX -> -EINVAL; val mismatch -> -EAGAIN; timeout -> -ETIMEDOUT) | x86 | T14 |
| `FUTIMESAT` | 261 | — | — | W | std.os.futimesat (dirfd closed to -100 or [0,INT_MAX], private timeval[2], EINTR restart) | x86 | T14 |
| `GETCPU` | 309 | 168 | 168 | W | std.os.getcpu (CpuLocation, tcache=NULL, EINTR retry) | x86 | Q |
| `GETCWD` | 79 | 17 | 17 | W | std.os.getcwd_bytes (capacity2..4096, NUL-terminated path, EINTR retry) | x86 | C |
| `GETDENTS` | 78 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.os.read_dir uses getdents64 and returns x86-64 ABI bytes | — | design |
| `GETDENTS64` | 217 | 61 | 61 | W | std.os.read_dir; std.fs.host_read_dir | x86 | F,D |
| `GETEGID` | 108 | 177 | 177 | W | std.os.getegid (closed effective-group query, plain non-negative int) | x86 | I10 |
| `GETEUID` | 107 | 175 | 175 | W | std.os.geteuid (closed effective-identity query, plain non-negative int) | x86 | I10 |
| `GETGID` | 104 | 176 | 176 | W | std.os.getgid (closed group query, plain non-negative int) | x86 | I10 |
| `GETGROUPS` | 115 | 158 | 158 | W | std.os.getgroups fill plus getgroups_count query (slot-vs-capacity checked) | x86 | I10 |
| `GETITIMER` | 36 | 102 | 102 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `GETPEERNAME` | 52 | 205 | 205 | W | std.os.socket_peer_ipv4/socket_peer_ipv6 | x86 | N |
| `GETPGID` | 121 | 155 | 155 | W | std.os.getpgid (Result; pid outside 0..=INT_MAX rejected locally, no syscall; raw helper enforces the same window; kernel ESRCH surfaced) | x86 | I10 |
| `GETPGRP` | 111 | — | — | W | std.os.getpgrp (caller process group as plain int) | x86 | I10 |
| `GETPID` | 39 | 172 | 172 | W | std.os.current_pid; getpid intrinsic | x86 | P,X |
| `GETPMSG` | 181 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `GETPPID` | 110 | 173 | 173 | W | std.os.getppid (plain int; parent pid in caller PID namespace, 0 only if parent outside the namespace; same-namespace orphan gets reaper pid, normally 1) | x86 | I10 |
| `GETPRIORITY` | 140 | 141 | 141 | W | std.os.getpriority (PriorityWhich closed set, nice = 20 - raw, EINTR retry) | x86 | Q |
| `GETRANDOM` | 318 | 278 | 278 | W | std.os.getrandom (typed GetrandomFlags, partial-result contract) | x86 | I9 |
| `GETRESGID` | 120 | 150 | 150 | W | std.os.getresgid (Result of ResIds triplet from a private 12-byte buffer) | x86 | I10 |
| `GETRESUID` | 118 | 148 | 148 | W | std.os.getresuid (Result of ResIds triplet from a private 12-byte buffer) | x86 | I10 |
| `GETRLIMIT` | 97 | 163† | 163† | W | std.os.getrlimit (Result of Rlimit via prlimit64 read; the setter lives in the separate SETRLIMIT row) | x86 | I10 |
| `GETRUSAGE` | 98 | 165 | 165 | W | std.os.getrusage (Result of Rusage; RUSAGE_SELF only, 144-byte kernel record) | x86 | I10 |
| `GETSID` | 124 | 156 | 156 | W | std.os.getsid (Result; pid outside 0..=INT_MAX rejected locally, no syscall; raw helper enforces the same window; kernel ESRCH surfaced) | x86 | I10 |
| `GETSOCKNAME` | 51 | 204 | 204 | W | std.os.socket_local_ipv4/socket_local_ipv6 | x86 | N |
| `GETSOCKOPT` | 55 | 209 | 209 | W | std.os.socket_error (SO_ERROR) | x86 | N |
| `GETTID` | 186 | 178 | 178 | W | std.os.gettid (calling thread id; numeric id proves no ownership or liveness) | x86 | I10 |
| `GETTIMEOFDAY` | 96 | 169 | 169 | D | Legacy time interface: prefer typed clock and wait operations | — | design |
| `GETUID` | 102 | 174 | 174 | W | std.os.getuid (closed identity query, plain non-negative int) | x86 | I10 |
| `GETXATTR` | 191 | 8 | 8 | W | std.os.xattr_path_get (user.* name revalidated, private NUL-terminated path copy, bounded output <=65536, size-0 query, EINTR retried) | x86 | T16 |
| `GET_KERNEL_SYMS` | 177 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `GET_MEMPOLICY` | 239 | 236 | 236 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `GET_ROBUST_LIST` | 274 | 100 | 100 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `GET_THREAD_AREA` | 211 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `INIT_MODULE` | 175 | 105 | 105 | D | Нет общего API: управление модулями ядра | — | policy |
| `INOTIFY_ADD_WATCH` | 254 | 27 | 27 | W | std.os.inotify_add (bounded path and event masks) | x86 | I8 |
| `INOTIFY_INIT` | 253 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement); std.os.inotify_open uses inotify_init1 with CLOEXEC and NONBLOCK | — | design |
| `INOTIFY_INIT1` | 294 | 26 | 26 | W | std.os.inotify_open (nonblocking and CLOEXEC) | x86 | I8 |
| `INOTIFY_RM_WATCH` | 255 | 28 | 28 | W | std.os.inotify_remove | x86 | I8 |
| `IOCTL` | 16 | 29 | 29 | D | Нет общего API: device-specific layout и request encoding | — | policy |
| `IOPERM` | 173 | — | — | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `IOPL` | 172 | — | — | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `IOPRIO_GET` | 252 | 31 | 31 | W | std.os.ioprio_get (IoPrioWhich/IoPrioClass closed sets, packed decode, EINTR retry) | x86 | Q |
| `IOPRIO_SET` | 251 | 30 | 30 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `IO_CANCEL` | 210 | 3 | 3 | D | Legacy kernel AIO needs a separate asynchronous lifetime and cancellation design | — | design |
| `IO_DESTROY` | 207 | 1 | 1 | D | Legacy kernel AIO needs a separate asynchronous lifetime and cancellation design | — | design |
| `IO_GETEVENTS` | 208 | 4 | 4 | D | Legacy kernel AIO needs a separate asynchronous lifetime and cancellation design | — | design |
| `IO_PGETEVENTS` | 333 | 292 | 292 | D | Legacy kernel AIO needs a separate asynchronous lifetime and cancellation design | — | design |
| `IO_SETUP` | 206 | 0 | 0 | D | Legacy kernel AIO needs a separate asynchronous lifetime and cancellation design; No wrapper: legacy kernel AIO requires separate buffer lifetime and cancellation design | — | design |
| `IO_SUBMIT` | 209 | 2 | 2 | D | Legacy kernel AIO needs a separate asynchronous lifetime and cancellation design | — | design |
| `IO_URING_ENTER` | 426 | 426 | 426 | D | Нет общего API: shared rings и ownership | — | policy |
| `IO_URING_REGISTER` | 427 | 427 | 427 | D | Нет общего API: registered resources и ownership | — | policy |
| `IO_URING_SETUP` | 425 | 425 | 425 | D | Нет общего API: shared rings и ownership | — | policy |
| `KCMP` | 312 | 272 | 272 | D | Process identity comparison requires permissions and cross-process ownership design | — | design |
| `KEXEC_FILE_LOAD` | 320 | 294 | 294 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `KEXEC_LOAD` | 246 | 104 | 104 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `KEYCTL` | 250 | 219 | 219 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `KILL` | 62 | 129 | 129 | W | std.os.send_signal (closed signal set) | x86 | P |
| `LANDLOCK_ADD_RULE` | 445 | 445 | 445 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `LANDLOCK_CREATE_RULESET` | 444 | 444 | 444 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `LANDLOCK_RESTRICT_SELF` | 446 | 446 | 446 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `LCHOWN` | 94 | — | — | W | std.os.lchown_bytes (ownership change without following the final symlink) | x86 | T14 |
| `LGETXATTR` | 192 | 9 | 9 | W | std.os.xattr_lpath_get (link itself; same bounds and EINTR policy as xattr_path_get) | x86 | T16 |
| `LINK` | 86 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.os.link_bytes/linkat_bytes provide the checked path subset via linkat with AT_FDCWD; no direct link syscall | — | design |
| `LINKAT` | 265 | 37 | 37 | W | std.os.link_bytes/linkat_bytes; typed DirFd and LinkFollow, raw flags closed to {0, AT_SYMLINK_FOLLOW} | x86 | L |
| `LISTEN` | 50 | 201 | 201 | W | std.os.socket_listen | x86 | N |
| `LISTXATTR` | 194 | 11 | 11 | W | std.os.xattr_path_list (bounded output <=65536, size-0 query, EINTR retried) | x86 | T16 |
| `LLISTXATTR` | 195 | 12 | 12 | W | std.os.xattr_lpath_list (link itself; bounded output, size-0 query, EINTR retried) | x86 | T16 |
| `LOOKUP_DCOOKIE` | 212 | 18 | 18 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `LREMOVEXATTR` | 198 | 15 | 15 | W | std.os.xattr_lpath_remove (link itself; never retried) | x86 | T16 |
| `LSEEK` | 8 | 62 | 62 | W | std.os.seek/memfd_seek; std.fs.host_seek; file_size | x86 | F,X |
| `LSETXATTR` | 189 | 6 | 6 | W | std.os.xattr_lpath_set (link itself; closed mode flags; never retried) | x86 | T16 |
| `LSTAT` | 6 | — | — | W | std.os.lstat_bytes (typed Statx via AT_SYMLINK_NOFOLLOW; raw lstat_raw unchanged) | x86 | T14 |
| `MADVISE` | 28 | 233 | 233 | W | std.mem.advise_pages (Normal/Random/Sequential only) | x86 | G |
| `MBIND` | 237 | 235 | 235 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MEMBARRIER` | 324 | 283 | 283 | W | std.os.membarrier (MembarrierCmd closed enum 0..10, flags pinned to 0, Query returns the mask verbatim) | x86 | T16 |
| `MEMFD_CREATE` | 319 | 279 | 279 | W | std.os.memfd_open (fixed CLOEXEC and ALLOW_SEALING) | x86 | I8 |
| `MEMFD_SECRET` | 447 | 447† | 447† | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MIGRATE_PAGES` | 256 | 238 | 238 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MINCORE` | 27 | 232 | 232 | W | std.mem.mincore (bounded residency vector, copy-out only on success, EINTR retried) | x86 | T13 |
| `MKDIR` | 83 | — | — | W | std.os.mkdir_bytes; std.fs.host_mkdir | x86 | D,F |
| `MKDIRAT` | 258 | 34 | 34 | W | std.os.mkdirat_bytes (dirfd variant of mkdir_bytes; mode closed to 0..=0o7777) | x86 | T14 |
| `MKNOD` | 133 | — | — | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MKNODAT` | 259 | 33 | 33 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MLOCK` | 149 | 228 | 228 | W | std.mem.mlock (page-aligned range inside mapping; EPERM/ENOMEM surface as-is, no retry) | x86 | T13 |
| `MLOCK2` | 325 | 284 | 284 | W | std.mem.mlock2 (onfault bool forwards MLOCK_ONFAULT; page-aligned range inside the logical mapping; kernel errors surface as-is) | x86 | T16 |
| `MLOCKALL` | 151 | 230 | 230 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MMAP` | 9 | 222 | 222 | W | std.mem.map_pages; owned buffers; scheduler shared mapping | pages + x86 others | G,A,S |
| `MODIFY_LDT` | 154 | — | — | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MOUNT` | 165 | 40 | 40 | D | Нет общего API: privileges, namespaces и platform policy | — | policy |
| `MOUNT_SETATTR` | 442 | 442 | 442 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MOVE_MOUNT` | 429 | 429 | 429 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MOVE_PAGES` | 279 | 239 | 239 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MPROTECT` | 10 | 226 | 226 | W | std.mem.protect_pages | pages | G |
| `MQ_GETSETATTR` | 245 | 185 | 185 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MQ_NOTIFY` | 244 | 184 | 184 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MQ_OPEN` | 240 | 180 | 180 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MQ_TIMEDRECEIVE` | 243 | 183 | 183 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MQ_TIMEDSEND` | 242 | 182 | 182 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MQ_UNLINK` | 241 | 181 | 181 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MREMAP` | 25 | 216 | 216 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `MSGCTL` | 71 | 187 | 187 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MSGGET` | 68 | 186 | 186 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MSGRCV` | 70 | 188 | 188 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MSGSND` | 69 | 189 | 189 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `MSYNC` | 26 | 227 | 227 | W | std.mem.msync (MsSync Sync/Async/Invalidate closed to 4/1/2; page-aligned range inside the logical mapping, else local -EINVAL) | x86 | T13 |
| `MUNLOCK` | 150 | 229 | 229 | W | std.mem.munlock (page-aligned range inside mapping; EPERM/ENOMEM surface as-is, no retry) | x86 | T13 |
| `MUNLOCKALL` | 152 | 231 | 231 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `MUNMAP` | 11 | 215 | 215 | W | std.mem.unmap_pages; owned buffer cleanup | pages + x86 buffers | G,A |
| `NAME_TO_HANDLE_AT` | 303 | 264 | 264 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `NANOSLEEP` | 35 | 101 | 101 | W | std.os.nanosleep (relative timeout ns>=0; ns==0 returns Ok(0) without a syscall; EINTR surfaced without retry, distinct from clock_nanosleep) | x86 | T16 |
| `NEWFSTATAT` | 262 | 79† | 79† | W | std.os.stat_bytes/lstat_bytes (typed Statx from struct stat); std.os.lstat_raw and std.fs.host_lstat keep their own rows | x86 | M,T14 |
| `NFSSERVCTL` | 180 | 42 | 42 | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `OPEN` | 2 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.os.open_bytes uses openat with a closed OpenMode set | — | design |
| `OPENAT` | 257 | 56 | 56 | W | std.os.open_bytes/open_dir_bytes/create_new_bytes; std.fs.host_open/open_dir/create_new; file probes | x86 | F,D,X |
| `OPENAT2` | 437 | 437 | 437 | W | std.os.openat2 (flags closed to 0/0x41/0x241, perm <=0777, resolve closed to BENEATH|NO_MAGICLINKS|NO_SYMLINKS|NO_XDEV|IN_ROOT=0x2F; private open_how record) | x86 | T14 |
| `OPEN_BY_HANDLE_AT` | 304 | 265 | 265 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `OPEN_TREE` | 428 | 428 | 428 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `PAUSE` | 34 | — | — | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `PERF_EVENT_OPEN` | 298 | 241 | 241 | D | Нет общего API: perf-specific ABI и permissions | — | policy |
| `PERSONALITY` | 135 | 92 | 92 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `PIDFD_GETFD` | 438 | 438 | 438 | W | std.os.pidfd_getfd (pidfd and target closed to [0,INT_MAX], flags hard-wired 0; EPERM surfaces without creating a descriptor) | x86 | T14 |
| `PIDFD_OPEN` | 434 | 434 | 434 | W | std.os.pidfd_open (kernel-dependent) | x86 | N |
| `PIDFD_SEND_SIGNAL` | 424 | 424 | 424 | W | std.os.pidfd_send_signal | x86 | N |
| `PIPE` | 22 | — | — | H | std.os.pipe uses pipe2 (fixed CLOEXEC) | x86 | FD |
| `PIPE2` | 293 | 59 | 59 | W | std.os.pipe (CLOEXEC, optional NONBLOCK); process runner | x86 | FD,P |
| `PIVOT_ROOT` | 155 | 41 | 41 | D | Нет общего API: privileges и process-wide state | — | policy |
| `PKEY_ALLOC` | 330 | 289 | 289 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `PKEY_FREE` | 331 | 290 | 290 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `PKEY_MPROTECT` | 329 | 288 | 288 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `POLL` | 7 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.os.poll_one/poll_many use ppoll; at most 64 descriptors | — | design |
| `PPOLL` | 271 | 73 | 73 | W | std.os.sleep_ms/poll_one/poll_many; scheduler io_poll | x86 | T,S |
| `PRCTL` | 157 | 167 | 167 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `PREAD64` | 17 | 67 | 67 | W | std.os.pread, checked byte slice | x86 | FD |
| `PREADV` | 295 | 69 | 69 | W | std.os.preadv (two bounded slices, file offset by value so fd position is unchanged; EINTR retried) | x86 | T13 |
| `PREADV2` | 327 | 286 | 286 | W | std.os.preadv2 (preadv + RwFlags dsync/sync/nowait closed to 2/4/8; EINTR retried) | x86 | T13 |
| `PRLIMIT64` | 302 | 261 | 261 | W | std.os.getrlimit read half: pid0, new_limit hard-wired NULL, 16-byte record | x86 | I10 |
| `PROCESS_MADVISE` | 440 | 440 | 440 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `PROCESS_MRELEASE` | 448 | 448 | 448 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `PROCESS_VM_READV` | 310 | 270 | 270 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `PROCESS_VM_WRITEV` | 311 | 271 | 271 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `PSELECT6` | 270 | 72 | 72 | P | Readiness: bounded descriptor sets, signal-mask and timeout ownership | — | design |
| `PTRACE` | 101 | 117 | 117 | D | Нет общего API: управление и память другого процесса | — | policy |
| `PUTPMSG` | 182 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `PWRITE64` | 18 | 68 | 68 | W | std.os.pwrite, checked byte slice | x86 | FD |
| `PWRITEV` | 296 | 70 | 70 | W | std.os.pwritev (two bounded slices, file offset by value so fd position is unchanged; short write = Ok(n)) | x86 | T13 |
| `PWRITEV2` | 328 | 287 | 287 | W | std.os.pwritev2 (pwritev + RwFlags closed subset dsync/sync/nowait) | x86 | T13 |
| `QUERY_MODULE` | 178 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `QUOTACTL` | 179 | 60 | 60 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `QUOTACTL_FD` | 443 | 443 | 443 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `READ` | 0 | 63 | 63 | W | std.os.read_some/memfd_read/inotify_read; std.fs.host_read; eventfd_read; process pipe | x86 | F,P,N,I8 |
| `READAHEAD` | 187 | 213 | 213 | W | std.os.readahead (fd/offset/count closed to non-negative words; no position move and no byte transfer; EINTR surfaces as-is) | x86 | T14 |
| `READLINK` | 89 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.os.readlink_bytes/readlinkat_bytes provide the checked path subset via readlinkat with AT_FDCWD; no direct readlink syscall | — | design |
| `READLINKAT` | 267 | 78 | 78 | W | std.os.readlink_bytes/readlinkat_bytes; bounded output, no NUL, Fd-branch dirfd check, empty path -ENOENT | x86 | L |
| `READV` | 19 | 65 | 65 | W | std.os.readv2, exactly two checked byte slices | x86 | FD |
| `REBOOT` | 169 | 142 | 142 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `RECVFROM` | 45 | 207 | 207 | W | std.os.socket_recv/socket_recv_from_ipv4/socket_recv_from_ipv6 | x86 | N |
| `RECVMMSG` | 299 | 243 | 243 | W | std.os.socket_recvmmsg (two messages, one iovec each, MmsgRead lengths shape-checked, no ancillary data and no timeout; without DONTWAIT it waits for both messages) | x86 | T16 |
| `RECVMSG` | 47 | 212 | 212 | W | std.os.socket_recvmsg (two iovecs on private msghdr, RecvMsgFlags closed subset, no ancillary data, short count = Ok(n), EINTR retried) | x86 | T16 |
| `REMAP_FILE_PAGES` | 216 | 234 | 234 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `REMOVEXATTR` | 197 | 14 | 14 | W | std.os.xattr_path_remove (user.* name; mutation never retried) | x86 | T16 |
| `RENAME` | 82 | — | — | H | std.fs.host_rename | x86 | D |
| `RENAMEAT` | 264 | 38† | — | D | Limited higher-level alternative exists; no general raw variant; std.fs.rename provides a path-based subset, not arbitrary dirfds | — | design |
| `RENAMEAT2` | 316 | 276 | 276 | W | std.os.rename_new_bytes; std.fs.host_rename_new (RENAME_NOREPLACE) | x86 | D,F |
| `REQUEST_KEY` | 249 | 218 | 218 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `RESTART_SYSCALL` | 219 | 128 | 128 | D | Kernel-internal restart protocol, not a general application API | — | design |
| `RISCV_FLUSH_ICACHE` | — | — | 259† | X | Экспериментальный ABI: отдельное решение при поддержке RISC-V64 | — | UAPI |
| `RMDIR` | 84 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.fs.remove supports directory removal via unlinkat | — | design |
| `RSEQ` | 334 | 293 | 293 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `RT_SIGACTION` | 13 | 134 | 134 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `RT_SIGPENDING` | 127 | 136 | 136 | P | Signal operations: typed masks/process identity and async-signal safety | — | design |
| `RT_SIGPROCMASK` | 14 | 135 | 135 | P | Signal operations: typed masks/process identity and async-signal safety | — | design |
| `RT_SIGQUEUEINFO` | 129 | 138 | 138 | P | Signal operations: typed masks/process identity and async-signal safety | — | design |
| `RT_SIGRETURN` | 15 | 139 | 139 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `RT_SIGSUSPEND` | 130 | 133 | 133 | P | Signal operations: typed masks/process identity and async-signal safety | — | design |
| `RT_SIGTIMEDWAIT` | 128 | 137 | 137 | P | Signal operations: typed masks/process identity and async-signal safety | — | design |
| `RT_TGSIGQUEUEINFO` | 297 | 240 | 240 | P | Signal operations: typed masks/process identity and async-signal safety | — | design |
| `SCHED_GETAFFINITY` | 204 | 123 | 123 | I | scheduler worker count | x86 | S |
| `SCHED_GETATTR` | 315 | 275 | 275 | W | std.os.sched_getattr (56-byte request flags=0; sign-extended i32 nice; returned SCHED_FLAG_ALL flags accepted, unknown bits -EIO; reported size 48..56; EINTR retry) | x86 | Q |
| `SCHED_GETPARAM` | 143 | 121 | 121 | W | std.os.sched_getparam (4-byte priority record, private staging, EINTR retry) | x86 | Q |
| `SCHED_GETSCHEDULER` | 145 | 120 | 120 | W | std.os.sched_getscheduler (SchedPolicy closed set, reset_on_fork int 0/1, EINTR retry) | x86 | Q |
| `SCHED_GET_PRIORITY_MAX` | 146 | 125 | 125 | W | std.os.sched_get_priority_max (SchedPolicy closed set, EINTR retry) | x86 | Q |
| `SCHED_GET_PRIORITY_MIN` | 147 | 126 | 126 | W | std.os.sched_get_priority_min (SchedPolicy closed set, EINTR retry) | x86 | Q |
| `SCHED_RR_GET_INTERVAL` | 148 | 127 | 127 | W | std.os.sched_rr_get_interval (validated Timespec, EINTR retry) | x86 | Q |
| `SCHED_SETAFFINITY` | 203 | 122 | 122 | P | Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented) | — | design |
| `SCHED_SETATTR` | 314 | 274 | 274 | P | Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented) | — | design |
| `SCHED_SETPARAM` | 142 | 118 | 118 | P | Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented) | — | design |
| `SCHED_SETSCHEDULER` | 144 | 119 | 119 | P | Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented) | — | design |
| `SCHED_YIELD` | 24 | 124 | 124 | P | Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented) | — | design |
| `SECCOMP` | 317 | 277 | 277 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SECURITY` | 185 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `SELECT` | 23 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.os.poll_many is a bounded readiness alternative, not select semantics | — | design |
| `SEMCTL` | 66 | 191 | 191 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `SEMGET` | 64 | 190 | 190 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `SEMOP` | 65 | 193 | 193 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `SEMTIMEDOP` | 220 | 192 | 192 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `SENDFILE` | 40 | 71 | 71 | W | std.os.sendfile (private input offset; input position untouched, seekable output position advances, short count = Ok(n)) | x86 | T10 |
| `SENDMMSG` | 307 | 269 | 269 | W | std.os.socket_sendmmsg (two messages with one iovec each on private mmsghdrs, closed flags, short batch = Ok(n)) | x86 | T16 |
| `SENDMSG` | 46 | 211 | 211 | W | std.os.socket_sendmsg (two iovecs on private msghdr, msg_name=NULL, SendMsgFlags closed subset with NOSIGNAL bit, short count = Ok(n), EINTR retried) | x86 | T16 |
| `SENDTO` | 44 | 206 | 206 | W | std.os.socket_send/socket_send_all/socket_send_to_ipv4/socket_send_to_ipv6 (MSG_NOSIGNAL) | x86 | N |
| `SETDOMAINNAME` | 171 | 162 | 162 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETFSGID` | 123 | 152 | 152 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETFSUID` | 122 | 151 | 151 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETGID` | 106 | 144 | 144 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETGROUPS` | 116 | 159 | 159 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETHOSTNAME` | 170 | 161 | 161 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETITIMER` | 38 | 103 | 103 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `SETNS` | 308 | 268 | 268 | D | Нет общего API: namespaces и process-wide state | — | policy |
| `SETPGID` | 109 | 154 | 154 | W | std.os.setpgid (both words closed to [0,INT_MAX] before the syscall; EPERM/ESRCH surface unchanged) | x86 | T14 |
| `SETPRIORITY` | 141 | 140 | 140 | W | std.os.setpriority (same closed PriorityWhich set as getpriority; who window checked; kernel range enforcement) | x86 | T14 |
| `SETREGID` | 114 | 143 | 143 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETRESGID` | 119 | 149 | 149 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETRESUID` | 117 | 147 | 147 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETREUID` | 113 | 145 | 145 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETRLIMIT` | 160 | 164† | 164† | W | std.os.setrlimit (same closed RlimitKind mapping as getrlimit; kernel enforces soft<=hard; EPERM surfaces as-is) | x86 | T14 |
| `SETSID` | 112 | 157 | 157 | W | std.os.setsid (returns the new session id; EPERM when the caller already leads a process group) | x86 | T14 |
| `SETSOCKOPT` | 54 | 208 | 208 | W | std.os.socket_option/socket_extra_option/socket_timeout/socket_ip_option/socket_multicast_ipv4/socket_multicast_ipv6/socket_multicast_interface_ipv4/socket_multicast_interface_ipv6 | x86 | N |
| `SETTIMEOFDAY` | 164 | 170 | 170 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETUID` | 105 | 146 | 146 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SETXATTR` | 188 | 5 | 5 | W | std.os.xattr_path_set (XattrSetMode Upsert/Create/Replace closed to 0/1/2; mutation never retried) | x86 | T16 |
| `SET_MEMPOLICY` | 238 | 237 | 237 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SET_MEMPOLICY_HOME_NODE` | 450 | 450 | 450 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SET_ROBUST_LIST` | 273 | 99 | 99 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `SET_THREAD_AREA` | 205 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `SET_TID_ADDRESS` | 218 | 96 | 96 | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `SHMAT` | 30 | 196 | 196 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `SHMCTL` | 31 | 195 | 195 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `SHMDT` | 67 | 197 | 197 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `SHMGET` | 29 | 194 | 194 | D | POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design | — | design |
| `SHUTDOWN` | 48 | 210 | 210 | W | std.os.socket_shutdown (closed direction) | x86 | N |
| `SIGALTSTACK` | 131 | 132 | 132 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `SIGNALFD` | 282 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement); No wrapper; prefer future CLOEXEC signalfd4 design | — | design |
| `SIGNALFD4` | 289 | 74 | 74 | P | Signal operations: typed masks/process identity and async-signal safety | — | design |
| `SOCKET` | 41 | 198 | 198 | W | std.os.socket_open/socket_open_ipv6 (IPv4/IPv6 stream/datagram) | x86 | N |
| `SOCKETPAIR` | 53 | 199 | 199 | W | std.os.socket_pair (Unix stream) | x86 | N |
| `SPLICE` | 275 | 76 | 76 | W | std.os.splice (SpliceOff Advance/At explicit input offset; output advances, input never does with At; SpliceFlags 1/2/4; no EINTR restart) | x86 | T13 |
| `STAT` | 4 | — | — | W | std.os.stat_bytes (typed Statx from newfstatat(AT_FDCWD); follows the final symlink) | x86 | T14 |
| `STATFS` | 137 | 43 | 43 | W | std.os.statfs_bytes (typed Statfs, zeroed staging, frsize>0 published-field validation) | x86 | T14 |
| `STATX` | 332 | 291 | 291 | W | std.os.statx (typed StatxFlags/StatxMask closed sets, wholly zeroed staging, copy-out only on success) | x86 | T14 |
| `SWAPOFF` | 168 | 225 | 225 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SWAPON` | 167 | 224 | 224 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `SYMLINK` | 88 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.os.symlink_bytes/symlinkat_bytes provide the checked path subset via symlinkat with AT_FDCWD; no direct symlink syscall | — | design |
| `SYMLINKAT` | 266 | 36 | 36 | W | std.os.symlink_bytes/symlinkat_bytes; typed DirFd, byte paths | x86 | L |
| `SYNC` | 162 | 81 | 81 | D | System-wide filesystem operation: no general wrapper in current scope | — | design |
| `SYNCFS` | 306 | 267 | 267 | W | std.os.syncfs (borrowed FD, full-fs barrier status) | x86 | T10 |
| `SYNC_FILE_RANGE` | 277 | 84 | 84 | W | std.os.sync_file_range (SyncFileRangeFlags wait_before/write/wait_after closed to 1/2/4; empty mask -> -EINVAL) | x86 | T10 |
| `SYSFS` | 139 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `SYSINFO` | 99 | 179 | 179 | W | std.os.sysinfo (fixed 112-byte record, private staging, EINTR retry) | x86 | Q |
| `SYSLOG` | 103 | 116 | 116 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `TEE` | 276 | 77 | 77 | W | std.os.tee (pipe-to-pipe copy without consuming the source; TeeFlags 2/4; no EINTR restart) | x86 | T13 |
| `TGKILL` | 234 | 131 | 131 | P | Signal operations: typed masks/process identity and async-signal safety | — | design |
| `TIME` | 201 | — | — | D | Legacy time interface: prefer typed clock and wait operations | — | design |
| `TIMERFD_CREATE` | 283 | 85 | 85 | W | std.os.timerfd_open/timerfd_open_nonblocking (closed clock set) | x86 | I8 |
| `TIMERFD_GETTIME` | 287 | 87 | 87 | W | std.os.timerfd_gettime (checked TimerValue) | x86 | I8 |
| `TIMERFD_SETTIME` | 286 | 86 | 86 | W | std.os.timerfd_settime (relative/absolute, non-negative ns) | x86 | I8 |
| `TIMER_CREATE` | 222 | 107 | 107 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `TIMER_DELETE` | 226 | 111 | 111 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `TIMER_GETOVERRUN` | 225 | 109 | 109 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `TIMER_GETTIME` | 224 | 108 | 108 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `TIMER_SETTIME` | 223 | 110 | 110 | D | Process-wide signal/clock state or callback ABI not safely modeled | — | design |
| `TIMES` | 100 | 153 | 153 | W | std.os.times (ProcessTimes ticks, errno-range decode, EINTR retry) | x86 | Q |
| `TKILL` | 200 | 130 | 130 | D | Thread exit or thread-directed legacy signal lacks a safe thread lifecycle contract | — | design |
| `TRUNCATE` | 76 | 45 | 45 | W | std.os.truncate_bytes (path-based length change; length>=0 locally; FD truncate unchanged) | x86 | T14 |
| `TUXCALL` | 184 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `UMASK` | 95 | 166 | 166 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `UMOUNT2` | 166 | 39 | 39 | D | Нет общего API: privileges, namespaces и platform policy | — | policy |
| `UNAME` | 63 | 160 | 160 | W | std.os.uname_bytes + typed UtsField helpers (fixed390-byte record, EINTR retry) | x86 | C |
| `UNLINK` | 87 | — | — | D | Limited higher-level alternative exists; no general raw variant; std.fs.remove uses unlinkat for the checked path subset | — | design |
| `UNLINKAT` | 263 | 35 | 35 | W | std.os.unlink_bytes/remove_dir_bytes; std.fs.host_remove | x86 | D,F |
| `UNSHARE` | 272 | 97 | 97 | D | Нет общего API: namespaces и process-wide state | — | policy |
| `USELIB` | 134 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `USERFAULTFD` | 323 | 282 | 282 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `USTAT` | 136 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `UTIME` | 132 | — | — | W | std.os.utime (whole-second private utimbuf, path <=4095 without interior NUL, EINTR restart) | x86 | T14 |
| `UTIMENSAT` | 280 | 88 | 88 | W | std.os.utimensat (flags closed to {0, AT_SYMLINK_NOFOLLOW, AT_EMPTY_PATH, both}; nsec words pass through unvalidated, including UTIME_NOW/UTIME_OMIT sentinels; packed timespec[2] record) | x86 | T14 |
| `UTIMES` | 235 | — | — | W | std.os.utimes (private timeval[2]; usec outside [0,999999] rejected by the kernel, EINTR restart) | x86 | T14 |
| `VFORK` | 58 | — | — | D | Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts | — | design |
| `VHANGUP` | 153 | 58 | 58 | D | Privileged, global or security-sensitive state: no general wrapper in current scope | — | design |
| `VMSPLICE` | 278 | 75 | 75 | W | std.os.vmsplice (single bounded readable slice into a pipe; VmspliceFlags 2/8; no EINTR restart) | x86 | T13 |
| `VSERVER` | 236 | — | — | D | Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement) | — | design |
| `WAIT4` | 61 | 260 | 260 | H | std.os.run; scheduler wait | x86 | P,S |
| `WAITID` | 247 | 95 | 95 | P | Child lifecycle: owned child, exec failure, reap and cancellation contract | — | design |
| `WRITE` | 1 | 64 | 64 | W | std.os.write_some/write_all/memfd_write; std.fs.host_write; eventfd_write; print; process pipe | x86 + backend print | F,P,N,B,I8 |
| `WRITEV` | 20 | 66 | 66 | W | std.os.writev2, exactly two checked byte slices | x86 | FD |
| `_SYSCTL` | 156 | — | — | D | x86 таблица помечает sys_ni_syscall; typed API нет; x86 UAPI table: sys_ni_syscall | — | policy |
