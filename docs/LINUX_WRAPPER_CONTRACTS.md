# Linux x86-64: действующие контракты обёрток (этап 2)

Этот документ описывает **существующие** callable API, а не обещание полного
Linux API. Нормативные правила для новых операций и требования к проверке — в
[LINUX_SAFE_WRAPPER_RULES.md](LINUX_SAFE_WRAPPER_RULES.md); инвентаризация
номеров и решений — в [LINUX_SYSCALL_INVENTORY.md](LINUX_SYSCALL_INVENTORY.md).
Source of truth: `runtime/std_os_linux.gld`, `src/std_catalog.rs`,
`src/stdlib.rs`, `src/intrinsic_contracts.rs`, verifier и x86 runtime.

## Общие условия

* Scope новой работы — Linux x86-64. В таблице `x86` означает, что syscall
  facade доступен только для Linux x86-64; unsupported targets отклоняются
  E0902. Значение или чистый accessor само по себе не выполняет syscall:
  их target gate не следует отождествлять с gate операции.
* Recoverable ошибки `std.os` обычно `Err(отрицательный errno)`; `-EINVAL` и
  `-EBADF` также могут формироваться **локально**. Код ошибки и приоритет
  проверок зависят от операции. Высокоуровневые wrappers/старые `host_*`
  могут иметь иные форматы; использовать их конкретную документацию. Нельзя
  считать любой отрицательный машинный результат errno, если success domain
  операции допускает отрицательные значения вне `[-4095,-1]`.
* `&[u8]`/`&mut [u8]` имеют проверяемые provenance, bounds и initialized bytes.
  Для offset/count сначала проверяется `0 <= offset <= len`, `count >= 0`,
  затем `count <= len - offset`; не вычислять непроверенную сумму. В syscall
  передаётся только разрешённый участок. Для kernel structures используются
  private initialized buffers; где caller output публикуется только при
  успехе, это оговорено отдельно. Не делать общего утверждения, что **всякий**
  output буфер не изменяется при ошибке: это зависит от конкретного syscall и
  wrapper-а. Compiler effects должны отражать возможную запись в память.
* Raw `int` FD и текущие `SocketFd`, `EventFd`, `PidFd`, `MemFile`, `Inotify`, `InotifyWatch` — копируемые значения,
  не линейные owner-ы. Создатель получает обязательство явно закрыть каждый
  новый FD, но компилятор его не обеспечивает. Аргументы I/O заимствуются;
  close закрывает OS descriptor, но не инвалидирует другие копии числа. Не
  повторять close после ошибки: число могло уже быть переиспользовано. Nominal
  socket metadata может быть подделана или устареть, и не подтверждает реальный
  тип ядра. Применение устаревшего FD может воздействовать на чужой ресурс.
* Номер `SYS_*` — только константа, не executor. Linux syscall ABI x86-64:
  номер в `rax`, аргументы в `rdi,rsi,rdx,r10,r8,r9`, результат в `rax`;
  `syscall` портит `rcx,r11`. Caller не предоставляет integer addresses.
* `Result` сам по себе не означает гарантию времени ожидания, отсутствие
  побочных эффектов при ошибке, атомарность или cancellation safety. `EINTR`
  и повтор определяются по строкам ниже; блокирующий syscall может ждать
  неограниченно. `CLOEXEC` указан только там, где он действительно выставлен.

## Пооперационные контракты `std.os`

Все операции ниже — x86, кроме явно названных pure accessor/constants. Пути
без UTF-8 преобразования — байтовые; embedded NUL и длина больше 4095
отвергаются. Error и ownership scope ниже не заменяет kernel permission/config
условия. Параметры и типы определены в `runtime/std_os_linux.gld`.

