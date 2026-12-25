# Сопоставление Zig `std.os.linux` и Golda — Linux x86-64

Источник перечня — фрагмент, присланный пользователем в обсуждении; версия Zig и заголовков в нём не указана. Имена вручную перенесены в генератор [`tools/zig_linux_comparison.py`](../tools/zig_linux_comparison.py); это снимок именно перечня, а не полный каталог Zig или подтверждение версии. Подсчёт совместимости по строкам некорректен.

Статусы: **частично** — ограниченный аналог/семейство, не идентичный ABI; **нет** — в проверенном публичном каталоге `std.os` нет указанной поверхности (другие модули могли не проверяться); **только внутреннее использование** — инвентаризация нашла runtime-путь, не публичный аналог; **сознательно не предоставляется** — зафиксированное текущее решение, а не утверждение о вечном запрете. Имена одинаковых констант помечены **частично**, поскольку их значения с версией Zig из фрагмента независимо не сверены. Статус «есть аналог» требует проверки семантики, ABI и ошибок и здесь не выставляется автоматически.

Проверены регистрация и константы [`src/std_catalog.rs`](../src/std_catalog.rs), фасад [`runtime/std_os_linux.gld`](../runtime/std_os_linux.gld), [контракты](LINUX_WRAPPER_CONTRACTS.md) и [инвентаризация syscall](LINUX_SYSCALL_INVENTORY.md). Последняя отражает только Linux UAPI 6.1.174; более новые имена не считаются невозможными на Linux. В перечне Zig встречаются структуры, функции и глобальные значения; совпадение имени не доказывает одинаковое поведение. `std.mem` указан явно, когда аналог расположен вне `std.os`.

