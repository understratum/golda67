# Linux safe-wrapper rules (Этап 2)

**Статус:** нормативные правила для новых typed Linux wrappers и явно отмеченные контракты текущей реализации. Они не делают будущие операции реализованными и не меняют исторические `host_*` автоматически. Пооперационная таблица текущих API и тестов — [LINUX_WRAPPER_CONTRACTS.md](LINUX_WRAPPER_CONTRACTS.md).

**Текущий scope:** Linux x86-64; AArch64 и RISC-V64 сохраняются экспериментальными и не являются требованием parity. Их уже имеющийся page mapping cross-compiled, но не проверен native/emulated выполнением. База — Linux syscall ABI и Golda `Result[T, E]`, линейные owners и проверяемые slices.

**Связанные документы:** [инвентаризация host API](LINUX_HOST_API_INVENTORY.md), [`std.os` catalog и wrapper roadmap](STD_OS_LINUX.md).

## 1. Принципы

1. Публичный API выражает конкретную операцию и принимает typed значения. Никакого `syscall(number, arg0, …)` и никакой передачи пользовательских адресов как обычного `int`.
2. Каждый API фиксирует успех, ошибку, ownership, изменяемый диапазон памяти и target availability. Неизвестные или не реализованные target/операции fail closed с E0902, а не возвращают фиктивный успех.
3. Compiler/runtime backend выполняет syscall; Golda wrappers проверяют domain-specific аргументы и представляют результат. Rust/C/libc helper не является постоянной частью generated program.
4. Ошибки ОС остаются различимыми. Не превращать отрицательный результат в `0`, `false`, EOF или пустые данные, кроме операций, для которых такой результат — определённая семантика.
5. Новые API не меняют исторические контракты `host_*` без отдельной миграции и regression tests.

## 2. Модель ошибок

### Низкий уровень

- Linux kernel возвращает значение либо отрицательный errno в диапазоне `-4095..=-1` в register результата. При decoding общего результата проверяется именно этот диапазон: отрицательные значения за его пределами не являются errno-кодом. Для существующих helpers, у которых успешный результат по контракту неотрицателен (FD, byte count, status), проверка знака используется как специализированное упрощение; не переносить её на операции, где отрицательный success допустим.
- Низкоуровневые Golda host primitives, которым нужно сохранить ABI-совместимость с существующей поверхностью, возвращают `int`: success payload согласно конкретной операции или **отрицательный Linux errno** (`-EINTR == -4`, `-EBADF == -9`, `-EINVAL == -22`, `-ENOMEM == -12`). Это существующая политика многих Linux helpers, а не универсальный типизированный интерфейс.
- Ошибка проверки аргументов wrapper-ом до syscall использует `-EINVAL` только там, где это соответствует контракту операции. Ошибка target поддержки — compile-time E0902, а не runtime errno.

### Публичный typed слой

- Новые recoverable APIs возвращают `Result[T, int]`, где `Err(e)` содержит отрицательный normalized Linux errno; `Ok(v)` содержит только результат операции. Такой payload сохраняет исходный errno и согласуется с уже применяемыми Golda runtime wrappers.
- Там, где отсутствие — нормальный результат, оно кодируется отдельно: например, byte read → `Result[Option[u8], int]`, EOF → `Ok(None)`, байт `0` → `Ok(Some(0))`. Не резервировать значения из byte domain для EOF/error.
- У операций с естественным количеством (`read_some`, `write_some`) short count — успешное `Ok(n)`. `read_exact`/`write_all` — отдельные высокоуровневые операции, которые повторяют частичный прогресс и возвращают общий результат или первую ошибку.
- Не вводить один global enum errno-перечисления вместо Linux errno payload: ядро может вернуть код, который ещё не назван каталогом Golda. Символьные errno-константы — aliases для чтения и тестов, payload всё равно сохраняет числовой код.

### EINTR, прогресс и retry