| API | Граница, ошибки, ownership, повтор и данные | Доказательства |
|---|---|---|
| `linux_sys_write`, `linux_sys_exit_group`, `prot_rw` | Pure compile-time числа/битовая комбинация; не вызывают syscall и не создают ресурс. SYS-числа на не-Linux возвращают -1. | `tests/std_os_linux_tests.rs` |
| `open_bytes` | `&[u8]`, закрытый `OpenMode`: ReadOnly/CreateTruncate/CreateOrOpenAtStart; новые FD — вызывающий закрывает явно; host `openat` повторяет EINTR. У произвольных `open_bytes` не заявляется O_CLOEXEC. Локальные ошибки пути/режима и kernel errno возвращаются как Err. | `tests/std_os_linux_tests.rs`, `tests/host_runtime_tests.rs` |
| `create_new_bytes` | Exclusive create, O_WRONLY + O_CREAT + O_EXCL + O_NOFOLLOW + O_CLOEXEC, mode 0600 masked by umask. Caller must close FD; open retries EINTR; no symlink-follow guarantee for earlier components. | `tests/linux_file_stage4_tests.rs` |
| `rename_new_bytes` | `renameat2(RENAME_NOREPLACE)`, two validated byte paths; no overwrite or copy fallback, no EINTR retry; filesystem/kernel may return ENOSYS/EINVAL/EOPNOTSUPP. | `tests/linux_file_stage4_tests.rs` |
| `mkdir_bytes` | Permission bits 0..0777, subject to umask; normal path traversal, no retry after EINTR; returns errno. | `tests/linux_file_stage4_tests.rs` |
| `unlink_bytes`, `remove_dir_bytes` | `unlinkat` with respectively flags 0 and AT_REMOVEDIR, validated paths, no retry after EINTR. No recursive removal. | `tests/linux_file_stage4_tests.rs` |
| `readlink_bytes`, `readlinkat_bytes` | Borrowed `DirFd` (`Fd(int)` validated to 0..INT_MAX, `Cwd` = AT_FDCWD) and validated byte path; `Ok(n)` publishes exactly n bytes into the checked `&mut [u8]`, **without a NUL terminator**; the buffer is untouched on error. The kernel truncates silently for short buffers, so `n == len(out)` cannot distinguish truncation from an exact fit — documented, not promised away. Interior NUL → local `-EINVAL`, path > 4095 bytes → local `-ENAMETOOLONG`, out-of-range dirfd (`Fd` branch validated to 0..INT_MAX, so `Fd(-100)` cannot alias AT_FDCWD) → local `-EBADF`, all before the kernel; a closed in-range descriptor is reported by the kernel as EBADF, not locally; empty path → local `-ENOENT` before the syscall (the kernel's O_PATH empty-path special case and AT_EMPTY_PATH are not exposed). Kernel errors: EINVAL (not a symlink), ENOENT, ENAMETOOLONG. Host readlinkat retries EINTR (read-only query, no side effects). Zero-length output is unreachable from source (Golda rejects `[T; 0]`). | `tests/linux_links_tests.rs` |
| `symlink_bytes`, `symlinkat_bytes` | Two validated byte paths: the target may be relative (resolved by the kernel at use time), dangling, empty (kernel ENOENT) or non-UTF-8; the link path may be relative to the borrowed `DirFd`. Local checks: dirfd range `-EBADF`, target/link > 4095 → `-ENAMETOOLONG`, interior NUL → `-EINVAL`; existing link name → kernel EEXIST. No retry after EINTR — the directory entry may already exist. Each call creates exactly one symlink or has no effect. | `tests/linux_links_tests.rs` |
| `link_bytes`, `linkat_bytes` | Two validated byte paths, borrowed dirfds and closed `LinkFollow` only (no raw flag word): `NoFollow` never follows the final component (POSIX `link` semantics — the symlink itself is linked), `Follow` adds AT_SYMLINK_FOLLOW and hard-links the resolved inode (dangling → ENOENT). Fd-branch dirfd validation (0..INT_MAX, local `-EBADF`) and length/NUL checks precede the kernel; the raw `host_linkat` helper accepts only flags 0 and AT_SYMLINK_FOLLOW and returns local `-EINVAL` for any other value before the syscall; source directory → EPERM, missing source → ENOENT, existing destination → EEXIST. No retry after EINTR — the destination name may already exist. A successful call adds exactly one directory entry; failures leave the filesystem unchanged. | `tests/linux_links_tests.rs` |
| `getcwd_bytes` | Bounded working-directory query: `Ok(n)` publishes the kernel's total byte count (path plus one trailing NUL) into `out[0..n]` with `out[n-1] == 0`. Transactional publish: kernel bytes land in a private staging buffer and reach `out` only after every check passes, so the buffer is unchanged on every `Err`. The staged result must satisfy the whole promised format before publication — count in `[2, len(out)]`, disconnected working directory (kernel marker `(unreachable)/...` after chroot) rejected with `-ENOENT`, leading `/` present, byte at `n - 1` equal to the counted NUL (`-EINVAL` otherwise) — so a published path is always absolute. Trust boundary: the format is validated for real kernel results and for substituted (ptrace-injected) results alike; no guarantee is claimed beyond what the validation checks. The kernel never truncates — an undersized buffer is `ERANGE`, not a partial path. Local policy before the syscall: capacity < 2 → `-ERANGE`, capacity > 4096 (PATH_MAX) → `-ENAMETOOLONG`, success must report `2 <= n <= len(out)`; kernel errors surface as-is. Host getcwd retries EINTR (read-only query, no side effects). Zero-length output is unreachable from source (Golda rejects `[T; 0]`). | `tests/linux_cwd_uname_tests.rs` |
| `uname_bytes`, `uname_field_len`, `uname_field_equals` | `uname_bytes` publishes exactly the390-byte Linux x86-64 `struct utsname` (six65-byte NUL-terminated slots) and returns `Ok(390)`; buffers below390 bytes are rejected locally with `-EINVAL` before the syscall (the kernel writes the fixed record blindly), buffers above390 keep their tail untouched. Transactional publish: the kernel writes the record into a private staging buffer and `out` is copied only after the kernel reports success, so the buffer is unchanged on every `Err` — no assumption about kernel partial-fault writes is needed. Host uname retries EINTR (read-only query). `uname_field_len(out, field)` reads one `UtsField` slot and returns its length, `-1` when the slot does not fit `out` or has no NUL within65 bytes; `uname_field_equals(out, field, expected)` compares a slot against an exact byte slice (`1`/`0`, never reads past the slot). The observers are pure Linux-layout readers: only meaningful after a successful `uname_bytes`, and E0902 on non-Linux-x86-64 targets. | `tests/linux_cwd_uname_tests.rs` |
| `lstat_raw` | No-follow final component (except trailing-slash traversal), x86-64 stat record, >=144 writable bytes; private record copied only on success; EINTR retry. Not a portable layout or sandbox. | `tests/linux_file_stage4_tests.rs` |
| `open_dir_bytes` | Как выше для каталога, O_DIRECTORY и O_CLOEXEC; FD принадлежит вызывающему по runtime-договорённости, без линейной защиты. | `tests/directory_runtime_tests.rs`, `tests/std_os_linux_tests.rs` |
| `read_some`, `write_some` | Borrowed FD и проверенный диапазон; `Ok(n)` допускает short transfer; EOF для обычного read — `n=0` при ненулевом запросе. Нулевой count отправляется ядру. FD вне 0..INT_MAX — локально `-EBADF`, неверный slice — `-EINVAL`, прочие ошибки ядра сохраняются. Runtime повторяет EINTR; результат не является гарантированно одним syscall. Запись в закрытый pipe/socket может завершить процесс SIGPIPE до возврата EPIPE; handler не меняется. | `tests/host_bulk_tests.rs`, `tests/std_os_linux_tests.rs`, `tests/linux_safe_wrapper_tests.rs` |
| `write_all` | Возвращает `Complete(done)` или `Failed(done, errno)` с прогрессом; `0` при ненулевом остатке → `-EIO`, retry EINTR у нижнего host write. Нулевой count после локальных проверок сразу `Complete(0)`, не проверяет, открыт ли численно допустимый FD. | `tests/std_os_linux_tests.rs`, `tests/host_bulk_tests.rs`, `tests/linux_file_stage4_tests.rs` |
| `close` | Явно закрывает OS FD; локальный неверный диапазон → `-EBADF`, kernel errno сохраняется. Не повторять EINTR; владение и другие копии FD компилятор не отслеживает. | `tests/std_os_linux_tests.rs`, `tests/linux_safe_wrapper_tests.rs` |
| `seek`, `truncate` | Borrowed FD; закрытый `SeekOrigin`, truncate length неотрицателен. Возвращают позицию/status либо errno; host повторяет EINTR. Не полагаться на атомарность по отношению к другим пользователям shared FD. | `tests/random_io_runtime_tests.rs`, `tests/std_os_linux_tests.rs` |
| `fstat_raw` | FD + инициализированный mutable buffer >=144; x86-64 kernel `stat` bytes, не переносимый struct. Private record публикуется только при успехе; EOF не применим; EINTR retry. | `tests/metadata_runtime_tests.rs`, `tests/std_os_linux_tests.rs` |
| `read_dir` | Borrowed directory FD + bounded writable initialized bytes; `Ok(n)` — raw getdents64 bytes, 0 — EOF. Caller разбирает records; kernel error сохраняется; host повторяет EINTR. | `tests/directory_runtime_tests.rs`, `tests/std_os_linux_tests.rs` |
| `sleep_ms` | Relative `ppoll` with no descriptors, 0..INT_MAX milliseconds; zero still calls kernel, EINTR returned without retry or remaining time; scheduler delay may exceed request. Linux x86-64 only. | `tests/linux_time_stage6_tests.rs` |
| `clock_gettime` | Monotonic/Boottime/Realtime; private 16-byte kernel record, проверенные `Timespec` seconds/nanoseconds; monotonic/boottime имеют неопределённую эпоху; realtime — изменяемое Unix wall time с signed seconds; kernel/validation errno сохраняется; clock read повторяет EINTR. | `tests/clock_runtime_tests.rs`, `tests/std_os_linux_tests.rs`, `tests/linux_time_stage6_tests.rs` |
| `poll_one`, `poll_many` | Закрытый interest; int FD, timeout -1/0/положительный ms <= INT_MAX; batch <=64 и равные длины срезов. Private pollfd; output revents публикуется после успеха; kernel POLLNVAL — readiness bits, а не `Err`. EINTR возвращается без restart: readiness не обещает успешный последующий I/O. | `tests/std_os_linux_tests.rs`, `tests/linux_safe_wrapper_tests.rs`, `tests/scheduler_runtime_regression_tests.rs` |
| `socket_open` | IPv4 stream/datagram, SOCK_CLOEXEC; новый копируемый FD требует явного close; kernel errno возвращается. | `tests/std_os_linux_tests.rs` |
| `socket_open_ipv6` | IPv6 stream/datagram, SOCK_CLOEXEC; новый копируемый FD требует явного close; kernel errno возвращается. | `tests/linux_ipv6_tests.rs` |
| `socket_connect_ipv6`, `socket_bind_ipv6` | IPv6 endpoint: два знаковых 64-bit raw network-order words, port u16 и scope_id u32; private initialized sockaddr_in6, flowinfo 0. Connect отклоняет port 0, bind допускает. Ошибки включая EINTR не повторяются. | `tests/linux_ipv6_tests.rs` |
| `socket_connect_ipv4`, `socket_bind_ipv4` | IPv4 endpoint u32/u16 в private sockaddr; connect отклоняет port 0, bind его допускает. Borrowed non-linear FD, synchronous kernel call, ошибки не повторяются. | `tests/std_os_linux_tests.rs` |
| `socket_listen`, `socket_accept` | Listen: IPv4/IPv6 stream, backlog 1..4096; accept: только IPv4/IPv6 stream, `accept4` с CLOEXEC, peer address не возвращается. Accept повторяет EINTR; новый FD закрывает вызывающий. | `tests/std_os_linux_tests.rs` |
| `socket_pair` | AF_UNIX stream pair с CLOEXEC; private kernel storage; оба полученных FD требуют отдельного close. Группа не является linear owner. | `tests/std_os_linux_tests.rs` |
| `socket_option`, `socket_extra_option` | Только закрытые SO_REUSEADDR, SO_REUSEPORT, SO_BROADCAST (IPv4 Datagram), SO_KEEPALIVE/TCP_NODELAY (stream), IPV6_V6ONLY (IPv6). Kernel errno сохраняется; произвольный option/сырой pointer не предоставляются. | `tests/std_os_linux_tests.rs` |
| `socket_send`, `socket_recv` | Bounded slices, borrowed FD; short transfer возможен, send использует MSG_NOSIGNAL. Runtime повторяет EINTR. У live wrapper-created stream `recv` возвращает EOF только если count>0 и kernel вернул 0; count=0 не доказывает EOF. Пустая datagram не EOF; zero-size recv всё равно обращается к ядру и может потребить datagram. Metadata копируема/подделываема: на forged/stale FD это не доказательство типа сокета. | `tests/std_os_linux_tests.rs` |
| `socket_send_all` | Только `SocketKind::Stream`; validated FD/slice/range; `Complete(done)` или `Failed(done, -errno)` сохраняет фактический прогресс; при нулевом progress — `-EIO`; EINTR повторяет нижний send, MSG_NOSIGNAL; zero count не обращается к ядру после проверок. Метка kind копируема/подделываема. | `tests/linux_network_stage7_tests.rs` |
| `socket_shutdown` | Закрытый `SocketShutdown::{Read,Write,Both}`, проверка диапазона FD, Linux shutdown без retry EINTR; меняет состояние сокета, не закрывает FD, kernel errno возвращается. Копии `SocketFd` не инвалидируются. | `tests/linux_network_stage7_tests.rs` |
| `socket_local_ipv4`, `socket_local_ipv6`, `socket_peer_ipv4`, `socket_peer_ipv6` | Borrowed FD и проверенный family tag, private initialized record и length; IPv4/IPv6 family/length проверяется до публикации typed endpoint; kernel errno, включая EINTR, не повторяется. Ошибка неподключённого peer — обычно ENOTCONN. | `tests/linux_socket_address_tests.rs` |
| `socket_nonblocking` | F_GETFL затем F_SETFL с изменением только O_NONBLOCK; errno/EINTR не повторяются; флаг относится к shared open-file description, параллельный F_SETFL может потерять обновление. FD остаётся явно закрываемым. | `tests/linux_socket_nonblocking_tests.rs` |
| `socket_timeout` | Закрытый Receive/Send, milliseconds 0..INT_MAX; private x86 timeval; 0 отключает timeout. EINTR возвращается; kernel rounding/scheduling и retry нижнего I/O не дают строгий deadline. | `tests/linux_socket_nonblocking_tests.rs` |
| `socket_error` | `getsockopt(SO_ERROR)`: `Ok(0)` или `Ok(positive_errno)`; отрицательный errno syscall в `Err`. Чтение потребляет pending error; readiness само по себе не означает успех connect. | `tests/linux_socket_nonblocking_tests.rs` |
| `socket_send_to_ipv4`, `socket_send_to_ipv6` | Только Datagram, закрытый endpoint, checked ranges, ненулевой destination port, private sockaddr. Одна отправка = одна датаграмма (включая нулевую), MSG_NOSIGNAL; EINTR повторяется. | `tests/linux_udp_addressed_tests.rs` |
| `socket_recv_from_ipv4`, `socket_recv_from_ipv6` | Datagram, checked mutable output; одна датаграмма и typed source. Zero count может потребить датаграмму; больше count усекут; MSG_TRUNC сообщает datagram_length и truncated. Kernel success с некорректным sockaddr возвращает -EIO: payload уже мог измениться и datagram уже потреблена. Kernel failure до transfer не публикует address. EINTR повторяется. | `tests/linux_udp_addressed_tests.rs` |
| `socket_multicast_ipv4`, `socket_multicast_ipv6` | Closed Join/Leave, Datagram и проверенный multicast group; IPv4 interface — address, IPv6 scope_id — interface index. Ошибки и EINTR не повторяются; существующие memberships и close зависят от ядра. | `tests/linux_multicast_tests.rs` |
| `socket_multicast_interface_ipv4`, `socket_multicast_interface_ipv6` | Устанавливают outgoing multicast interface для Datagram: IPv4 address либо IPv6 interface index; 0 — kernel default; kernel errno/EINTR сохраняются. | `tests/linux_multicast_tests.rs` |
| `socket_ip_option` | Closed unicast/multicast hops и multicast loop; значение 0..255 (loop 0..1), kernel может ограничивать дальше; multicast options только Datagram. | `tests/linux_multicast_tests.rs` |
| `socket_disconnect` | IPv4/IPv6 Datagram: private AF_UNSPEC connect, EINTR и kernel errno возвращаются; peer очищается, FD остаётся открытым, локальная привязка определяется ядром. | `tests/linux_socket_address_tests.rs` |
| `socket_close` | Делегирует `close`, включая -EBADF и отсутствие retry; не инвалидирует скопированный SocketFd. | `tests/std_os_linux_tests.rs`, `tests/linux_safe_wrapper_tests.rs` |
| `eventfd_open` | Counter/semaphore, `u32` initial и CLOEXEC; blocking descriptor, явно закрываемый caller; нет linear ownership. | `tests/std_os_linux_tests.rs` |
| `eventfd_read`, `eventfd_write` | Private initialized 8-byte buffer, u64, точный размер; `write(0)` отклоняется локально, all-ones отклоняет kernel. Неожиданный короткий count → -EIO; нижний host I/O повторяет EINTR. Может блокироваться. | `tests/std_os_linux_tests.rs` |
| `eventfd_close` | Делегирует `close`, включая отсутствие retry и ограничение копируемого descriptor value. | `tests/std_os_linux_tests.rs` |
| `eventfd_open_nonblocking`, `eventfd_nonblocking` | Atomic NONBLOCK+CLOEXEC creation or later F_GETFL/F_SETFL; EAGAIN propagates; toggling may race with other flag updates. | `tests/linux_specialized_stage8_tests.rs` |
| `memfd_open`, `memfd_read`, `memfd_write`, `memfd_seek`, `memfd_set_len`, `memfd_close`, `memfd_seals`, `memfd_add_seal` | NUL-free <=249-byte name, fixed CLOEXEC+ALLOW_SEALING, closed seal enum; explicit close, copyable FD; creation/seal do not retry EINTR, byte I/O retries. | `tests/linux_specialized_stage8_tests.rs` |
| `inotify_open`, `inotify_add`, `inotify_remove`, `inotify_close` | Nonblocking CLOEXEC; bounded NUL-free path and closed interest; watch IDs and FD copyable, explicit close; no EINTR retry. | `tests/linux_inotify_stage8_tests.rs` |
| `inotify_read`, `inotify_next`, `inotify_event_is` | At least 272 bytes, read retries EINTR; validated little-endian header, record length and NUL name; returns offsets into caller buffer; IN_Q_OVERFLOW must trigger caller rescan. | `tests/linux_inotify_stage8_tests.rs` |
| `epoll_open`, `epoll_add`, `epoll_modify`, `epoll_remove`, `epoll_wait`, `epoll_pwait`, `epoll_close` | `epoll_create1(EPOLL_CLOEXEC)` и typed `EpollInterest` (пустая маска — локальный -EINVAL); копируемый `Epoll`, явный close; wait пишет в private packed-буфер 12 байт/событие, `count = len/12`; timeout -1 блокируется, finite timeout и ошибки ядра не перезапускаются; самодобавление — EINVAL от ядра. | `tests/linux_epoll_timerfd_tests.rs` |
| `epoll_event_at`, `epoll_event_is` | Чистые парсеры над packed `struct epoll_event` (LE events, затем fd): guard'ы count/index/stride и fd-домена возвращают -22/-5; без syscall и аллокаций. | `tests/linux_epoll_timerfd_tests.rs` |
| `timerfd_open`, `timerfd_open_nonblocking` | `timerfd_create` c закрытым clock-набором Monotonic/Realtime/Boottime, только CLOEXEC (+NONBLOCK для nonblocking); копируемый `TimerFd`, явный close; создание не повторяет EINTR. | `tests/linux_epoll_timerfd_tests.rs` |
| `timerfd_settime`, `timerfd_gettime`, `timerfd_close` | Неотрицательные ns; на проводе `it_interval` (offset 0) затем `it_value` (offset 16), old_value=NULL; settime не повторяет EINTR (состояние могло измениться), gettime повторяет; gettime публикует проверенный `TimerValue` (nsec-домен, EOVERFLOW-гард); 0,0 разоружает; close делегирует `close`. | `tests/linux_epoll_timerfd_tests.rs` |
| `getrandom` | Typed `GetrandomFlags{nonblock,random,insecure}` closed to the kernel GRND bits (1/2/4): `RANDOM\|INSECURE` and every locally representable invalid combination return `Err(-22)` without issuing a syscall (fail-fast defense — the kernel itself returns EINVAL for unknown GRND bits and the conflicting pair). `insecure` (Linux 5.6+) may emit pre-CSPRNG output: never for cryptographic secrets; kernels without the flag (pre-5.6, unless backported) may return EINVAL. The kernel fills the caller's `&mut [u8]` in place and `Ok(n)` reports `n = len` for a full read, `0 < n < len` whenever the kernel stops early without an error (signal during a large request; pre-5.6 drained `GRND_RANDOM` pool — the flag is ignored since Linux 5.6), and `Ok(0)` for an empty slice (no syscall); partial success is published as-is. Local pre-syscall rejections leave the buffer untouched by construction; after the buffer is handed to the kernel, errors assume a conforming kernel and memory with no trace/seccomp layer subverting the result: `-EINTR` surfaces without restart, `-EAGAIN` when the source is not ready (CRNG uninitialized; pre-5.6 input pool empty under `GRND_RANDOM` — not a generic exhausted-pool signal), `-ENOSYS` where getrandom is missing; EFAULT is unreachable through a valid slice; an anomalous `n > len` (subverted result) becomes `Err(-5)` without an untouched-buffer claim. | `tests/linux_getrandom_tests.rs` |
| `xattr_get`, `xattr_set`, `xattr_remove`, `xattr_list`, `xattr_list_next` | Borrowed FD, user-namespace NUL-free names, <=64 KiB buffers; query with zero-length output; list parser returns validated offsets; get/list retry EINTR, mutations do not. | `tests/linux_xattr_stage8_tests.rs` |
| `current_pid`, `process_id_value` | Первый обращается к x86 getpid и даёт номинальный PID; второй — pure accessor значения, не проверяет жизнь процесса и не выполняет syscall. Ни один не создаёт owner процесса. | `tests/process_runtime_tests.rs`, `tests/std_os_linux_tests.rs` |
| `process_id_from_int` | Validates 1..INT_MAX and returns a nominal PID or -EINVAL, without kernel call, ownership, existence or identity guarantee. PID reuse remains possible; direct `ProcessId` construction is still possible. | `tests/linux_process_stage5_tests.rs` |
| `send_signal` | Positive PID и закрытый enum signal; kernel errno или local invalid → Err; delivery может быть побочным эффектом, EINTR не повторяется. PID не стабильный owned handle. | `tests/std_os_linux_tests.rs` |
| `pidfd_open` | Positive PID <= INT_MAX, kernel flags 0; новый kernel pidfd требует явного close, поддержка зависит от ядра и прав. Ошибки, в т.ч. ENOSYS, сохраняются. | `tests/std_os_linux_tests.rs` |
| `pidfd_process_id` | Pure accessor сохранённого номинального PID, не проверяет live fd и не является проверкой идентичности или вызовом ядра. | `tests/std_os_linux_tests.rs` |
| `pidfd_send_signal`, `pidfd_close` | Closed Signal, null siginfo/flags; send не повторяет EINTR. Close делегирует обычному close; копии PidFd не инвалидируются. | `tests/std_os_linux_tests.rs` |
| `argv_append` | Builds bounded NUL-separated argv in initialized writable bytes, validates used, the final prefix terminator, capacity, entry/byte limits and argument NUL before mutation. Supports overlapping slices by snapshotting the argument in a bounded 65536-byte stack buffer. Empty/non-UTF-8 arguments are allowed. Does not launch or validate an executable. Errors leave output unchanged. | `tests/linux_process_stage5_tests.rs` |
| `run` | Синхронный validated byte path и NUL-separated argv, три borrowed stdio FD; fork/execve с **пустым env**, exact-PID wait with EINTR retry; successful wait reaps, a non-EINTR wait failure does not guarantee reaping; prior error-pipe failure has precedence; `Err(-errno)` отделён от `Exited`/`Signaled`. Internal duplicated FDs и pipe скрыты; cleanup contract и приоритет ошибок см. `docs/GOLDA_R1_PROCESS.md`, нельзя обобщать до гарантии сообщения всех ошибок cleanup. | `tests/process_runtime_tests.rs`, `tests/std_os_linux_tests.rs` |

## Descriptor duplication, pipes and bounded file I/O

All below are Linux x86-64 only; the borrowed FD domain is `0..=INT_MAX`, invalid local FDs yield `-EBADF`. New descriptors are copyable integers, **not** linear owners: close each exactly once and never use stale copies. Blocking and partial transfers depend on the underlying descriptor; pipes may raise SIGPIPE on write.

| API | Contract | Evidence |
|---|---|---|
| `dup_cloexec` | `fcntl(F_DUPFD_CLOEXEC, 0)` returns a new explicitly closed FD sharing the open-file description, including file offset and file status flags. Atomic CLOEXEC. EINTR returned, no retry. | `tests/linux_fd_io_tests.rs` |
| `dup3_cloexec` | `dup3(source,destination,O_CLOEXEC)`, distinct validated descriptors required; success atomically closes/replaces destination. Caller must not use stale destination aliases, and must coordinate all users; no linear lifecycle guarantee. EINTR returned without retry. | `tests/linux_fd_io_tests.rs` |
| `pipe` | `pipe2(O_CLOEXEC` plus `O_NONBLOCK` if requested`)`; both returned `PipeEnds` descriptors must be closed independently. On kernel failure no result descriptor is published. EINTR returned without retry. EOF after all writers close; `EAGAIN` on empty nonblocking pipe; possible SIGPIPE. | `tests/linux_fd_io_tests.rs` |
| `pread`, `pwrite` | One checked slice, offset/count within slice, and nonnegative signed 64-bit file offset. Retry EINTR; short I/O is successful and return count. File position is not changed. Linux `pwrite` on `O_APPEND` descriptors may append regardless of offset. On error do not assume output unchanged; zero count still reaches kernel. | `tests/linux_fd_io_tests.rs` |
| `readv2`, `writev2` | Exactly two initialized checked byte slices, kernel-private iovec[2], one syscall (except retry after EINTR). Return total byte count, including partial progress spanning views; read does not initialize untouched tail, and output on error is not promised unchanged. Buffers must remain live, writable for read, and obey borrow rules. `writev2` can raise SIGPIPE. | `tests/linux_fd_io_tests.rs` |
| `fsync`, `fdatasync` | Borrowed validated FD, returns kernel result or negative errno; EINTR is propagated without automatic retry. Success reflects filesystem/kernel semantics, not a universal crash-durability guarantee. | `tests/linux_fd_io_tests.rs` |

The O0–O3 tests exercise roundtrip, O_NONBLOCK, shared offset, bounds, target restrictions, stale views, forged SIR, injected EINTR and traced syscall flags. Ptrace injection skips the kernel call and is not real-signal delivery; filesystem and kernel conditions can affect actual semantics.

## `std.mem` page mapping

`map_pages` создаёт anonymous private mapping с opaque линейным `MappedPages`;
логическая длина отличается от page-rounded внутреннего extent. Пустой owner
при ошибке требует корректного cleanup. `protect_pages` потребляет owner и
возвращает новый в обоих случаях, status сообщает errno; `unmap_pages` потребляет
owner и возвращает `PageUnmapResult::Unmapped` либо `Failed(owner, errno)`.
`mapped_len`, `mapped_read`, `mapped_write` используют живой owner; access и
логические границы проверяются. `PageAccess` — None/Read/ReadWrite, не Execute.
`advise_pages` заимствует owner и принимает только `PageAdvice` Normal/Random/Sequential;
весь округлённый payload, без metadata; 0 или -errno, empty owner — -EINVAL,
ошибка не потребляет owner. Это hint без гарантии эффекта, без retry; Linux x86-64 only.
Подробные status/bounds/failure contracts — `docs/LINUX_PAGE_MAPPING_DESIGN.md`;
проверки ownership и native x86 — `tests/page_mapping_runtime_tests.rs`.
Экспериментальные AArch64/RISC-V64 имеют только cross-compile evidence.

## Переходы и минимальная матрица тестов для новой операции

Любой новый контракт должен до реализации назвать: entry validation и порядок
ошибок; размеры/выравнивание и проверку переполнения; borrowed/consumed/result
owners; изменения памяти на success и failure; partial progress/EOF/zero length;
EINTR и побочные эффекты; блокирование/deadline/cancellation; CLOSE/exec/fork
наследование FD; ABI/layout и gates; kernel-version/permission errors; recovery
и cleanup, включая первичную и вторичную ошибку. Если нельзя выразить данные или
lifetime типизированно, операция остаётся закрытой до отдельного дизайна.

Для нового API требуются позитивный native x86 execution, boundary/overflow и
плохие типы/slices, kernel failure, ownership и cleanup на каждом переходе,
неподдерживаемые target gates, проверки O0–O3, а также отдельная проверка
optimizer/effect/alias model. Retry следует подтверждать детерминированной
инъекцией, когда она возможна, и честно помечать неподтверждённые ветви.
Текущий `tests/linux_safe_wrapper_tests.rs` запускает test-only ptrace injector:
он подставляет `-EINTR` без вызова ядра, подтверждая число syscall/retry, но не
моделируя реальную доставку сигнала или его побочные эффекты. Тест требует
разрешённый `ptrace` дочернего процесса; в средах с запрещённым ptrace он
завершится ошибкой, а не будет объявлен успешно пройденным.

Numeric address parsing: `ipv4_parse` and `ipv6_parse` accept strict ASCII byte slices and return typed network-significance values or `Err(-EINVAL)` without I/O. IPv6 compression and an embedded strict IPv4 tail are accepted; DNS, brackets, ports, scope suffixes and CIDR are not. `tests/ip_address_parse_tests.rs` compares valid vectors with Rust and rejects malformed cases at O0–O3.

Numeric address formatting: `ipv4_format` and `ipv6_format` write ASCII into a caller-provided byte slice, without a terminator, returning the number of bytes written. Insufficient space returns `Err(-ENOSPC)` without modifying the buffer. IPv6 emits eight lowercase groups without compression or a scope suffix. `tests/ip_address_parse_tests.rs` validates round trips and short-buffer behavior at O0–O3.

## DNS

`dns_lookup_ipv4`, `dns_lookup_ipv6`, `dns_lookup_ipv4_via_ipv6`, and `dns_lookup_ipv6_via_ipv4` use explicitly supplied numeric endpoints and positive per-I/O socket timeouts to query one A or AAAA address. DNS labels are bounded ASCII; an optional final dot is accepted. A connected UDP socket filters the source; `/dev/urandom` provides the transaction ID; reply ID, question, opcode, class, owner and bounds are checked. Truncated UDP falls back to TCP with checked length framing and exact reads, limited to 4096 bytes. CNAME follow-up queries are bounded to eight aliases. NXDOMAIN/no matching record: -ENOENT; SERVFAIL or socket timeout: -EAGAIN; refused: -EACCES; malformed: -EPROTO; size limit: -EMSGSIZE; CNAME limit: -ELOOP. System errors propagate and an internal close failure takes precedence. Timeouts are per operation, not a total deadline. Temporary resources close on all paths; the pre-existing file-open helper does not guarantee CLOEXEC during concurrent exec. There is no DNSSEC authentication, encrypted DNS, IDNA, NSS or caching.

`dns_parse_resolver_config` scans a supplied slice for the first usable numeric nameserver; `dns_system_resolver` accepts `/etc/resolv.conf` up to 4096 bytes (reading a 4097th byte to detect overflow) and returns that server on port 53, or -E2BIG for a larger file. Scope suffixes are unsupported. `dns_config_lookup_ipv4` and `dns_config_lookup_ipv6` apply a supplied config and port; `dns_system_lookup_ipv4` and `dns_system_lookup_ipv6` read the system file and use port 53. These functions try up to three numeric nameservers in order on transient errors, but do not retry another server on NXDOMAIN/no answer. The last `search` or `domain` directive is used; search is limited to six suffixes, and `options ndots` is limited to 0–15 (default 1). Absolute names ending in a dot bypass search. Other resolver options are ignored. Per-operation timeouts can accumulate across nameservers, search candidates, aliases and TCP reads. Native mock UDP/TCP, failover/search, malformed response, CNAME, timeout, config, target-gating and descriptor tests: `tests/dns_tests.rs`.

`hosts_lookup_ipv4` and `hosts_lookup_ipv6` scan a caller-supplied hosts-format slice for the first address of the requested family with a matching ASCII-case-insensitive alias; comments and optional final dots are handled, malformed records skipped. `resolve_system_ipv4` and `resolve_system_ipv6` require a positive timeout and try a numeric literal, then `/etc/hosts` (maximum 16384 bytes), then the DNS system lookup. A missing hosts file or absent matching name falls through; other I/O errors and oversize files propagate. This fixed file-first order is not NSS and does not apply DNS search suffixes to hosts-file names. `tests/hosts_resolution_tests.rs` covers parser and native system behavior on O0–O3; test-only ptrace substitutes oversize reads, read errors and close errors and does not reproduce actual kernel side effects.

## System information, priority, scheduling & capability queries (Linux x86-64)

All 12 APIs below are read-only, gated to Linux x86-64 (`E0902` on all other targets), use private initialized staging buffers inside `runtime/std_os_linux.gld`, never retry `EINTR`, and never expose raw pointers or setters. Numeric PID/ID parameters are validated as `0 <= id <= 2147483647` (`INT_MAX`) before entering the kernel to prevent silent 64-bit truncation; rejected inputs return local `Err(-22)` (`-EINVAL`) before any syscall.

| API | Syscall | x86-64 layout / staging | Raw vs normalized return & errors |
|---|---|---|---|
| `getcpu()` | `SYS_getcpu` (309) | Private 8-byte buffer (`cpu: u32@0`, `node: u32@4`), `tcache = NULL` | `Result[CpuLocation, int]`; negative errno propagated |
| `sysinfo()` | `SYS_sysinfo` (99) | Private 112-byte `struct sysinfo` (`uptime: i64@0`, `loads[3]: u64@8`, `totalram@32`, `freeram@40`, `sharedram@48`, `bufferram@56`, `totalswap@64`, `freeswap@72`, `procs: u16@80`, `totalhigh@88`, `freehigh@96`, `mem_unit: u32@104`) | `Result[SysInfo, int]`; units are Linux kernel seconds / fixed-point load averages / `mem_unit` bytes |
| `times()` | `SYS_times` (100) | Private 32-byte `struct tms` (`utime@0`, `stime@8`, `cutime@16`, `cstime@24`, all `i64` clock ticks) | `Result[ProcessTimes, int]`; raw `ticks` treated as error only in `-4095..=-1` |
| `getpriority(PriorityWhich, who)` | `SYS_getpriority` (140) | Closed `PriorityWhich` (`Process=0`, `ProcessGroup=1`, `User=2`), `who` in `0..=INT_MAX` | `Result[int, int]`; raw kernel value `20 - nice` in `[1, 40]` is normalized to nice `[-20, 19]`; outside `[1, 40]` returns `-EINVAL` |
| `ioprio_get(IoPrioWhich, who)` | `SYS_ioprio_get` (252) | Closed `IoPrioWhich` (`Process=1`, `ProcessGroup=2`, `User=3`), `who` in `0..=INT_MAX` | `Result[IoPriority, int]`; decodes `class_id = raw >> 13`, `level = raw & 0x1fff` |
| `sched_getscheduler(pid)` | `SYS_sched_getscheduler` (145) | `pid` in `0..=INT_MAX` | `Result[SchedPolicyInfo, int]`; `policy = raw & 0x3fffffff`, `reset_on_fork = 1` if `SCHED_RESET_ON_FORK` (`0x40000000`) is set else `0` |
| `sched_getparam(pid)` | `SYS_sched_getparam` (143) | Private 4-byte `struct sched_param` (`sched_priority: i32@0`), `pid` in `0..=INT_MAX` | `Result[int, int]` |
| `sched_get_priority_min(SchedPolicy)` | `SYS_sched_get_priority_min` (147) | Closed `SchedPolicy` (`Normal=0`, `Fifo=1`, `Rr=2`, `Batch=3`, `Idle=5`, `Deadline=6`) | `Result[int, int]` |
| `sched_get_priority_max(SchedPolicy)` | `SYS_sched_get_priority_max` (146) | Closed `SchedPolicy` (`Normal=0`, `Fifo=1`, `Rr=2`, `Batch=3`, `Idle=5`, `Deadline=6`) | `Result[int, int]` |
| `sched_rr_get_interval(pid)` | `SYS_sched_rr_get_interval` (148) | Private 16-byte `struct timespec` (`seconds: i64@0`, `nanoseconds: i64@8`), `pid` in `0..=INT_MAX` | `Result[Timespec, int]`; validates `seconds >= 0` and `0 <= nanoseconds < 1_000_000_000` |
| `sched_getattr(pid)` | `SYS_sched_getattr` (315) | Versioned private 56-byte `struct sched_attr`, `flags = 0` in `r10`, `pid` in `0..=INT_MAX` | `Result[SchedAttr, int]`; requires kernel `out_size >= 48`; reads `util_min@48`/`util_max@52` only when `out_size >= 56` |
| `capget(pid)` | `SYS_capget` (125) | Private 32-byte staging (`__user_cap_header_struct` 8B with `_LINUX_CAPABILITY_VERSION_3 = 0x20080522` + 2×12B `__user_cap_data_struct`), `pid` in `0..=INT_MAX` | `Result[Capabilities, int]`; rejects version mismatch with `-EINVAL`; combines low/high 32-bit words into 64-bit `effective`, `permitted`, `inheritable` masks |