## Функции
| Zig | Статус | Аналог или ограничение | Код / основание |
|---|---|---|---|
| `CPU_COUNT` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `accept` | частично | `socket_accept`; только IPv4/IPv6 stream, CLOEXEC, адрес peer не возвращается | [socket_accept](../runtime/std_os_linux.gld#L1799); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `accept4` | частично | `socket_accept`; только IPv4/IPv6 stream, фиксированный CLOEXEC; flags не принимаются | [socket_accept](../runtime/std_os_linux.gld#L1799); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `access` | частично | ACCESS: std.os.access_bytes (raw mode closed to F_OK/R_OK/W_OK/X_OK, real-uid kernel semantics); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `acct` | сознательно не предоставляется | ACCT: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `bind` | частично | `socket_bind_ipv4/socket_bind_ipv6`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_bind_ipv4](../runtime/std_os_linux.gld#L1734), [socket_bind_ipv6](../runtime/std_os_linux.gld#L1720); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `bpf` | сознательно не предоставляется | BPF: Нет общего API: verifier, privileges и typed memory policy; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `brk` | сознательно не предоставляется | BRK: Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `cachestat` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `capget` | частично | `capget`; только _LINUX_CAPABILITY_VERSION_3: effective/permitted/inheritable по двум 32-битным словам (capabilities 0..63); bounding set не экспонируется; pid строго 0..INT_MAX без усечения, EINTR перезапускается | [capget](../runtime/std_os_linux.gld#L4353); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `capset` | сознательно не предоставляется | CAPSET: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `chdir` | сознательно не предоставляется | CHDIR: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `chmod` | частично | CHMOD: std.fs.host_chmod; классификация инвентаря H, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `chown` | сознательно не предоставляется | CHOWN: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `chroot` | сознательно не предоставляется | CHROOT: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `clock_getres` | частично | `std.os.clock_getres`; нужна отдельная проверка совпадения семантики | [clock_getres](../runtime/std_os_linux.gld#L1425); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `clock_gettime` | частично | `clock_gettime`; только realtime/monotonic/boottime; Timespec Golda | [clock_gettime](../runtime/std_os_linux.gld#L1337); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `clock_nanosleep` | частично | `std.os.clock_nanosleep`; нужна отдельная проверка совпадения семантики | [clock_nanosleep](../runtime/std_os_linux.gld#L1442); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `clock_settime` | сознательно не предоставляется | CLOCK_SETTIME: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `clone` | сознательно не предоставляется | CLONE: Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `clone2` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `clone5` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `close` | частично | `std.os.close`; нужна отдельная проверка совпадения семантики | [close](../runtime/std_os_linux.gld#L891); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `close_range` | только внутреннее использование | CLOSE_RANGE: process runner sets CLOEXEC; классификация инвентаря I, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `connect` | частично | `socket_connect_ipv4/socket_connect_ipv6`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_connect_ipv4](../runtime/std_os_linux.gld#L1727), [socket_connect_ipv6](../runtime/std_os_linux.gld#L1713); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `copy_file_range` | частично | `std.os.copy_file_range`; нужна отдельная проверка совпадения семантики | [copy_file_range](../runtime/std_os_linux.gld#L1056); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `create` | частично | `create_new_bytes`; O_EXCL/O_NOFOLLOW, mode 0600; не общий creat | [create_new_bytes](../runtime/std_os_linux.gld#L744); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `dup` | частично | `dup_cloexec`; fcntl F_DUPFD_CLOEXEC, не raw dup; общая open-file description | [dup_cloexec](../runtime/std_os_linux.gld#L870); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `dup2` | только внутреннее использование | DUP2: process runner stdio setup; классификация инвентаря I, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `dup3` | частично | `dup3_cloexec`; только O_CLOEXEC; успех заменяет destination и делает его старые копии недействительными | [dup3_cloexec](../runtime/std_os_linux.gld#L862); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `epoll_create` | сознательно не предоставляется | EPOLL_CREATE: Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement); Legacy epoll_create(2); std.os.epoll_open uses epoll_create1 with CLOEXEC instead; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `epoll_create1` | частично | `epoll_open`; закрытый CLOEXEC-флаг; копируемый handle, явный close | [epoll_open](../runtime/std_os_linux.gld#L3645); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `epoll_ctl` | частично | `epoll_add/epoll_modify/epoll_remove`; закрытые операции ADD/DEL/MOD и типизированный EpollInterest; пустая маска -EINVAL | [epoll_add](../runtime/std_os_linux.gld#L3651), [epoll_modify](../runtime/std_os_linux.gld#L3660), [epoll_remove](../runtime/std_os_linux.gld#L3669); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `epoll_pwait` | частично | `epoll_pwait`; как epoll_wait плюс закрытый набор Signal до 64 элементов | [epoll_pwait](../runtime/std_os_linux.gld#L3685); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `epoll_wait` | частично | `epoll_wait`; приватный packed-буфер 12 байт на событие; finite timeout не перезапускается на EINTR | [epoll_wait](../runtime/std_os_linux.gld#L3676); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `errno` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `eventfd` | частично | `eventfd_open/eventfd_open_nonblocking`; закрытые режимы counter/semaphore; фиксированный CLOEXEC | [eventfd_open](../runtime/std_os_linux.gld#L3130), [eventfd_open_nonblocking](../runtime/std_os_linux.gld#L3138); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `execve` | частично | `run`; синхронный run; нет произвольного envp | [run](../runtime/std_os_linux.gld#L3460); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `execveat` | частично | `run_at`; std.os.run_at: синхронный dirfd-раннер с AT_EMPTY_PATH-фолбэком, пустое окружение, закрытые stdin/stdout/stderr (слово >=2^21 -> -9); отсутствующий путь -> -2; произвольный envp не экспонируется | [run_at](../runtime/std_os_linux.gld#L3475); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `exit` | сознательно не предоставляется | EXIT: Thread exit or thread-directed legacy signal lacks a safe thread lifecycle contract; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `exit_group` | частично | `exit intrinsic`; встроенный exit; отдельный syscall wrapper не предоставляется | [исходник](../src/std_catalog.rs); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `faccessat` | частично | FACCESSAT: std.os.faccessat_bytes (typed DirFd, mode closed, flags closed to AT_EACCESS/AT_SYMLINK_NOFOLLOW/AT_EMPTY_PATH); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fadvise` | частично | FADVISE64: std.os.fadvise64 (Fadvise Normal/Random/Sequential/WillNeed/DontNeed/NoReuse closed to 0..5; length 0 = to EOF); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fallocate` | частично | `std.os.fallocate`; нужна отдельная проверка совпадения семантики | [fallocate](../runtime/std_os_linux.gld#L953); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `fanotify_init` | сознательно не предоставляется | FANOTIFY_INIT: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fanotify_mark` | сознательно не предоставляется | FANOTIFY_MARK: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fchdir` | сознательно не предоставляется | FCHDIR: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fchmod` | частично | `std.os.fchmod`; нужна отдельная проверка совпадения семантики | [fchmod](../runtime/std_os_linux.gld#L4567); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `fchmodat` | частично | FCHMODAT: std.os.fchmodat_bytes (path-based mode change over typed DirFd; flags closed to AT_SYMLINK_NOFOLLOW); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fchmodat2` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `fchown` | частично | `std.os.fchown`; нужна отдельная проверка совпадения семантики | [fchown](../runtime/std_os_linux.gld#L4579); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `fchownat` | частично | FCHOWNAT: std.os.fchownat_bytes (path ownership over typed DirFd; flags closed to AT_SYMLINK_NOFOLLOW/AT_EMPTY_PATH); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fcntl` | частично | FCNTL: std.os.dup_cloexec, memfd_seals/memfd_add_seal, socket_nonblocking/eventfd_nonblocking; process runner validates/duplicates descriptors; классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fdatasync` | частично | `fdatasync`; ошибки включая EINTR возвращаются без retry | [fdatasync](../runtime/std_os_linux.gld#L884); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `fgetxattr` | частично | `xattr_get`; только имена user.* и буферы до 65536 байт | [xattr_get](../runtime/std_os_linux.gld#L2856); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `flistxattr` | частично | `xattr_list`; буфер до 65536 байт; возвращает видимые namespaces | [xattr_list](../runtime/std_os_linux.gld#L2879); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `flock` | частично | `std.os.flock`; нужна отдельная проверка совпадения семантики | [flock](../runtime/std_os_linux.gld#L1022); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `fork` | частично | `run`; синхронный run; собственный код в дочернем процессе не возвращается | [run](../runtime/std_os_linux.gld#L3460); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `fremovexattr` | частично | `xattr_remove`; только имена user.* | [xattr_remove](../runtime/std_os_linux.gld#L2873); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `fsconfig` | сознательно не предоставляется | FSCONFIG: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fsetxattr` | частично | `xattr_set`; только имена user.* и закрытый XattrSetMode | [xattr_set](../runtime/std_os_linux.gld#L2866); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `fsmount` | сознательно не предоставляется | FSMOUNT: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fsopen` | сознательно не предоставляется | FSOPEN: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fspick` | сознательно не предоставляется | FSPICK: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `fsync` | частично | `fsync`; ошибки включая EINTR возвращаются без retry | [fsync](../runtime/std_os_linux.gld#L877); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `ftruncate` | частично | `truncate`; проверяемый неотрицательный размер и FD | [truncate](../runtime/std_os_linux.gld#L910); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `futex` | частично | FUTEX: std.mem.futex_wake (mapped-slot u32 owner pins the address; count <0 or >INT_MAX -> -EINVAL; wake 0 = 0); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `futex2_requeue` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `futex2_wait` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `futex2_waitv` | частично | `std.mem.futex_waitv`; std.mem.futex_waitv: одна запись, private FUTEX_32; val упаковывается в u32, offset кратен 4 и off+4 <= capacity; count вне [0, INT_MAX] -> -22; несовпадение значения -11; таймаут -110 | [std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md) |
| `futex2_wake` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `futex_3arg` | частично | FUTEX: std.mem.futex_wake (mapped-slot u32 owner pins the address; count <0 or >INT_MAX -> -EINVAL; wake 0 = 0); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `futex_4arg` | частично | FUTEX: std.mem.futex_wake (mapped-slot u32 owner pins the address; count <0 or >INT_MAX -> -EINVAL; wake 0 = 0); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `futimens` | частично | `utimensat`; std.os.utimensat через dirfd + путь (AT_EMPTY_PATH для дескриптора); отдельного fd-фасада нет | [utimensat](../runtime/std_os_linux.gld#L3604); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getcpu` | частично | `getcpu`; CpuLocation (cpu,node) из двух u32 ядра; tcache всегда NULL (без пользовательского кэша); staging предзаполняется sentinel-ом и проверяется перезапись, EINTR перезапускается как идемпотентный запрос | [getcpu](../runtime/std_os_linux.gld#L3982); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getcwd` | частично | GETCWD: std.os.getcwd_bytes (capacity2..4096, NUL-terminated path, EINTR retry); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `getdents` | частично | `read_dir`; getdents64, сырые байты, не старый ABI getdents | [read_dir](../runtime/std_os_linux.gld#L926); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getdents64` | частично | `read_dir`; getdents64, сырые байты; разбор записей отдельно | [read_dir](../runtime/std_os_linux.gld#L926); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getegid` | частично | `getegid`; закрытый effective-gid; числовой id не доказывает членство или живучесть | [getegid](../runtime/std_os_linux.gld#L3285); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `geteuid` | частично | `geteuid`; закрытый effective-идентификатор; числовой id не доказывает владение или живучесть | [geteuid](../runtime/std_os_linux.gld#L3277); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getgid` | частично | `getgid`; закрытый gid; числовой id не доказывает членство в группе у другого процесса | [getgid](../runtime/std_os_linux.gld#L3281); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getgroups` | частично | `getgroups/getgroups_count`; слоты= len/4 без умножения (защита от переполнения), слишком маленький буфер — Err(-22); count-запрос getgroups_count не атомарен с fill | [getgroups](../runtime/std_os_linux.gld#L3371), [getgroups_count](../runtime/std_os_linux.gld#L3380); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getitimer` | сознательно не предоставляется | GETITIMER: Process-wide signal/clock state or callback ABI not safely modeled; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `getpeername` | частично | `socket_peer_ipv4/socket_peer_ipv6`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_peer_ipv4](../runtime/std_os_linux.gld#L1765), [socket_peer_ipv6](../runtime/std_os_linux.gld#L1783); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getpgid` | частично | `getpgid`; любой pid вне0..=INT_MAX (отрицательный или > INT_MAX) отклоняется локально (-EINVAL) без syscall — ядро молча усекает pid_t вне окна с обеих сторон (2^32 и -2^32 ->0 = self, -2^32+live_pid -> живой pid, -1 -> ядро ESRCH, не EINVAL); raw-хелпер применяет то же окно; ESRCH ядра выводится как Err; идентификаторы перераспределяются | [getpgid](../runtime/std_os_linux.gld#L3317); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getpid` | частично | `current_pid`; номинальный ProcessId | [current_pid](../runtime/std_os_linux.gld#L3187); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getppid` | частично | `getppid`; pid предка в своём PID-namespace; 0 только если предок вне видимого namespace; осиротевший в том же namespace получает pid reapера (обычно 1), не 0; числовой pid не доказывает живучесть предка | [getppid](../runtime/std_os_linux.gld#L3289); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getrandom` | частично | `getrandom`; закрытый GetrandomFlags (GRND_NONBLOCK/GRND_RANDOM/GRND_INSECURE; INSECURE — Linux 5.6+, до инициализации CSPRNG, не для секретов, на ядрах без флага — возможен EINVAL; GRND_RANDOM не действует с Linux 5.6), буфер вызывающего заполняется на месте, Ok(n) контракт частичного результата (в т.ч. короткие чтения), EINTR без рестарта, локальные отказы до syscall не трогают буфер | [getrandom](../runtime/std_os_linux.gld#L1315); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getresgid` | частично | `getresgid`; приватный буфер ровно12 байт под три id, Result вместо паники; подменённый результат не декодируется | [getresgid](../runtime/std_os_linux.gld#L3348); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getresuid` | частично | `getresuid`; приватный буфер ровно12 байт под три id, Result вместо паники; подменённый результат не декодируется | [getresuid](../runtime/std_os_linux.gld#L3340); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getrlimit` | частично | `getrlimit`; только чтение: prlimit64(pid0, new=NULL),16-байтовая запись, RlimitKind закрыт; сеттеров и setrlimit нет | [getrlimit](../runtime/std_os_linux.gld#L3393); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getrusage` | частично | `getrusage`; RUSAGE_SELF only (RUSAGE_CHILDREN не предоставляется — зависит от порядка reap), запись ровно144 байта под раскладку ядра, Result вместо нулей | [getrusage](../runtime/std_os_linux.gld#L3427); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getsid` | частично | `getsid`; pid=0 адресует вызывающего; любой pid вне0..=INT_MAX отклоняется локально (тот же guard, что у getpgid, включая raw-хелпер), ESRCH выводится как Err; атомарности с getpgid нет | [getsid](../runtime/std_os_linux.gld#L3325); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getsockname` | частично | `socket_local_ipv4/socket_local_ipv6`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_local_ipv4](../runtime/std_os_linux.gld#L1756), [socket_local_ipv6](../runtime/std_os_linux.gld#L1774); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getsockopt` | частично | `socket_error`; доступен только SO_ERROR, чтение сбрасывает ошибку | [socket_error](../runtime/std_os_linux.gld#L2050); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `gettid` | частично | `gettid`; нить вызывающего; равен pid только для главной нити; числовой tid не доказывает владение или живучесть нити | [gettid](../runtime/std_os_linux.gld#L3293); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `gettimeofday` | сознательно не предоставляется | GETTIMEOFDAY: Legacy time interface: prefer typed clock and wait operations; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `getuid` | частично | `getuid`; закрытый неотрицательный идентификатор; числовой uid не доказывает владение или живучесть процесса | [getuid](../runtime/std_os_linux.gld#L3273); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `getxattr` | частично | GETXATTR: std.os.xattr_path_get (user.* name revalidated, private NUL-terminated path copy, bounded output <=65536, size-0 query, EINTR retried); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `inotify_add_watch` | частично | `inotify_add`; закрытый набор масок и байтовый путь | [inotify_add](../runtime/std_os_linux.gld#L3021); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `inotify_init1` | частично | `inotify_open`; фиксированный CLOEXEC и NONBLOCK | [inotify_open](../runtime/std_os_linux.gld#L3015); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `inotify_rm_watch` | частично | `inotify_remove`; проверка source FD; копии watch могут устареть | [inotify_remove](../runtime/std_os_linux.gld#L3039); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `io_uring_enter` | сознательно не предоставляется | IO_URING_ENTER: Нет общего API: shared rings и ownership; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `io_uring_register` | сознательно не предоставляется | IO_URING_REGISTER: Нет общего API: registered resources и ownership; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `io_uring_setup` | сознательно не предоставляется | IO_URING_SETUP: Нет общего API: shared rings и ownership; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `ioctl` | сознательно не предоставляется | IOCTL: Нет общего API: device-specific layout и request encoding; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `kill` | частично | `send_signal`; только положительный ProcessId и закрытый Signal | [send_signal](../runtime/std_os_linux.gld#L3213); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `lchown` | частично | LCHOWN: std.os.lchown_bytes (ownership change without following the final symlink); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `lgetxattr` | частично | LGETXATTR: std.os.xattr_lpath_get (link itself; same bounds and EINTR policy as xattr_path_get); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `link` | сознательно не предоставляется | LINK: Limited higher-level alternative exists; no general raw variant; std.os.link_bytes/linkat_bytes provide the checked path subset via linkat with AT_FDCWD; no direct link syscall; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `linkat` | частично | LINKAT: std.os.link_bytes/linkat_bytes; typed DirFd and LinkFollow, raw flags closed to {0, AT_SYMLINK_FOLLOW}; классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `listen` | частично | `socket_listen`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_listen](../runtime/std_os_linux.gld#L1792); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `listxattr` | частично | LISTXATTR: std.os.xattr_path_list (bounded output <=65536, size-0 query, EINTR retried); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `llistxattr` | частично | LLISTXATTR: std.os.xattr_lpath_list (link itself; bounded output, size-0 query, EINTR retried); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `llseek` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `lremovexattr` | частично | LREMOVEXATTR: std.os.xattr_lpath_remove (link itself; never retried); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `lseek` | частично | `seek`; только три SeekOrigin и проверяемый FD | [seek](../runtime/std_os_linux.gld#L898); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `lsetxattr` | частично | LSETXATTR: std.os.xattr_lpath_set (link itself; closed mode flags; never retried); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `madvise` | частично | `std.mem.advise_pages`; только Normal/Random/Sequential и весь owner | [std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md) |
| `map_shadow_stack` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `memfd_create` | частично | `memfd_open`; фиксированные CLOEXEC и ALLOW_SEALING; имя ограничено | [memfd_open](../runtime/std_os_linux.gld#L3092); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `mincore` | частично | `std.mem.mincore`; std.mem.mincore: вектор резидентности ограничен 4096 слотами (16 MiB) и обязан равняться len/4096; copy-out только при успехе; EINTR повторяется до публикации | [std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md) |
| `mkdir` | частично | `mkdir_bytes`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [mkdir_bytes](../runtime/std_os_linux.gld#L756); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `mkdirat` | частично | MKDIRAT: std.os.mkdirat_bytes (dirfd variant of mkdir_bytes; mode closed to 0..=0o7777); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `mknod` | сознательно не предоставляется | MKNOD: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `mknodat` | сознательно не предоставляется | MKNODAT: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `mlock` | частично | `std.mem.mlock`; std.mem.mlock: только линейный owner и страницно-выровненный диапазон внутри логических байтов; EPERM/ENOMEM выводятся как есть, без повтора | [std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md) |
| `mlock2` | частично | MLOCK2: std.mem.mlock2 (onfault bool forwards MLOCK_ONFAULT; page-aligned range inside the logical mapping; kernel errors surface as-is); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `mlockall` | сознательно не предоставляется | MLOCKALL: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `mmap` | частично | `std.mem.map_pages`; только анонимные private pages, линейный owner; нет адреса или fd | [std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md) |
| `mount` | сознательно не предоставляется | MOUNT: Нет общего API: privileges, namespaces и platform policy; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `mount_setattr` | сознательно не предоставляется | MOUNT_SETATTR: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `move_mount` | сознательно не предоставляется | MOVE_MOUNT: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `mprotect` | частично | `std.mem.protect_pages`; закрытые PageAccess и операция на всём owner | [std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md) |
| `mremap` | сознательно не предоставляется | MREMAP: Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `mseal` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `msync` | частично | `std.mem.msync`; std.mem.msync: только MsSync Sync/Async/Invalidate (биты 4/1/2), страницно-выровненный диапазон внутри логических байтов owner; локальный -EINVAL до syscall; EINTR без повтора | [std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md) |
| `munlock` | частично | `std.mem.munlock`; std.mem.munlock: только линейный owner и страницно-выровненный диапазон внутри логических байтов; EPERM/ENOMEM выводятся как есть, без повтора | [std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md) |
| `munlockall` | сознательно не предоставляется | MUNLOCKALL: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `munmap` | частично | `std.mem.unmap_pages`; потребляет линейный owner; ошибка возвращает его обратно | [std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md) |
| `name_to_handle_at` | сознательно не предоставляется | NAME_TO_HANDLE_AT: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `nanosleep` | частично | `sleep_ms`; только sleep_ms, без точности наносекунд и remain | [sleep_ms](../runtime/std_os_linux.gld#L1408); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `open` | частично | `open_bytes`; только три OpenMode, байтовый путь до 4095 без NUL | [open_bytes](../runtime/std_os_linux.gld#L725); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `openat` | частично | `open_bytes`; только AT_FDCWD и закрытый набор OpenMode; нет произвольного dirfd | [open_bytes](../runtime/std_os_linux.gld#L725); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `pause` | сознательно не предоставляется | PAUSE: Process-wide signal/clock state or callback ABI not safely modeled; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `perf_event_open` | сознательно не предоставляется | PERF_EVENT_OPEN: Нет общего API: perf-specific ABI и permissions; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `pidfd_getfd` | частично | `pidfd_getfd`; pidfd и target закрыты в [0, INT_MAX], flags зафиксированы 0; EPERM (ptrace access) выводится без создания дескриптора | [pidfd_getfd](../runtime/std_os_linux.gld#L3561); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `pidfd_open` | частично | `pidfd_open`; flags фиксированы; явное закрытие | [pidfd_open](../runtime/std_os_linux.gld#L3219); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `pidfd_send_signal` | частично | `pidfd_send_signal`; закрытый Signal; нет произвольного siginfo | [pidfd_send_signal](../runtime/std_os_linux.gld#L3227); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `pipe` | частично | `pipe`; pipe2 с CLOEXEC; descriptor ends явно закрываются | [pipe](../runtime/std_os_linux.gld#L854); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `pipe2` | частично | `pipe`; pipe2 с CLOEXEC, только необязательный NONBLOCK | [pipe](../runtime/std_os_linux.gld#L854); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `pivot_root` | сознательно не предоставляется | PIVOT_ROOT: Нет общего API: privileges и process-wide state; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `poll` | частично | `poll_one/poll_many`; не более 64 FD, закрытые типы интересов | [poll_one](../runtime/std_os_linux.gld#L1370), [poll_many](../runtime/std_os_linux.gld#L1381); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `ppoll` | частично | `poll_one/poll_many`; не более 64 FD, нет sigmask; timeout в миллисекундах | [poll_one](../runtime/std_os_linux.gld#L1370), [poll_many](../runtime/std_os_linux.gld#L1381); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `prctl` | сознательно не предоставляется | PRCTL: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `pread` | частично | `pread`; один проверенный slice, file offset не изменяет позицию FD | [pread](../runtime/std_os_linux.gld#L834); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `preadv` | частично | `std.os.preadv`; нужна отдельная проверка совпадения семантики | [preadv](../runtime/std_os_linux.gld#L3854); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `preadv2` | частично | `std.os.preadv2`; нужна отдельная проверка совпадения семантики | [preadv2](../runtime/std_os_linux.gld#L3870); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `prlimit` | частично | PRLIMIT64: std.os.getrlimit read half: pid0, new_limit hard-wired NULL, 16-byte record; классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `process_vm_readv` | сознательно не предоставляется | PROCESS_VM_READV: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `process_vm_writev` | сознательно не предоставляется | PROCESS_VM_WRITEV: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `ptrace` | сознательно не предоставляется | PTRACE: Нет общего API: управление и память другого процесса; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `pwrite` | частично | `pwrite`; один проверенный slice; O_APPEND может игнорировать offset | [pwrite](../runtime/std_os_linux.gld#L843); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `pwritev` | частично | `std.os.pwritev`; нужна отдельная проверка совпадения семантики | [pwritev](../runtime/std_os_linux.gld#L3862); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `pwritev2` | частично | `std.os.pwritev2`; нужна отдельная проверка совпадения семантики | [pwritev2](../runtime/std_os_linux.gld#L3878); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `read` | частично | `read_some`; короткое чтение возвращается вызывающему; slice/offset/count проверяются | [read_some](../runtime/std_os_linux.gld#L784); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `readlink` | сознательно не предоставляется | READLINK: Limited higher-level alternative exists; no general raw variant; std.os.readlink_bytes/readlinkat_bytes provide the checked path subset via readlinkat with AT_FDCWD; no direct readlink syscall; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `readlinkat` | частично | READLINKAT: std.os.readlink_bytes/readlinkat_bytes; bounded output, no NUL, Fd-branch dirfd check, empty path -ENOENT; классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `readv` | частично | `readv2`; только два checked slice, один readv syscall | [readv2](../runtime/std_os_linux.gld#L820); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `reboot` | сознательно не предоставляется | REBOOT: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `recvfrom` | частично | `socket_recv_from_ipv4/socket_recv_from_ipv6`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_recv_from_ipv4](../runtime/std_os_linux.gld#L1879), [socket_recv_from_ipv6](../runtime/std_os_linux.gld#L1890); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `recvmmsg` | частично | RECVMMSG: std.os.socket_recvmmsg (two messages, one iovec each, MmsgRead lengths shape-checked, no ancillary data and no timeout; without DONTWAIT it waits for both messages); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `recvmsg` | частично | RECVMSG: std.os.socket_recvmsg (two iovecs on private msghdr, RecvMsgFlags closed subset, no ancillary data, short count = Ok(n), EINTR retried); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `removexattr` | частично | REMOVEXATTR: std.os.xattr_path_remove (user.* name; mutation never retried); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `rename` | частично | `rename_new_bytes`; только renameat2 RENAME_NOREPLACE, без перезаписи | [rename_new_bytes](../runtime/std_os_linux.gld#L750); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `renameat` | частично | `rename_new_bytes`; только renameat2 RENAME_NOREPLACE, без dirfd | [rename_new_bytes](../runtime/std_os_linux.gld#L750); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `renameat2` | частично | `rename_new_bytes`; только RENAME_NOREPLACE, без произвольных flags/dirfd | [rename_new_bytes](../runtime/std_os_linux.gld#L750); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `rmdir` | частично | `remove_dir_bytes`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [remove_dir_bytes](../runtime/std_os_linux.gld#L769); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sched_get_priority_max` | частично | `sched_get_priority_max`; закрытый SchedPolicy enum; статическая максимальная приоритетность политики | [sched_get_priority_max](../runtime/std_os_linux.gld#L4251); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sched_get_priority_min` | частично | `sched_get_priority_min`; закрытый SchedPolicy enum; статическая минимальная приоритетность политики | [sched_get_priority_min](../runtime/std_os_linux.gld#L4244); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sched_getaffinity` | только внутреннее использование | SCHED_GETAFFINITY: scheduler worker count; классификация инвентаря I, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sched_getattr` | частично | `sched_getattr`; SchedAttr по запросу 56-байтной формы (flags в запросе 0); nice — знаковый i32, priority — отдельный u32; возвращённые флаги в пределах SCHED_FLAG_ALL проходят, биты вне маски — -EIO; reported size 48..56 (48 — до-util ядра, utils тогда 0); runtime/deadline/period в ns, util_min/util_max в ppm 0..1024; неизвестная политика ядра — -EIO | [sched_getattr](../runtime/std_os_linux.gld#L4307); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sched_getparam` | частично | `sched_getparam`; возвращает int — sched_priority из 4-байтной записи; ядро не инициализирует остальные поля struct sched_param, поэтому они не экспонируются | [sched_getparam](../runtime/std_os_linux.gld#L4214); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sched_getscheduler` | частично | `sched_getscheduler`; SchedPolicy закрытый enum; SCHED_RESET_ON_FORK возвращается отдельным int-полем reset_on_fork (0/1); неизвестный код политики ядра — -EIO; EINTR перезапускается | [sched_getscheduler](../runtime/std_os_linux.gld#L4192); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sched_rr_get_interval` | частично | `sched_rr_get_interval`; валидированный Timespec (nanoseconds строго 0..1e9; нулевой квант — -EIO); приватный staging, EINTR перезапускается | [sched_rr_get_interval](../runtime/std_os_linux.gld#L4263); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sched_setaffinity` | нет | SCHED_SETAFFINITY: Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented); классификация инвентаря P, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sched_setattr` | нет | SCHED_SETATTR: Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented); классификация инвентаря P, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sched_setparam` | нет | SCHED_SETPARAM: Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented); классификация инвентаря P, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sched_setscheduler` | нет | SCHED_SETSCHEDULER: Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented); классификация инвентаря P, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sched_yield` | нет | SCHED_YIELD: Scheduler setters/affinity: typed policies, bounded CPU sets and permission errors (stage-11 read-only getters are implemented); классификация инвентаря P, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `seccomp` | сознательно не предоставляется | SECCOMP: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sendfile` | частично | `std.os.sendfile`; нужна отдельная проверка совпадения семантики | [sendfile](../runtime/std_os_linux.gld#L1046); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sendmmsg` | частично | SENDMMSG: std.os.socket_sendmmsg (two messages with one iovec each on private mmsghdrs, closed flags, short batch = Ok(n)); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sendmsg` | частично | SENDMSG: std.os.socket_sendmsg (two iovecs on private msghdr, msg_name=NULL, SendMsgFlags closed subset with NOSIGNAL bit, short count = Ok(n), EINTR retried); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sendto` | частично | `socket_send_to_ipv4/socket_send_to_ipv6`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_send_to_ipv4](../runtime/std_os_linux.gld#L1847), [socket_send_to_ipv6](../runtime/std_os_linux.gld#L1862); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `set_tid_address` | сознательно не предоставляется | SET_TID_ADDRESS: Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setegid` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `seteuid` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `setgid` | сознательно не предоставляется | SETGID: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setgroups` | сознательно не предоставляется | SETGROUPS: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setitimer` | сознательно не предоставляется | SETITIMER: Process-wide signal/clock state or callback ABI not safely modeled; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setns` | сознательно не предоставляется | SETNS: Нет общего API: namespaces и process-wide state; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setpgid` | частично | `setpgid`; оба слова закрыты в [0, INT_MAX] до syscall; EPERM/ESRCH выводятся как есть; атомарности с setsid нет | [setpgid](../runtime/std_os_linux.gld#L3490); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `setregid` | сознательно не предоставляется | SETREGID: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setresgid` | сознательно не предоставляется | SETRESGID: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setresuid` | сознательно не предоставляется | SETRESUID: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setreuid` | сознательно не предоставляется | SETREUID: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setrlimit` | частично | `setrlimit`; закрытый RlimitKind (16 вариантов) — тот же маппинг, что у getrlimit; ядро проверяет soft<=hard; EPERM выводится как есть; только текущий процесс | [setrlimit](../runtime/std_os_linux.gld#L3509); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `setsid` | частично | `setsid`; возвращает новый session id; EPERM когда вызывающий уже возглавляет группу; атомарности с setpgid нет | [setsid](../runtime/std_os_linux.gld#L3500); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `setsockopt` | частично | `socket_option/socket_extra_option/socket_timeout`; только закрытые наборы опций и таймауты | [socket_option](../runtime/std_os_linux.gld#L1816), [socket_extra_option](../runtime/std_os_linux.gld#L1826), [socket_timeout](../runtime/std_os_linux.gld#L2058); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `settimeofday` | сознательно не предоставляется | SETTIMEOFDAY: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setuid` | сознательно не предоставляется | SETUID: Privileged, global or security-sensitive state: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `setxattr` | частично | SETXATTR: std.os.xattr_path_set (XattrSetMode Upsert/Create/Replace closed to 0/1/2; mutation never retried); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `shutdown` | частично | `socket_shutdown`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_shutdown](../runtime/std_os_linux.gld#L1984); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sigaction` | сознательно не предоставляется | RT_SIGACTION: Process-wide signal/clock state or callback ABI not safely modeled; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sigaddset` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `sigaltstack` | сознательно не предоставляется | SIGALTSTACK: Process-wide signal/clock state or callback ABI not safely modeled; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sigdelset` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `sigemptyset` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `sigfillset` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `sigismember` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `signalfd` | нет | SIGNALFD4: Signal operations: typed masks/process identity and async-signal safety; классификация инвентаря P, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sigprocmask` | нет | RT_SIGPROCMASK: Signal operations: typed masks/process identity and async-signal safety; классификация инвентаря P, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sigrtmax` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `sigrtmin` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `socket` | частично | `socket_open/socket_open_ipv6`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_open](../runtime/std_os_linux.gld#L1699), [socket_open_ipv6](../runtime/std_os_linux.gld#L1706); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `socketpair` | частично | `socket_pair`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [socket_pair](../runtime/std_os_linux.gld#L1806); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `statx` | частично | `std.os.statx`; нужна отдельная проверка совпадения семантики | [statx](../runtime/std_os_linux.gld#L4454); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `symlink` | сознательно не предоставляется | SYMLINK: Limited higher-level alternative exists; no general raw variant; std.os.symlink_bytes/symlinkat_bytes provide the checked path subset via symlinkat with AT_FDCWD; no direct symlink syscall; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `symlinkat` | частично | SYMLINKAT: std.os.symlink_bytes/symlinkat_bytes; typed DirFd, byte paths; классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `sync` | сознательно не предоставляется | SYNC: System-wide filesystem operation: no general wrapper in current scope; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `syncfs` | частично | `std.os.syncfs`; нужна отдельная проверка совпадения семантики | [syncfs](../runtime/std_os_linux.gld#L1006); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `sys_riscv_hwprobe` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `sysinfo` | частично | `sysinfo`; SysInfo из фиксированной 112-байтной struct sysinfo полной машинной ширины без 32-битных масок; loads — fixed point с масштабом 65536, поля памяти — в единицах mem_unit байт; padding после mem_unit не публикуется; приватный пере-обнуляемый staging, EINTR перезапускается | [sysinfo](../runtime/std_os_linux.gld#L4019); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `tcdrain` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `tcgetattr` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `tcgetpgrp` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `tcsetattr` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `tcsetpgrp` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `tee` | частично | `std.os.tee`; нужна отдельная проверка совпадения семантики | [tee](../runtime/std_os_linux.gld#L3950); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `tgkill` | нет | TGKILL: Signal operations: typed masks/process identity and async-signal safety; классификация инвентаря P, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `timerfd_create` | частично | `timerfd_open/timerfd_open_nonblocking`; закрытые clock Monotonic/Realtime/Boottime; только CLOEXEC (+NONBLOCK) | [timerfd_open](../runtime/std_os_linux.gld#L3774), [timerfd_open_nonblocking](../runtime/std_os_linux.gld#L3785); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `timerfd_gettime` | частично | `timerfd_gettime`; проверенный TimerValue; EOVERFLOW-гард; EINTR повторяется | [timerfd_gettime](../runtime/std_os_linux.gld#L3813); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `timerfd_settime` | частично | `timerfd_settime`; ns >= 0, relative/absolute, interval; без old_value, без EINTR-ретрая | [timerfd_settime](../runtime/std_os_linux.gld#L3796); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `tkill` | сознательно не предоставляется | TKILL: Thread exit or thread-directed legacy signal lacks a safe thread lifecycle contract; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `umount` | нет | Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены | [экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md) |
| `umount2` | сознательно не предоставляется | UMOUNT2: Нет общего API: privileges, namespaces и platform policy; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `uname` | частично | UNAME: std.os.uname_bytes + typed UtsField helpers (fixed390-byte record, EINTR retry); классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `unlink` | частично | `unlink_bytes`; закрытые типы и проверяемые аргументы; не raw ABI Zig | [unlink_bytes](../runtime/std_os_linux.gld#L763); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `unlinkat` | частично | UNLINKAT: std.os.unlink_bytes/remove_dir_bytes; std.fs.host_remove; классификация инвентаря W, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `unshare` | сознательно не предоставляется | UNSHARE: Нет общего API: namespaces и process-wide state; классификация инвентаря D, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `utimensat` | частично | `utimensat`; std.os.utimensat: флаги закрыты в {0, AT_SYMLINK_NOFOLLOW, AT_EMPTY_PATH, оба}; nsec-слова проходят как есть (в т.ч. UTIME_NOW/UTIME_OMIT); packed timespec[2] запись | [utimensat](../runtime/std_os_linux.gld#L3604); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `wait4` | частично | `run`; синхронный run ожидает только запущенного им ребёнка | [run](../runtime/std_os_linux.gld#L3460); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `waitid` | нет | WAITID: Child lifecycle: owned child, exec failure, reap and cancellation contract; классификация инвентаря P, не Zig-совместимость | [инвентарь и основание](LINUX_SYSCALL_INVENTORY.md) |
| `waitpid` | частично | `run`; синхронный run ожидает только запущенного им ребёнка | [run](../runtime/std_os_linux.gld#L3460); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `write` | частично | `write_some/write_all`; slice/offset/count проверяются; короткая запись допустима; возможен SIGPIPE | [write_some](../runtime/std_os_linux.gld#L793), [write_all](../runtime/std_os_linux.gld#L802); [контракт](LINUX_WRAPPER_CONTRACTS.md) |
| `writev` | частично | `writev2`; только два checked slice, один writev syscall; SIGPIPE | [writev2](../runtime/std_os_linux.gld#L827); [контракт](LINUX_WRAPPER_CONTRACTS.md) |

## Типы
| Zig | Статус | Аналог или ограничение | Код / основание |
|---|---|---|---|
| `AI` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `BSDLY` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `CLD` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `CLOCK` | частично | `Clock` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `CLOSE_RANGE` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `CRDLY` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `CSIZE` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `E` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `EXECVEAT` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `Elf_Symndx` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FFDLY` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FSCONFIG_CMD` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FSMOUNT` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FSOPEN` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FSPICK` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FUTEX2_FLAGS` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FUTEX2_FLAGS_REQUEUE` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FUTEX2_FLAGS_WAITV` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FUTEX2_SIZE` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FUTEX_COMMAND` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FUTEX_OP` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FUTEX_WAKE_OP` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FUTEX_WAKE_OP_CMD` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `FUTEX_WAKE_OP_CMP` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `F_OWNER` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `Flock` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `HWCAP` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IFA` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IFF` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IFLA` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IORING_MSG_RING_COMMAND` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IORING_OP` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IORING_REGISTER` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IORING_RESTRICTION` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IOSQE_BIT` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IOWQ_CATEGORIES` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IO_URING_SOCKET_OP` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `ITIMER` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `IoUring` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `MAP` | частично | `MAP_* и std.mem.map_pages` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `MAP_TYPE` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `MCL` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `MLOCK` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `MOUNT_ATTR` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `MOVE_MOUNT` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `MREMAP` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `NLDLY` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `NetlinkMessageType` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `O` | частично | `OpenMode` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `P` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `POSIX_FADV` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `PR` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `PROT` | частично | `std.mem.PageAccess` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `RENAME` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `SA` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `SCHED` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `SIG` | частично | `Signal` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `SO` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `STATX` | частично | `lstat_raw/fstat_raw` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `STATX_ATTR` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `SYS` | частично | `SYS_*` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `Sigaction` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `Statx` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `Sysinfo` | частично | `SysInfo` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `T` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `TABDLY` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `TCSA` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `TFD` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `TIMER` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `TIMERFD_CLOCK` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `TP_STATUS` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `TcpRepairOption` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `V` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `VTDLY` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `addrinfo` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `blkcnt_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `blksize_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `cache_stat` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `cache_stat_range` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `cap_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `cap_user_data_t` | частично | `Capabilities (capget)` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `cap_user_header_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `cc_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `clock_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `clockid_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `cmsghdr` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `cpu_set_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `dev_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `dirent64` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `dl_phdr_info` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `epoll_data` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `epoll_event` | частично | `EpollEvent` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `f_owner_ex` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `fd_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `file_handle` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `fsid_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `futex2_waitone` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `futex_param4` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `gid_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `ifinfomsg` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `ifmap` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `ifreq` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `in6_pktinfo` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `in_pktinfo` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `in_port_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `ino_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `inotify_event` | частично | `InotifyEvent` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `io_cqring_offsets` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_sqring_offsets` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_buf` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_buf_reg` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_buf_ring` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_cqe` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_file_index_range` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_files_update` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_getevents_arg` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_napi` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_notification_register` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_notification_slot` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_params` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_probe` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_probe_op` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_recvmsg_out` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_restriction` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_rsrc_register` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_rsrc_update` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_rsrc_update2` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_sqe` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `io_uring_sync_cancel_reg` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `itimerspec` | частично | `TimerValue` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `k_sigaction` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `kernel_fsid_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `kernel_rwf` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `kernel_timespec` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `linger` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `ltchars` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `mmsghdr` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `mode_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `msghdr` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `msghdr_const` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `nfds_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `nlink_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `nlmsghdr` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `off_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `perf_event_attr` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `perf_event_header` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `perf_event_mmap_page` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `pid_t` | частично | `ProcessId` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `pollfd` | частично | `PollInterest/PollResult` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `prctl_mm_map` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `riscv_hwprobe` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `rlim_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `rlimit` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `rlimit_resource` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `rtattr` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `rtnl_link_ifmap` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `rtnl_link_stats` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `rtnl_link_stats64` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `rusage` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `sa_family_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `sched_attr` | частично | `SchedAttr (sched_getattr)` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `sched_param` | частично | `sched_getparam priority (int)` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `serial_iso7816` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `serial_rs485` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `sgttyb` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `siginfo_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `signalfd_siginfo` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `sigset_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `sigval` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `sockaddr` | частично | `Ipv4Endpoint/Ipv6Endpoint` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `socket_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `socklen_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `speed_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `stack_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `statx_timestamp` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tc_cflag_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tc_iflag_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tc_lflag_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tc_oflag_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tcflag_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tchars` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tcp_fastopen_client_fail` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tcp_repair_opt` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tcp_repair_window` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `termio` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `termios` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `termios2` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `timerfd_clockid_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `timespec` | частично | `Timespec` решает часть задачи; не заявляется совместимость представления ABI | [экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md) |
| `timeval` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `timezone` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tpacket3_hdr` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tpacket_bd_header_u` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tpacket_bd_ts` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tpacket_block_desc` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tpacket_hdr_v1` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tpacket_hdr_variant1` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tpacket_req3` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tpacket_stats_v3` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `tpacket_versions` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `uid_t` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `utsname` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `vfs_cap_data` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `xdp_desc` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `xdp_mmap_offsets` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `xdp_options` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `xdp_ring_offset` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `xdp_statistics` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |
| `xdp_umem_reg` | нет | Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен | [экспорт](../src/std_catalog.rs) |

## Namespaces
| Zig | Статус | Аналог или ограничение | Код / основание |
|---|---|---|---|
| `AF` | частично | 3 экспортируемых имён с префиксом `AF_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `AT` | частично | 12 экспортируемых имён с префиксом `AT_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `AUDIT` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `BPF` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `CAP` | частично | 42 экспортируемых имён с префиксом `CAP_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `CLONE` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `DT` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `EFD` | частично | 3 экспортируемых имён с префиксом `EFD_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `EPOLL` | частично | 4 экспортируемых имён с префиксом `EPOLL_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `ETH` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `F` | частично | 23 экспортируемых имён с префиксом `F_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `FALLOC` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `IN` | частично | 27 экспортируемых имён с префиксом `IN_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `IOCTL` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `IP` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `IPPROTO` | частично | 3 экспортируемых имён с префиксом `IPPROTO_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `IPTOS` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `IPV6` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `LINUX_REBOOT` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `MADV` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `MFD` | частично | 17 экспортируемых имён с префиксом `MFD_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `MNT` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `MS` | частично | 14 экспортируемых имён с префиксом `MS_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `MSF` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `MSG` | частично | 1 экспортируемых имён с префиксом `MSG_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `NETLINK` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `PACKET` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `PERF` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `PF` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `POLL` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `PTRACE` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `RISCV_HWPROBE` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `RLIM` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `RWF` | частично | 1 экспортируемых имён с префиксом `RWF_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `S` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `SCM` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `SECCOMP` | частично | 29 экспортируемых имён с префиксом `SECCOMP_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `SEEK` | частично | 5 экспортируемых имён с префиксом `SEEK_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `SER` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `SFD` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `SHADOW_STACK` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `SHUT` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `SOCK` | частично | 5 экспортируемых имён с префиксом `SOCK_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `SOL` | частично | 1 экспортируемых имён с префиксом `SOL_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `SS` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `TCP` | частично | 1 экспортируемых имён с префиксом `TCP_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `UDP` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `UDP_ENCAP` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `UTIME` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `W` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `XDP` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `fanotify` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |
| `syscalls` | частично | 362 экспортируемых имён с префиксом `SYS_`; плоские константы, не namespace Zig; состав/значения полностью не сверены | [список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld) |
| `tls` | нет | Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены | [экспорт](../src/std_catalog.rs) |

## Глобальные переменные
| Zig | Статус | Аналог или ограничение | Код / основание |
|---|---|---|---|
| `elf_aux_maybe` | нет | Публичный эквивалент глобального указателя auxv не обнаружен | [экспорт](../src/std_catalog.rs) |

## Значения, функции-указатели и прочие имена из раздела Values
| Zig | Статус | Аналог или ограничение | Код / основание |
|---|---|---|---|
| `ARCH` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `CPU_SETSIZE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `CSIGNAL` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `FD_CLOEXEC` | частично | `std.os.FD_CLOEXEC` экспортируется; численное равенство конкретной версии Zig не сверено | [экспорт](../src/std_catalog.rs); [значение](../runtime/std_os_linux.gld) |
| `FUTEX2_WAITONE_MAX` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `F_OK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HOST_NAME_MAX` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_16GB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_16MB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_1GB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_1MB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_256MB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_2GB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_2MB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_32MB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_512KB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_512MB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_64KB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_8MB` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_MASK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `HUGETLB_FLAG_ENCODE_SHIFT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IFNAMESIZE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ACCEPT_MULTISHOT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ASYNC_CANCEL_ALL` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ASYNC_CANCEL_ANY` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ASYNC_CANCEL_FD` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ASYNC_CANCEL_FD_FIXED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_CQE_BUFFER_SHIFT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_CQE_F_32` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_CQE_F_BUFFER` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_CQE_F_BUF_MORE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_CQE_F_MORE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_CQE_F_NOTIF` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_CQE_F_SKIP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_CQE_F_SOCK_NONEMPTY` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_CQ_EVENTFD_DISABLED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ENTER_EXT_ARG` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ENTER_GETEVENTS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ENTER_REGISTERED_RING` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ENTER_SQ_WAIT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_ENTER_SQ_WAKEUP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_CQE_SKIP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_CUR_PERSONALITY` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_EXT_ARG` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_FAST_POLL` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_LINKED_FILE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_NATIVE_WORKERS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_NODROP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_POLL_32BITS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_RSRC_TAGS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_RW_CUR_POS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_SINGLE_MMAP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_SQPOLL_NONFIXED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FEAT_SUBMIT_STABLE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FILE_INDEX_ALLOC` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_FSYNC_DATASYNC` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_LINK_TIMEOUT_UPDATE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_MSG_RING_CQE_SKIP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_MSG_RING_FLAGS_PASS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_NOTIF_USAGE_ZC_COPIED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_OFF_CQ_RING` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_OFF_SQES` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_OFF_SQ_RING` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_POLL_ADD_LEVEL` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_POLL_ADD_MULTI` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_POLL_UPDATE_EVENTS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_POLL_UPDATE_USER_DATA` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_RECVSEND_BUNDLE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_RECVSEND_FIXED_BUF` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_RECVSEND_POLL_FIRST` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_RECV_MULTISHOT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_REGISTER_FILES_SKIP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_RSRC_REGISTER_SPARSE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SEND_ZC_REPORT_USAGE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_ATTACH_WQ` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_CLAMP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_COOP_TASKRUN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_CQE32` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_CQSIZE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_DEFER_TASKRUN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_IOPOLL` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_NO_MMAP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_NO_SQARRAY` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_REGISTERED_FD_ONLY` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_R_DISABLED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_SINGLE_ISSUER` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_SQE128` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_SQPOLL` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_SQ_AFF` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_SUBMIT_ALL` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SETUP_TASKRUN_FLAG` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SPLICE_F_FD_IN_FIXED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SQ_CQ_OVERFLOW` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SQ_NEED_WAKEUP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_SQ_TASKRUN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_TIMEOUT_ABS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_TIMEOUT_BOOTTIME` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_TIMEOUT_CLOCK_MASK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_TIMEOUT_ETIME_SUCCESS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_TIMEOUT_REALTIME` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_TIMEOUT_UPDATE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_TIMEOUT_UPDATE_MASK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IORING_URING_CMD_FIXED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IOSQE_ASYNC` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IOSQE_BUFFER_SELECT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IOSQE_CQE_SKIP_SUCCESS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IOSQE_FIXED_FILE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IOSQE_IO_DRAIN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IOSQE_IO_HARDLINK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IOSQE_IO_LINK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IOV_MAX` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IO_URING_OP_SUPPORTED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `IPPORT_RESERVED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `MAX_ADDR_LEN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `MINSIGSTKSZ` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NAME_MAX` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NCC` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NCCS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_ACK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_ACK_TLVS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_APPEND` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_ATOMIC` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_CAPPED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_CREATE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_DUMP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_DUMP_FILTERED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_DUMP_INTR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_ECHO` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_EXCL` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_MATCH` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_MULTI` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_NONREC` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_REPLACE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_REQUEST` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NLM_F_ROOT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `NSIG` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `PATH_MAX` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `R_OK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SC` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECBIT_KEEP_CAPS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECBIT_KEEP_CAPS_LOCKED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECBIT_NOROOT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECBIT_NOROOT_LOCKED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECBIT_NO_CAP_AMBIENT_RAISE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECBIT_NO_CAP_AMBIENT_RAISE_LOCKED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECBIT_NO_SETUID_FIXUP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECBIT_NO_SETUID_FIXUP_LOCKED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECUREBITS_DEFAULT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_ALL_BITS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_ALL_LOCKS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_KEEP_CAPS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_KEEP_CAPS_LOCKED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_NOROOT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_NOROOT_LOCKED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_NO_CAP_AMBIENT_RAISE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_NO_CAP_AMBIENT_RAISE_LOCKED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_NO_SETUID_FIXUP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SECURE_NO_SETUID_FIXUP_LOCKED` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIGSTKSZ` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCADDDLCI` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCADDMULTI` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCADDRT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBONDCHANGEACTIVE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBONDENSLAVE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBONDINFOQUERY` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBONDRELEASE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBONDSETHWADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBONDSLAVEINFOQUERY` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBRADDBR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBRADDIF` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBRDELBR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCBRDELIF` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCDARP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCDELDLCI` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCDELMULTI` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCDELRT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCDEVPRIVATE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCDIFADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCDRARP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCETHTOOL` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGARP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGHWTSTAMP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFBR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFBRDADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFCONF` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFCOUNT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFDSTADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFENCAP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFFLAGS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFHWADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFINDEX` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFMAP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFMEM` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFMETRIC` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFMTU` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFNAME` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFNETMASK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFPFLAGS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFSLAVE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFTXQLEN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGIFVLAN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGMIIPHY` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGMIIREG` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGRARP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGSKNS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGSTAMP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGSTAMPNS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGSTAMPNS_NEW` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGSTAMPNS_OLD` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGSTAMP_NEW` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCGSTAMP_OLD` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCINQ` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCOUTQ` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCOUTQNSD` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCPROTOPRIVATE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCRTMSG` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSARP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSHWTSTAMP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFBR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFBRDADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFDSTADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFENCAP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFFLAGS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFHWADDR` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFHWBROADCAST` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFLINK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFMAP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFMEM` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFMETRIC` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFMTU` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFNAME` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFNETMASK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFPFLAGS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFSLAVE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFTXQLEN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSIFVLAN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSMIIREG` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCSRARP` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SIOCWANDEV` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SOCK_IOC_TYPE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `SOMAXCONN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `STDERR_FILENO` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `STDIN_FILENO` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `STDOUT_FILENO` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `TCPI_OPT_ECN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `TCPI_OPT_ECN_SEEN` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `TCPI_OPT_SACK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `TCPI_OPT_SYN_DATA` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `TCPI_OPT_TIMESTAMPS` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `TCPI_OPT_WSCALE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `UMOUNT_NOFOLLOW` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VDSO` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_FLAGS_EFFECTIVE` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_FLAGS_MASK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_REVISION` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_REVISION_1` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_REVISION_2` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_REVISION_MASK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_REVISION_SHIFT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_U32` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_U32_1` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `VFS_CAP_U32_2` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `W_OK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `XATTR_CAPS_SZ` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `XATTR_CAPS_SZ_1` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `XATTR_CAPS_SZ_2` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `XSK_UNALIGNED_BUF_ADDR_MASK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `XSK_UNALIGNED_BUF_OFFSET_SHIFT` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `X_OK` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `cmsg_align` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `cpu_count_t` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `getauxval` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `restore` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `restore_rt` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `socketcall` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `syscall0` | сознательно не предоставляется | Общий raw syscall executor обходит контракты памяти и владения | [правила](LINUX_SAFE_WRAPPER_RULES.md); [каталог](../src/std_catalog.rs) |
| `syscall1` | сознательно не предоставляется | Общий raw syscall executor обходит контракты памяти и владения | [правила](LINUX_SAFE_WRAPPER_RULES.md); [каталог](../src/std_catalog.rs) |
| `syscall2` | сознательно не предоставляется | Общий raw syscall executor обходит контракты памяти и владения | [правила](LINUX_SAFE_WRAPPER_RULES.md); [каталог](../src/std_catalog.rs) |
| `syscall3` | сознательно не предоставляется | Общий raw syscall executor обходит контракты памяти и владения | [правила](LINUX_SAFE_WRAPPER_RULES.md); [каталог](../src/std_catalog.rs) |
| `syscall4` | сознательно не предоставляется | Общий raw syscall executor обходит контракты памяти и владения | [правила](LINUX_SAFE_WRAPPER_RULES.md); [каталог](../src/std_catalog.rs) |
| `syscall5` | сознательно не предоставляется | Общий raw syscall executor обходит контракты памяти и владения | [правила](LINUX_SAFE_WRAPPER_RULES.md); [каталог](../src/std_catalog.rs) |
| `syscall6` | сознательно не предоставляется | Общий raw syscall executor обходит контракты памяти и владения | [правила](LINUX_SAFE_WRAPPER_RULES.md); [каталог](../src/std_catalog.rs) |
| `syscall7` | сознательно не предоставляется | Общий raw syscall executor обходит контракты памяти и владения | [правила](LINUX_SAFE_WRAPPER_RULES.md); [каталог](../src/std_catalog.rs) |
| `syscall_arg_t` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `syscall_fork` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `syscall_lseek` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `syscall_pipe` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `time_t` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |
| `user_desc` | нет | Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен | [экспорт](../src/std_catalog.rs) |

## Повторение и границы проверки
Запуск: `python3 tools/zig_linux_comparison.py`; проверка неизменности: `python3 tools/zig_linux_comparison.py --check`. Генератор проверяет дубликаты транскрипции и имена задействованных фасадов. Он не читает документацию Zig и не доказывает полноту ручной транскрипции, значения констант или runtime-поведение. Для завершения строгой сверки нужен версионированный машинно извлекаемый снимок Zig и отдельные проверки ABI/семантики для каждой пары.