- Для **нового** primitive по умолчанию возвращать `-EINTR` и short I/O; retry допустим только при явно объявленном для операции контракте, если повтор не теряет прогресс и не дублирует наблюдаемый эффект. Не называть любую существующую обёртку single-syscall: текущие `host_read`/`host_write`, socket send/recv/accept и некоторые другие helpers повторяют EINTR внутри runtime. `poll_one`/`poll_many`, signal send и close EINTR возвращают.
- Высокоуровневый helper может автоматически повторить операцию после EINTR только если контракт явно обещает retry и не теряет уже совершённый прогресс. В циклах write-all/read-exact накопленный count сохраняется; повтор начинается с оставшегося диапазона. Детерминированная test-only инъекция подтверждает текущие read/write retry и отсутствие retry у ppoll/close; это не тест реальной доставки сигнала.
- `close` не повторяется автоматически после EINTR: состояние descriptor после ошибки неоднозначно, и повтор может закрыть уже повторно выданный FD. Cleanup ошибки не затирают исходную ошибку; когда обе важны, контракт возвращает/логирует обе.

## 3. Короткие чтения, запись и EOF

- `read_some(fd, dst, offset, count)` возвращает `Ok(n)` с `0 <= n <= count`. `n == 0` при `count > 0` означает EOF для обычного file/pipe read; это не ошибка. Ненулевое `n < count` — нормальное short read.
- `write_some` возвращает `Ok(n)` с `0 <= n <= count`. Short write — обычный успех с прогрессом; `0` при ненулевом count не превращается в бесконечный retry. `write_all` трактует невозможность дальнейшего прогресса по своему определённому контракту как ошибку (например, `-EIO`), если underlying primitive вернул ноль.
- При `count == 0` каждый API явно определяет, делает ли он syscall и что проверяет. Текущие `read_some`/`write_some` проверяют диапазон и передают zero count ядру: успех или ошибка определяются конкретной операцией/FD, это не универсальная проверка открытости. `write_all` после локальной проверки числового диапазона FD и slice возвращает `Complete(0)` без syscall и не обнаруживает закрытый, но численно допустимый FD. Это действующий контракт, а не гарантия валидности FD. Для новых API выбирать и тестировать политику отдельно.
- Byte API представляет EOF через `Option`, не integer sentinel в публичной сигнатуре. У существующего `host_read_byte` sentinel `256` — внутренний совместимый контракт; новый API его не наследует.
- Для буфера `[offset, offset + count)` проверять `offset >= 0`, `count >= 0`, `offset <= len`, затем `count <= len - offset`. Не проверять только сумму `offset + count`, которая может переполниться. Невалидный диапазон отвергается до syscall и до записи в буфер.
- Для `&mut [u8]` текущая система требует типизированный, инициализированный slice; внешний writer не даёт права читать незаписанный tail как initialized. Если потребуется чтение в неинициализированную память, сначала нужен отдельный проверяемый uninitialized-output abstraction и его ownership/initialization transitions — не integer pointer.

Эти правила не утверждают, что все исторические `host_*` уже совпадают с ними. Например, документированные bulk primitives возвращают raw int и source-level wrappers повышают их до `Result`; существующие byte APIs имеют собственную sentinel-компатибельность. Сверять implementation и тесты перед повторным использованием.

## 4. FD ownership и lifecycle

- Текущие `host_*` FD arguments типа `int` трактуются как **borrowed raw OS descriptor**, а не Golda-owned resource. Они не дают compile-time защиты от duplicate close/use-after-close. `host_close(fd)` и `std.os.close(fd)` явно закрывают ресурс на стороне ОС, но **не** потребляют/инвалидируют все копии Golda `int`; документация не должна описывать это как RAII/linear ownership.
- Новые convenience APIs, работающие с заимствованным FD, явно называют это в контракте и не закрывают descriptor на стороне helper-а, кроме явно названной операции close/transfer. `SocketFd`, `EventFd`, `PidFd`, `MemFile`, `Inotify` и `InotifyWatch` — копируемые и подделываемые значения, а не capability: повторное закрытие после повторного использования числового FD может затронуть другой ресурс. `kind`/`family` не являются доказательством фактического kernel socket type у подделанного или устаревшего значения.
- Когда понадобится owned FD abstraction, это отдельный линейный тип: ровно один close/transfer, move запрещает дальнейшее использование, failure до успешного open не создаёт owner, а ownership при child process/dup/pipe задаётся явно. До реализации такого типа не выдавать plain `int` за безопасный owned descriptor.
- FD проверяется до сужения до Linux `int` domain: `0 <= fd <= INT_MAX`. Нельзя молча усекать wide или отрицательное Golda `int` до 32 бит. OS ошибка на закрытом, но численно допустимом FD приходит от ядра (`EBADF`).
- При `dup`, `fork`, `exec` и создании временных FD contracts отдельно фиксируют, кто закрывает оригинал/копию на каждой ветви и кто отвечает за cleanup после ошибки. Cleanup не должен повторять `close` после EINTR.

### Socket and IPC status during stage 7

`std.os.socket_open` selects only IPv4 stream/datagram and always sets `SOCK_CLOEXEC`; `socket_connect_ipv4` and `socket_bind_ipv4` construct a private zeroed 16-byte `sockaddr_in` from checked IPv4 values. `socket_listen` bounds backlog and is stream-only; `socket_accept` returns a CLOEXEC stream descriptor without exposing caller sockaddr memory. `socket_pair` creates a private CLOEXEC AF_UNIX stream pair; neither endpoint address is user-controlled. The public API never accepts a sockaddr pointer/layout, domain/type/flag integer or raw syscall number. Socket options are a closed whitelist (`SO_REUSEADDR`, `TCP_NODELAY`) with boolean values and family/type checks. `socket_send`/`socket_recv` require byte slices, prove `offset <= len` and `count <= len-offset`, and the host boundary validates the signed Linux FD domain before narrowing or touching memory. Send uses `MSG_NOSIGNAL`; transfers return short counts and retry `EINTR` internally. `sendfile` has no equivalent per-call switch: into a broken pipe or stream socket it raises `SIGPIPE`, whose default disposition terminates the process with signal 13 before any error returns. `-EPIPE` surfaces whenever that terminate action does not run — `SIGPIPE` ignored, caught by a handler that returns, or blocked on the calling thread (masking is per-thread, not a process-wide state) — and blocking only defers the signal: it stays *pending* and is delivered when the mask is relaxed, killing the process under the default disposition even though the call already returned `-EPIPE`. No wrapper changes process signal disposition. For an unmodified, live wrapper-created stream descriptor, receive reports EOF only for a nonzero requested count followed by a zero return. A zero-length request is not EOF; a zero-length datagram is not EOF either. Copied/forged/stale socket metadata is not proof of the kernel descriptor type. Errors are `Result[..., int]` with local `-EINVAL` and kernel negative errno. `SocketFd` and `SocketPair` are deliberately not linear owners: explicit close is required, and double-close/use-after-close is not prevented. The current execution gate is Linux x86-64 only. The bounded facade also supports IPv6, addressed datagrams, nonblocking mode, timeouts, selected multicast controls, numeric IP parsing/formatting and a bounded DNS resolver; see `STD_OS_LINUX.md` and `LINUX_WRAPPER_CONTRACTS.md` for their separate contracts and limitations. Unix pathname sockets, arbitrary socket options and ancillary data remain out of scope.

### Eventfd IPC status in stage 8

`std.os.eventfd_open` exposes only the Linux counter/semaphore mode and a `u32` initial value, with CLOEXEC fixed in the backend. Read/write use private initialized eight-byte slices via checked host I/O and decode/encode a typed `u64`; they do not forward caller addresses. Zero writes fail locally; the kernel rejects the reserved all-ones value. The default is blocking; `eventfd_open_nonblocking` sets NONBLOCK atomically, and `eventfd_nonblocking` toggles it via fcntl. No timeout, cancellation or generic eventfd flags are exposed. `EventFd` remains an explicit-close non-linear descriptor, gated to Linux x86-64. This does not imply a portable event primitive or synchronization guarantee beyond eventfd semantics.

### Pidfd status in stage 8

`std.os.pidfd_open` accepts the nominal positive `ProcessId` and fixes `pidfd_open` flags to zero; the kernel provides a stable process-reference descriptor and reports kernel-version/permission errors. `pidfd_send_signal` accepts a `PidFd` and the closed `Signal` enum, always passes null siginfo and zero flags internally, and does not retry EINTR because delivery may already have occurred. `pidfd_close` is explicit. `PidFd` is not linear and does not integrate wait/reap state with the synchronous child runner; no raw FD or siginfo pointer is accepted. The subset is Linux x86-64 only.

### Process/signal status after stage 5

`std.os.run` is a synchronous checked launch/exec/wait operation, not an exposed `fork` or a detached child handle. It returns `Result[ProcessStatus, int]`, with `Exited(code)`/`Signaled(signal)` distinct from `Err(-errno)`; the runtime waits for the exact child and retries EINTR; successful wait reaps it, but an unexpected wait failure does not guarantee reaping. A prior error-pipe failure takes precedence, and internal close errors are not generally reported. `ProcessId` is only a numeric identifier, not an ownership capability. `send_signal` accepts a closed `Signal` enum and a positive PID, checks the Linux domain, and never retries `kill` on EINTR. Signal handlers, masks, process groups and detached children remain unavailable until their signal-safety/ownership contracts are separately designed. Implemented `std.os` process/signal execution is Linux x86-64 only; other targets fail E0902.

### Typed clock contract after the time increment

`std.os.clock_gettime` accepts `Clock::Monotonic`, `Clock::Boottime` or `Clock::Realtime`, uses the checked x86-64 host clock boundary, and returns a validated `Timespec { seconds, nanoseconds }` rather than exposing the kernel pointer/layout. The decoder reads exactly 16 initialized bytes after success, interprets the two signed 64-bit words, and rejects negative seconds for monotonic/boottime and nanoseconds outside `[0, 1_000_000_000)` for all clocks. The query is idempotent, so the host helper may retry EINTR. Monotonic/boottime have unspecified epochs; realtime is adjustable Unix wall time and allows signed seconds. No arbitrary clock ID or user-controlled output pointer is accepted. The current `std.os.poll_one` avoids a caller-owned `pollfd` array by using a private initialized kernel record, a closed input interest enum and raw 16-bit output events. It returns invalid numeric descriptors as `POLLNVAL`, validates local ranges, and propagates EINTR rather than restarting a relative timeout. `poll_many` now accepts equal-length FD, closed-interest and mutable revents slices (maximum 64); it marshals into private initialized kernel storage, checks all FD/timeout bounds, and only copies revents back after syscall success. The raw `pollfd` layout never aliases caller memory. EINTR is returned unchanged so callers can preserve their own deadline policy. `sleep_ms` uses zero-FD ppoll for 0..INT_MAX milliseconds and propagates EINTR without retry or remaining time. Epoll and unbounded descriptor sets remain separate.

## 5. Буферы, адреса и изменяемая память

- В новых публичных Linux-обёртках используются `&[u8]`, `&mut [u8]` или отдельный линейный mapping owner с borrow API. Адрес не передаётся как `int`; raw pointer не извлекается и не пересылается через `std.os`. Исторические scheduler primitives `SchedMmap`/`SchedLoad`/`SchedStore` имеют отдельный integer-address контракт; данное правило не утверждает, что они уже переведены на безопасный owner, и не разрешает распространять их модель на новые APIs.
- Для syscall с kernel output указать допустимый writable диапазон, его размер, момент публикации результата и поведение на ошибке. Output не считается новым typed value за пределами подтверждённого `n`/успешного record.
- Kernel может изменять только переданный mutable view. Backend обязан сохранить значения/указатели по ABI и сообщить compiler memory/effect model о внешней записи. Алиасинг writable view с чтением/записью через другой активный borrow должен быть запрещён существующими borrow/lifetime checks.
- Нельзя отдавать пользователю pointer или slice за пределы живого владельца. Для memory mapping owner линейный: создание выдаёт ровно одного owner, операции доступа заимствуют его, изменение protection потребляет старое состояние и выдаёт новое, unmap потребляет owner. Double-unmap и использование после unmap должны быть rejected verifier-ом либо невозможны через типизированный API.
- Не принимать внешние целые адреса для `mmap`/`mprotect`/`munmap`. На первом безопасном этапе mapping должен быть размещён ядром; API получает ограниченный размер и policy enums, а не произвольный address/flags/protection integer.
- До uninitialized memory owner не считать безопасным записывать результаты syscall напрямую в неинициализированные области. До `mprotect` не допускать режима, который делает ещё используемые metadata/owner fields недоступными.

## 6. Три Linux syscall ABI Golda

Все три ABI — 64-битные. Номер syscall, регистры, instruction, clobbers и errno handling скрываются в target backend; Golda source не собирает регистровую раскладку самостоятельно.

| Linux ABI | Номер syscall | Аргументы 0–5 | Результат | Trap instruction / особые clobbers |
|---|---|---|---|---|
| x86-64 | `rax` | `rdi`, `rsi`, `rdx`, `r10`, `r8`, `r9` | `rax` | `syscall`; `rcx` и `r11` clobbered. 4-й аргумент — `r10`, не `rcx`. |
| AArch64 | `x8` | `x0`–`x5` | `x0` | `svc #0`; wrapper/backend сохраняет необходимые caller state по platform ABI. |
| RISC-V64 | `a7` | `a0`–`a5` | `a0` | `ecall`; аргументы/результат в стандартных Linux syscall registers. |

При последующем возобновлении поддержки других ABI одинаковая семантика wrapper-а должна давать одинаковый typed результат; сейчас это не требование реализации новых x86-64 wrappers. Syscall numbers и внутреннее представление аргументов выбираются target-ом. Для page mapping x86-64 использует `mmap=9`, `mprotect=10`, `munmap=11`; AArch64/RISC-V64 используют `222`, `226`, `215` соответственно. `std.os.SYS_*` — только compile-time catalog и не является вызовом.

### Что сейчас можно утверждать о backend coverage

| Target | Подтверждённое основание в checkout | Правило для новых wrappers на данном этапе |
|---|---|---|
| Linux x86-64 | Основная реализация host API и runtime helpers; direct syscall codegen/runtime широко присутствуют. Feature coverage индивидуально см. в inventory и соответствующих R1 docs. | Реализовать native path и тестировать каждый новый контракт; не путать coverage одного primitive с parity всего host слоя. |
| Linux AArch64 | ABI-specific typed page mapping helpers use `x8`/`SVC #0` and `AT_PAGESZ`; page API cross-compiles O0–O3, but general `std.fs`/`std.process` parity is not implied. | Experimental, outside current scope. Native/emulated execution evidence is pending; retain existing gates. |
| Linux RISC-V64 | ABI-specific typed page mapping helpers use `a7`/`ECALL` and `AT_PAGESZ`; page API cross-compiles O0–O3, but general host API parity is not implied. | Experimental, outside current scope. Native/emulated execution evidence is pending; retain existing gates. |

Матричные статусы должны быть точными для каждой операции: `native-tested`, `emulated/cross-compiled only`, `compile-time only` либо `unsupported (E0902)`. Не агрегировать все syscalls в один флаг «Linux supported».

## 7. Page mapping contract для этапа 3

Эти правила описывают реализованный typed anonymous mapping contract и остаются нормативной границей будущих расширений API.

- Начать с **anonymous mapping** и ядром выбранного address. Не экспортировать `MAP_FIXED`, произвольный file mapping, arbitrary pointer или unchecked integer flags.
- Публичный владелец несёт base, длину/rounding и текущий protection state без возможности его подделать; lifetime линейный. Access ограничен валидной длиной owner-а.
- Запросы размера `<= 0`, переполнение при page rounding, некорректный subrange, misalignment и неизвестная permission policy отвергаются до syscall. Фактический page size не предполагается всегда равным 4096; он берётся из target runtime/auxv или иного проверяемого источника.
- Права — typed whitelist. Минимальный safe set: `NONE`, `READ`, `READ_WRITE`; `EXEC` и `WRITE_EXECUTE` не открываются до отдельного executable-memory threat/safety review. Нельзя позволить `mprotect` затронуть owner header или соседнее mapping.
- Protect — checked transition: при ошибке исходное состояние/владелец остаются пригодными; при успехе выдаётся новый state, старые borrows инвалидируются. Не утверждать, что ядро гарантирует атомарность процесса относительно параллельных читателей — синхронизация остаётся обязанностью вызывающего кода.
- `munmap` ровно один раз и только в extent, которым владеет owner. Ошибка cleanup сохраняется и не маскируется. `std.mem.advise_pages` на x86-64 допускает только недеструктивные `Normal`, `Random`, `Sequential`; ядро может игнорировать hint. Discard advice не экспортируется. `SYS_MADVISE` — только номер, не исполнитель syscall.
- Page-mapping tests: x86-64 native runtime на zero/overflow/rounding, read/write boundaries, permissions, failure/cleanup; AArch64/RISC-V64 cross-compile ELF matrix O0–O3. Эти cross-target builds не доказывают native/emulated runtime semantics; добавлять failure injection и native/emulated runs перед сменой evidence статуса.

## 8. Критерии допуска новой wrapper-подсистемы

Перед merge конкретной подсистемы должны быть записаны и проверены:

1. Golda signature и ownership (borrow/consume/return), включая error paths.
2. Нормализация errno и различие ошибки, отсутствия/EOF и частичного успеха.
3. Bounds, alignment, integer width, pointer provenance и writable-memory/effect contract.
4. Target/ABI matrix на уровне каждой операции и понятные negative tests (E0902).
5. Native tests для заявленной платформы; emulator/cross-compile результаты отдельно обозначены.
6. Изменение существующих contracts или алиасов — только при явной миграции.
7. `std.os` syscall constants остаются константами. Ни один пункт этого документа не оправдывает raw syscall escape hatch.

### Specialized IPC lifetime boundary

`MemFile`, `Inotify` and `InotifyWatch` retain explicit-close/copyable descriptor semantics; they are not ownership capabilities. Memfd seals are monotonic and observable in aliases; an inotify watch can disappear asynchronously, be replaced for the same inode, or be reused. Treat `IN_Q_OVERFLOW` as lost history and rescan. Only the initialized read count is a valid parse range; the bounded parser returns byte offsets into caller-owned storage, not persistent names. No wrapper retries a state-changing create, add, remove, seal, or close after EINTR. See [std.os](STD_OS_LINUX.md) for exact contracts.

A futex needs more than a checked integer address: a stable aligned 32-bit shared atomic object whose lifetime extends across every wait/wake, a cross-thread/process sharing model, and a race-free destruction protocol. `OwnedBuf` currently allocates private mappings, can be resized/moved and has 64-bit atomic slots; `MappedPages` has different protection and ownership transitions. Neither is a demonstrated shared futex capability. Exposing a raw pointer or treating these as one would violate the boundary. Futex remains deliberately unavailable until a dedicated capability and concurrency semantics are designed and verified, including timeout, EINTR, spurious wakeups and actual concurrent lifetime tests.
