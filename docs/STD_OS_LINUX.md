# `std.os`: Linux syscall catalog and safe wrapper policy

## Status of this increment

`std.os` contains a versioned **Linux syscall-number catalog** for the Linux 64-bit targets supported by Golda, plus checked file, clock, bounded polling, synchronous process/signal, bounded IPv4/IPv6/Unix-stream socket, eventfd, pidfd, memfd, inotify, descriptor-xattr, epoll readiness, timerfd timer, process identity/resource query, typed path-metadata/statistics and filesystem-state facades, timestamp-setter, `openat2`, process-group/priority/limit setter, `readahead`, `pidfd_getfd`, signal mask/queue/wait (`sigprocmask`/`sigpending`/`sigsuspend`/`sigtimedwait`/`sigqueue`/`tgsigqueue`/`tgkill`/`signalfd`), atomic mask+readiness `pselect`, child `waitid` and scheduler setters (`sched_yield`/`sched_setparam`/`sched_setscheduler`/`sched_setaffinity`/`sched_setattr`), and dirfd-relative runner facades currently implemented for Linux x86-64 (plus the mapped-slot `std.mem` futex surface):

- `SYS_*` values select the x86-64 Linux ABI when `@target_arch() == "x86_64"`;
- AArch64 and RISC-V64 use the 64-bit asm-generic Linux numbering;
- on non-Linux targets and for an entry absent from Golda's table, the number is `-1`; this does **not** necessarily mean that the syscall is absent from the target's Linux UAPI;
- the catalog was based on Linux UAPI **6.1.174**: it contains 362 named x86-64 entries and 299 generic 64-bit entries, up to number 450. An independent architecture-header comparison found missing AArch64/RISC-V64 constants and an architecture-specific RISC-V syscall; see the [syscall inventory](LINUX_SYSCALL_INVENTORY.md). These discrepancies have not yet been fixed in the public catalog.

Example:

```golda
fn main() -> int {
    println("read syscall number: ", std.os.SYS_READ)
    println("write syscall number: ", std.os.SYS_WRITE)
    println("openat syscall number: ", std.os.SYS_OPENAT)
    return 0
}
```

The catalog also exports a useful **core subset** of Linux UAPI constants: memory protections/mapping, common open and `*at` flags, seek values, common errno values, signals, basic socket/protocol values, poll/epoll, fcntl and mount flags. Existing names `PROT_READ`, `PROT_WRITE`, `PROT_EXEC`, `linux_sys_write()`, `linux_sys_exit_group()` and `prot_rw()` remain available. Inspect the current exported list and values with:

```sh
golda std os
```

The authoritative source in this checkout is [`runtime/std_os_linux.gld`](../runtime/std_os_linux.gld), which is included lazily by [`src/std_catalog.rs`](../src/std_catalog.rs). The numeric snapshot is versioned explicitly so code review can identify its ABI baseline. Updating to another Linux UAPI release must update the numbers, version constants and regression tests together.

## Important: number catalog is not a syscall executor

`SYS_READ` and similar constants describe ABI numbers. They do **not** make `std.os.syscall(number, ...)` available. The selected API policy preserves Golda's no-`unsafe` design: an unrestricted raw syscall can interpret arbitrary integers as user pointers, mutate process state, bypass ownership and invalidate compiler memory/effect assumptions. No generic raw syscall0–6 escape hatch has been added.

The old `linux_sys_write()` and `linux_sys_exit_group()` functions return numbers; despite the `linux_sys_` prefix they do not perform those syscalls. `std.os` now also exposes checked file APIs, but they delegate to existing typed host intrinsics rather than a generic syscall executor. `std.fs`, `std.process` and other host APIs remain separate executable boundaries; their availability and error contracts are target-specific. A syscall-number constant alone is not evidence that a callable wrapper exists.

## Stage 4: file descriptors and byte paths

Implemented API surface (Linux x86-64 only):

- `open_bytes(path: &[u8], mode: OpenMode) -> Result[int, int]` and `open_dir_bytes`: paths are passed without UTF-8 validation. The existing Linux runtime rejects embedded NUL and paths longer than 4095 bytes. `OpenMode` deliberately exposes only `ReadOnly`, `CreateTruncate`, and `CreateOrOpenAtStart`; it is not an unchecked Linux open-flags mask.
- `create_new_bytes` uses exclusive creation with `O_NOFOLLOW|O_CLOEXEC`, mode 0600 subject to umask; `rename_new_bytes` uses `renameat2(RENAME_NOREPLACE)` without replacement or fallback. Both use validated byte paths. Only the final component of create is protected from symlink following; neither operation provides a sandbox.
- `mkdir_bytes(path, permissions)` accepts only 0..0777, subject to umask; `unlink_bytes` and `remove_dir_bytes` have separate non-recursive semantics. `lstat_raw` reports a 144-byte Linux x86-64 stat record without following the final symlink (except trailing-slash traversal), and publishes output only on success.
- `read_some(fd, out, offset, count)` and `write_some(fd, data, offset, count)` return `Result[count, -errno]`. Short transfer is successful; zero read for a positive request means EOF on ordinary files/pipes. Bounds and the signed 32-bit Linux FD domain are checked before lowering. Zero-count operations still reach the kernel; the result is not a universal test of FD validity.
- `write_all` returns `WriteAllResult::Complete(bytes)` or `WriteAllResult::Failed(bytes_done, -errno)`, preserving partial progress. With count zero it performs local range checks and returns `Complete(0)` without a syscall, even for a closed but numerically valid FD.
- `dup_cloexec` duplicates a borrowed FD with atomic CLOEXEC; `dup3_cloexec` atomically replaces an explicitly supplied destination and always sets CLOEXEC. FDs are copyable; destination aliases become stale after replacement. `pipe(nonblocking)` returns two explicitly closed descriptors with atomic CLOEXEC and optional nonblocking.
- `pread`/`pwrite` operate on checked slices at a nonnegative file offset without moving the shared file position. Linux O_APPEND can cause `pwrite` to append. `readv2`/`writev2` perform a single vectored syscall over exactly two checked slices and return the total short or full byte count. These I/O calls retry EINTR; writes may raise SIGPIPE.
- `fsync` and `fdatasync` propagate negative errno including EINTR without retry; success follows filesystem durability semantics.
- `close`, `seek` (`SeekOrigin::{Start, Current, End}`), and `truncate` preserve negative errno. `close` is never retried after `EINTR` because Linux may already have released the descriptor.
- `fstat_raw` requires at least 144 initialized writable bytes and returns the Linux x86-64 `struct stat` byte count. This is an ABI record, not a portable metadata type; existing typed `std.fs` decoders remain the higher-level route. `read_dir` returns a `getdents64` byte count, `0` at EOF, or negative errno; record parsing remains in the existing `std.fs` layer.

`write_some`/`write_all` use ordinary `write`: on a broken pipe or socket, a default SIGPIPE disposition can terminate the process before an `Err(-EPIPE)` is observed. They do not install or change signal handlers; `socket_send` is the separate MSG_NOSIGNAL operation.

Descriptors intentionally remain borrowed raw `int` values. `open_bytes` returns a descriptor the caller must close explicitly; this layer does not claim linear/RAII FD ownership because Golda does not yet provide an opaque, exactly-once owned-FD abstraction. `std.os` wrappers are target-gated: Linux x86-64 is native-tested; Windows, bare-metal, Linux AArch64 and Linux RISC-V64 reject these file wrappers with E0902. Existing `std.fs` operations retain their own target contracts.

The host runtime retries `EINTR` for open/read/write/seek/truncate/stat/directory syscalls and does not retry `close`. The native suite covers non-UTF-8 filenames, exclusive creation, symlink metadata, no-replace rename, path and buffer errors, short reads, EOF, invalid/closed FDs, `ENOSPC`, write/truncate/seek/stat and directory reads. O0–O3 `tests/linux_file_stage4_tests.rs` additionally traces exact syscall flags and tests partial write progress and injected EINTR policy. Injection skips the affected syscall and is not a real signal or kernel-failure test. Existing `host_bulk_tests` also exercises nonblocking short writes and `EAGAIN`. `tests/linux_safe_wrapper_tests.rs` uses test-only deterministic syscall-result injection to check read/write retry and close/ppoll non-retry across O0–O3; it does not exercise actual signal delivery or side effects. AArch64/RISC-V64 file-runtime execution is not claimed.

## Stage 5: process identity, synchronous launch and signals

Implemented API (OS-facing operations: Linux x86-64 only; data helpers below do not call the OS and do not imply support for launching on other targets):

- `current_pid() -> ProcessId`, `process_id_value(pid)`, and `process_id_from_int(value)` provide a nominal PID value. The constructor checks 1..INT_MAX and returns `-EINVAL` otherwise; it does not query the kernel. The public struct can still be constructed directly. A PID is an identifier, **not** a live-process capability or an owned child handle; PID reuse is possible.
- `run(path: &[u8], argv: &[u8], stdin_fd, stdout_fd, stderr_fd) -> Result[ProcessStatus, int]` reuses the existing checked synchronous launch/exec/wait helper. `argv` is the existing initialized NUL-separated byte format including `argv[0]`. `Err(-errno)` is a launch/wait/FD error; `Ok(Exited(code))` and `Ok(Signaled(signal))` are child outcomes, not errno. The helper waits for the exact child and retries EINTR; successful wait reaps it. A non-EINTR wait failure does not establish reaping, and a prior error-pipe failure takes precedence over a wait error. Internal close errors are not generally reported; see the process contract.
- `argv_append(buffer, used, argument)` builds a NUL-terminated argument vector in a caller-initialized byte buffer. It validates the existing prefix terminator, NUL-free argument, capacity and Linux runner limits (65536 bytes, 4096 entries) before modifying the buffer. Empty/non-UTF-8 arguments are allowed, including an empty argv[0]; all failures leave the buffer unchanged. Overlapping inputs are snapshotted using a bounded 65536-byte stack temporary; the caller passes only the returned prefix to `run`. This operation does not launch a process or validate that the path and argv[0] match.
- `send_signal(pid: ProcessId, signal: Signal) -> Result[int, int]` exposes a fixed whitelist of common Linux signals. The backend requires positive `pid <= INT_MAX`, checks signal range, returns kernel errno and deliberately does not retry `kill` after EINTR because delivery may already have occurred.
- `Signal` is a closed source-level enum; `ProcessStatus::Signaled(u7)` preserves child signal numbers beyond the enum whitelist. The catalog exports the standard Linux signal numbers and aliases, including RT signal bounds for this UAPI baseline.

This deliberately does **not** expose separate `fork`, `execve`, `waitpid`, raw wait-status integers, signal-handler installation, masks, alternate stacks, or process-group signaling. The synchronous runner keeps fork/exec/wait as one ownership boundary; unmanaged child PIDs, handler function pointers and caller-built kernel sigaction layouts do not have a safe lifecycle/type contract here. Existing `std.sched` multiprocess primitives remain a separate, Linux-x86-64-only scheduler implementation and are not a general process API.

### Permanent `std.sched.wait` compatibility

The legacy `std.sched.wait()` / `StdFn::SchedWait` lowering remains available as **permanent public compatibility**: it calls the any-child `__rt_sched_wait` helper (`wait4(-1, ...)`) and is intentionally not removed. The compiler’s `par_reduce` and `par_for` worker/join lowering does **not** use that helper for its recorded-PID joins. Both parallel forms record each successful child PID and use `__rt_scope_wait_exact`; a stopped or otherwise nonterminal wait result is a lost chunk, never a successful join. Explicit source calls to `std.sched.wait`, including calls in cached parallel bounds, retain their normal public behavior. The emission pin in `tests/parallel_marker_protocol_tests.rs` checks both parallel join forms, while a separate pin checks that the public compatibility lowering remains present.

Native O0–O3 tests cover checked PID ranges, packed argv boundaries and aliasing, harmless self-SIGCONT, normal exit, nonzero exit, signal termination, exec ENOENT versus child outcome, invalid stdio FD and child cleanup. Test-only ptrace skips selected syscalls to check kill/pidfd signal non-retry, fork failure cleanup and exact-child wait EINTR retry; this is not real signal delivery or kernel failure evidence. Target checks require E0902 on Windows, bare-metal, Linux AArch64 and Linux RISC-V64. This is native Linux x86-64 evidence only; no other ABI's process runtime is claimed.

## Stage 6: time, waiting and I/O readiness

`std.os.clock_gettime(Clock)` supports `Clock::Monotonic`, `Clock::Boottime` and `Clock::Realtime`, returning `Result[Timespec, int]` with signed seconds and nanoseconds. It uses the existing checked Linux x86-64 clock helper, which writes into a zero-initialized private 16-byte buffer and publishes data only after a successful kernel call; the facade checks the exact extent and nanosecond domain before constructing `Timespec`. The kernel ABI layout is decoded as two little-endian signed 64-bit words, without pointer reinterpretation or an unchecked struct overlay. The runtime retries `EINTR` for this idempotent read-only clock query.

`Monotonic` and `Boottime` have unspecified epochs and are for elapsed time, not wall-clock timestamps; `Monotonic` excludes suspend and `Boottime` includes it. `Realtime` is Linux wall time (Unix epoch), may jump due to clock adjustments and permits negative seconds. Process/thread CPU clocks, arbitrary clock IDs, setting the clock, and a raw syscall executor remain unsupported (the typed relative `std.os.nanosleep` arrives in Stage 16 below). The API is Linux x86-64 only; other targets fail E0902.

`std.os.sleep_ms(milliseconds) -> Result[int, int]` uses relative zero-FD `ppoll` for 0..INT_MAX milliseconds; even zero makes a kernel call. Completion returns `Ok(0)`, invalid input `Err(-EINVAL)`, syscall failures `Err(-errno)` and an unexpected nonzero result `Err(-EIO)`. EINTR is not retried and remaining time is not returned. Scheduler delays may extend the wait; there is no cancellation or absolute deadline.

`std.os.poll_one(fd, interest, timeout_ms) -> Result[PollResult, int]` polls one descriptor; `poll_many(fds, interests, revents, timeout_ms) -> Result[int, int]` polls up to 64 descriptors. The batch API takes equal-length `&[int]` and `&[PollInterest]` inputs and a separate `&mut [int]` result slice. It validates the three lengths, each FD's nonnegative signed-Linux-int range, the closed interest values and timeout, then marshals into a private initialized kernel buffer. The caller's `revents` slice is only updated after successful `ppoll`; the return value is the count of descriptors with nonzero `revents`.

`PollInterest` is closed (`Readable`, `Priority`, `Writable`, `ReadWrite`); timeout `-1` waits indefinitely, `0` probes, and positive values are milliseconds. `PollResult.ready` is `0` or `1`; `events`, and each batch `revents` entry, preserve raw 16-bit kernel event bits including error/hangup/invalid flags. A numeric but invalid FD is reported as `POLLNVAL` in the result, per Linux semantics; malformed local arguments return `Err(-EINVAL)` before publishing output. EINTR is propagated, not retried, so a finite timeout is never silently restarted. These wrappers do not expose caller memory as a kernel-layout `pollfd` array. `epoll` and scheduler-driven `std.sched.io_poll` remain separate APIs with separate contracts.

## Stage 7: network and IPC — bounded sockets

Implemented socket API (Linux x86-64 only):

- `socket_open(SocketKind::{Stream, Datagram}) -> Result[SocketFd, int]` creates only `AF_INET` sockets with `SOCK_CLOEXEC`; the kind is closed and callers cannot pass arbitrary domain/type/flag bitmasks.
- `socket_open_ipv6(kind)` creates AF_INET6 stream/datagram with CLOEXEC; the kernel's `IPV6_V6ONLY` default is not overridden and can depend on system configuration.
- `socket_connect_ipv6` and `socket_bind_ipv6` use `Ipv6Endpoint { high: int, low: int, port: u16, scope_id: u32 }`. High and low are the raw 64-bit halves in network significance order (for `::1`, high=0, low=1); high-bit-set halves are signed int bit patterns. Scope is a numeric Linux interface index, and flowinfo is zero. The private 28-byte `sockaddr_in6` is initialized by the host helper. Connect rejects port 0; bind accepts it. Both propagate EINTR without retry.
- `socket_connect_ipv4(socket, Ipv4Endpoint { address, port })` accepts a big-endian numeric IPv4 address (`0x7f000001` is `127.0.0.1`) and a nonzero port. The host boundary marshals a private, zeroed `sockaddr_in`; no user-provided pointer or ABI overlay is accepted.
- `socket_bind_ipv4` uses the same private marshalling; port zero asks the kernel for an ephemeral port. `socket_listen` supports IPv4/IPv6 streams with backlog in `1..=4096`. `socket_accept` blocks until a peer arrives, retries EINTR, returns a same-family stream descriptor created with `SOCK_CLOEXEC`, and deliberately does not expose a peer sockaddr.
- `socket_pair()` creates a private `AF_UNIX/SOCK_STREAM|SOCK_CLOEXEC` pair and returns two `SocketFd`s tagged `SocketFamily::Unix`. The endpoints work with the same bounded send/receive APIs, but are still explicitly closed one by one; no filesystem pathname or caller-owned address buffer is involved.
- `socket_option` and `socket_extra_option` use closed boolean sets: ReuseAddress, ReusePort, NoDelay and KeepAlive (stream only), Broadcast (IPv4 datagram only) and Ipv6Only (IPv6 only, usually set before bind). Errors are propagated, including platform/kernel restrictions.
- `socket_send` and `socket_recv` take immutable/mutable byte slices plus checked offset/count ranges. They return the actual byte count, so short I/O is successful and the caller decides whether to continue; the host helper retries `EINTR`. Send uses `MSG_NOSIGNAL`; receive uses no caller-owned kernel-layout structures. For a live wrapper-created stream socket, zero bytes returned on a **nonzero** request means EOF. A zero-length request does not establish EOF, and a zero-length datagram is not EOF. Copied/forged/stale socket metadata is not proof of the kernel socket type.
- `socket_send_all(socket, bytes, offset, count) -> WriteAllResult` is restricted to a `Stream`-tagged socket and may make multiple `MSG_NOSIGNAL` sends; `Complete(n)` or `Failed(sent, -errno)` preserves progress. Zero progress on a nonempty remainder is `-EIO`; EINTR is retried by the underlying send. Invalid range, descriptor or Datagram tag returns `Failed(0, -EINVAL)`. Zero count returns `Complete(0)` after local validation without checking whether the kernel FD is valid. Do not forge socket metadata: `SocketFd` is copyable and the tag does not establish the actual kernel socket type or protect datagram message boundaries.
- `socket_shutdown(socket, SocketShutdown::{Read, Write, Both})` changes the corresponding directions without closing the FD. Errors, including EINTR, are propagated without retry; successful shutdown is a state change shared by all aliases. The caller must still close the descriptor. The wrapper does not own or track shutdown state.
- `ipv4_parse` and `ipv6_parse` parse strict ASCII numeric address slices, returning `Err(-EINVAL)` on malformed input. IPv4 requires four decimal octets with no leading zeros. IPv6 accepts compressed and embedded IPv4 forms; the returned `Ipv6Address` contains signed 64-bit network-significance halves. No whitespace, brackets, port, CIDR, zone suffix, or DNS is accepted; scope IDs must be supplied separately.
- `ipv4_format` and `ipv6_format` write numeric ASCII without a terminator into a caller-provided mutable byte slice, returning the number of bytes written. If the slice is too short they return `Err(-ENOSPC)` and leave it unchanged. IPv6 formatting uses eight lowercase hexadecimal groups without compression; scope IDs and ports are not included.
- DNS: `dns_lookup_ipv4` and `dns_lookup_ipv6` query A and AAAA records through explicit IPv4 and IPv6 resolver endpoints respectively; `dns_lookup_ipv4_via_ipv6` and `dns_lookup_ipv6_via_ipv4` provide the other transport combinations. They return the first matching typed address. `dns_parse_resolver_config` finds the first numeric `nameserver`; `dns_system_resolver` accepts `/etc/resolv.conf` up to 4096 bytes (reads up to 4097 to detect overflow) and returns its first server. `dns_config_lookup_ipv4/ipv6` use a supplied config and port, and `dns_system_lookup_ipv4/ipv6` read the system config and use port 53. Configured lookups try up to three numeric nameservers on transient errors and implement up to six search suffixes, `domain` and `options ndots` (0–15, default 1). A final dot requests an absolute name. Scope-suffixed nameservers are skipped; other resolver options are not implemented.
- DNS accepts ASCII labels (letters, digits, hyphen, underscore), optionally ending in a dot. UDP replies are matched to a connected resolver, a random transaction ID from `/dev/urandom`, and the question. Truncated UDP retries TCP; TCP messages over 4096 bytes return `-EMSGSIZE`. At most eight CNAMEs are followed with fresh queries; loops return `-ELOOP`. The first matching IN record is returned. There is no IDNA, cache, DNSSEC validation or encrypted DNS transport.
- `hosts_lookup_ipv4/ipv6` parse a supplied hosts-format byte slice, comparing aliases case-insensitively; `resolve_system_ipv4/ipv6` first accept a numeric literal, then consult `/etc/hosts` (maximum 16384 bytes), then use configured DNS. This explicit order is not NSS and does not honor `/etc/nsswitch.conf`; errors other than a missing hosts file or name propagate. Hosts entries are checked against the input name before DNS search expansion.
- DNS `timeout_ms` must be positive and configures socket send/receive timeouts, not an overall deadline: CNAMEs, TCP fallback, partial reads, signals and kernel scheduling can extend total time. NXDOMAIN/no matching answer maps to `-ENOENT`, SERVFAIL/receive timeout to `-EAGAIN`, REFUSED to `-EACCES`, malformed/mismatched packets to `-EPROTO`; other system errors are propagated. Temporary sockets and files are closed; a close failure takes precedence. The existing `open_bytes` helper does not promise CLOEXEC for temporary config/random files during concurrent exec.
- `socket_local_ipv4/ipv6` and `socket_peer_ipv4/ipv6` return typed local/peer endpoints using private checked sockaddr records. They provide ephemeral bind port discovery; an unconnected peer query normally returns `-ENOTCONN`. They do not resolve DNS. Family metadata is not ownership proof.
- `socket_disconnect` uses a private AF_UNSPEC connect to disconnect an IPv4/IPv6 datagram socket without closing it; its local binding after disconnect follows Linux semantics. EINTR is not retried.
- `socket_nonblocking(socket, enabled)` toggles `O_NONBLOCK` using F_GETFL then F_SETFL; the flag is shared across duplicated descriptors, and a concurrent F_SETFL can race and lose updates. EINTR is propagated. `socket_error` queries and clears `SO_ERROR`: `Ok(0)` means no pending error, `Ok(positive_errno)` is the socket error, and `Err(-errno)` is failure to query. Nonblocking connect may return `-EINPROGRESS`; wait for readiness then read SO_ERROR.
- `socket_timeout(socket, SocketTimeout::{Receive,Send}, ms)` sets SO_RCVTIMEO/SO_SNDTIMEO for 0..INT_MAX ms; 0 disables. A receive timeout typically returns EAGAIN. Kernel rounding and automatic retry of lower-level EINTR mean this is not an absolute deadline.
- `socket_send_to_ipv4/ipv6` sends exactly one addressed datagram per call without changing connected state, even for zero length. `socket_recv_from_ipv4/ipv6` returns count and typed sender; a zero-size receive can consume a datagram, and datagrams larger than the output range are truncated; Linux MSG_TRUNC reports `datagram_length` and the result marks `truncated`. If a syscall succeeds but its private address is malformed or family-mismatched, the wrapper returns -EIO after payload may already have changed and the message was consumed. Errors before a successful kernel transfer do not publish an address. Both operations retry EINTR.
- `socket_multicast_ipv4/ipv6` provide closed Join/Leave membership for multicast groups; IPv4 selects interface by address, IPv6 by scope index. `socket_multicast_interface_ipv4/ipv6` selects the outgoing interface by IPv4 address or IPv6 index. `socket_ip_option` sets bounded UnicastHops, MulticastHops or MulticastLoop; the kernel can reject values despite the local range. Interface availability and privilege are kernel-dependent.
- `socket_close` delegates to the existing Linux close helper and preserves its negative-errno policy; descriptors are explicitly closed by callers.

Local malformed values return `Err(-EINVAL)`; syscall failures return `Err(-errno)`. Connect, bind, listen and accept are blocking operations; connect/bind/listen propagate kernel errors, while accept retries EINTR. These wrappers do not implement Unix pathname sockets, ancillary data, batched messaging, generic socket option queries or arbitrary `setsockopt`. `SocketFd` is a checked descriptor value, not an exactly-once linear owner, so it can be copied/forged and does not prevent double-close; do not mistake it for RAII ownership. `SocketPair` groups two explicit descriptors but does not make them linear. All socket operations are E0902-gated away from Linux x86-64. Native loopback TCP client/server and AF_UNIX socketpair integration coverage runs O0–O3, including options, transfer, EOF and close.

## Stage 8: synchronization and specialized IPC — bounded scope complete

**Stage 8 is complete within the agreed Linux x86-64 scope:** the typed eventfd, pidfd, memfd, inotify and FD-xattr subsets described below are implemented and tested. Futex was explicitly deferred in this increment; the scoped `std.os.futex_*` v3 API and the Stage 14 mapped-slot `std.mem` futex surface below now exist and are documented separately. Other exclusions and ownership limitations below also remain in force.

`eventfd_open(EventFdMode::{Counter, Semaphore}, initial: u32) -> Result[EventFd, int]` creates Linux `eventfd2` descriptors with `EFD_CLOEXEC`; callers cannot choose raw flags. `eventfd_read` returns a typed `u64` and preserves counter versus semaphore semantics. `eventfd_write` accepts a `u64`, rejects zero locally, and propagates kernel errors (including the reserved all-ones value). Read/write marshal exactly eight initialized bytes through the existing checked byte-I/O boundary; no user pointer or kernel record layout is exposed. `eventfd_close` is explicit, and `EventFd` is not a linear owner.

The default descriptor is blocking: read waits when the counter is zero, and a write can wait on overflow. `eventfd_open_nonblocking` creates atomically with EFD_NONBLOCK; `eventfd_nonblocking` toggles it later and propagates EAGAIN. There is no deadline or cancellation API. The facade is Linux x86-64 only (other targets E0902); O0–O3 native tests cover counter accumulation, semaphore reads, zero-write validation and close.

`pidfd_open(ProcessId) -> Result[PidFd, int]` and `pidfd_send_signal(PidFd, Signal)` provide a small process-handle subset over Linux `pidfd_open`/`pidfd_send_signal`; the kernel descriptor refers to the process identity, and the signal remains from the existing closed enum. `pidfd_process_id` returns the nominal PID captured at open, and `pidfd_close` closes explicitly. This does not add wait/status decoding or a linear FD owner; descriptor copying out of another process was added separately as `pidfd_getfd` in Stage 14. Older kernels may return `ENOSYS`; the API is Linux x86-64 only, with native self-`SIGCONT` and invalid-argument tests at O0–O3.

`memfd_open(name: &[u8])` copies a name of at most 249 bytes, rejects embedded NUL, and creates a descriptor with `MFD_CLOEXEC | MFD_ALLOW_SEALING`. `memfd_read`, `memfd_write`, `memfd_seek`, `memfd_set_len` and `memfd_close` use the existing checked byte-I/O, seek, truncate and close boundaries. `memfd_seals` returns kernel seal bits; `memfd_add_seal` adds one closed `MemSeal` variant at a time, including `PreventFutureWrite` where the kernel supports it. Seals are irreversible; the kernel reports conflicts and unsupported operations. Creation and seal operations are not retried on EINTR; checked read/write do retry, and close is never retried. `MemFile` is a copyable descriptor, not a linear owner: close exactly once and do not use stale copies (FD reuse can affect another resource). There is no file-backed mapping or descriptor passing facade. Linux x86-64 only; kernel and sandbox restrictions propagate as negative errno.

`inotify_open` creates a nonblocking `Inotify` with `IN_CLOEXEC | IN_NONBLOCK`. `inotify_add` takes a nonempty byte path (at most 4095 bytes, no embedded NUL) and an `InotifyInterest` from a closed set. `All` watches the twelve ordinary event kinds, `Changes` excludes access, open and close-without-write, and the other variants cover create/delete, move, access, modify, attributes, or close. Adding the same inode again can replace the existing watch mask and return the same watch number. Paths follow Linux inotify symlink behavior; no recursion or policy flags are offered. `inotify_remove` checks the stored source FD and removes a watch; the kernel can also remove one and emit `IN_IGNORED`. Closing the descriptor removes its watches. `Inotify` and `InotifyWatch` are copyable and forgeable: the source check does not prove identity after FD/watch reuse. Close exactly once; do not use stale copies.

`inotify_read` requires at least 272 writable bytes and returns a byte count or negative errno, including `-EAGAIN`; it retries `EINTR`. Parse every complete record in the returned range by calling `inotify_next(data, used, offset)` until `next_offset == used`. It validates header extent, padded length and the NUL terminator before returning the watch number, raw event mask, cookie, name offset/length and next offset; the name is a byte range in the caller's buffer, without the NUL. The parser returns `-EINVAL` on invalid/truncated input and at the end, so check the end before calling. `inotify_event_is` checks a closed `InotifyEventKind` without requiring a raw bit. `IN_Q_OVERFLOW` is observable as `QueueOverflow` (mask bit `16384`) and watch `-1`: events were lost, so callers must rescan application state. Move cookies are exposed, not paired by the library. A successful read consumes records even if caller parsing fails; the caller must keep the buffer unchanged while using name offsets. Open, add, remove and close do not retry EINTR. This subset is Linux x86-64 only; sandbox limits and kernel errors propagate.

`xattr_get`, `xattr_set`, `xattr_remove` and `xattr_list` are FD-only operations: the FD is borrowed and never closed. Get/set/remove accept a NUL-free `user.` name with a nonempty suffix, at most 255 bytes; raw intrinsic calls enforce the same restriction. `XattrSetMode` is `Upsert`, `Create` or `Replace`; values and output buffers are at most 65536 bytes. A zero-length output for get/list queries the required size, but a later operation can race with other updates and return `-ERANGE`. `xattr_list` returns all names the kernel exposes, not only `user.` names. `xattr_list_next` validates one nonempty NUL-terminated name within the returned byte count and returns byte offsets into the caller buffer; `offset == used` means iteration is finished and is not a valid next call. Get/list retry EINTR; set/remove do not retry because their effects may already have occurred. Local validation returns `-EINVAL`; filesystem support, permission and other kernel errors remain negative errno. On kernel error do not assume the output buffer is unchanged. Only Linux x86-64 is supported; there are no path, symlink, or other namespace variants.

| Candidate | Decision in this increment | Why / remaining requirement |
|---|---|---|
| `eventfd` | Typed counter/semaphore wrapper implemented above | Blocking and nonblocking; no cancellation or deadline. |
| `pidfd` | Typed open/signal/close subset implemented above | No wait/status decoding or close-once ownership; existing synchronous runner remains separate. |
| `futex` | Exposed as the typed scoped owner API `std.os.futex_create` / `futex_drop` / `futex_run` / `futex_execute` / `futex_load` / `futex_store` / `futex_cas` / `futex_wait` / `futex_wake` (futex v3 source layer over the verified SIR intrinsics) | A raw address/operation pair would violate the pointer boundary; the exposed form is the linear `FutexWord` owner plus the worker-only `FutexParticipant` token, gated by the mandatory SIR verifier. See `docs/LINUX_FUTEX_V1_DESIGN.md` (source-level API, progress policy) and `tests/futex_v3_source_api.rs`. |
| `inotify` | Nonblocking watch/read/remove with validated bounded parser | Explicit close; copied/stale watch IDs, overflow and recursive watches remain caller responsibilities. |
| `memfd` | Bounded named anonymous file and seal subset | Explicit close with copyable descriptor; no shared mapping or linear ownership. |
| xattrs | Descriptor-only `user.*` get/set/remove and list subset | Borrowed FD; no path/symlink variants or mutation outside the user namespace. |
| BPF, `io_uring`, mount/namespaces, perf, ptrace, device `ioctl` | No generic wrappers; each requires dedicated design | Privilege/configuration conditions and subsystem-specific pointer/record contracts preclude a general safe syscall surface. |

## Stage 8b: epoll readiness and timerfd timers — bounded scope complete

**Stage 8b is complete within the agreed Linux x86-64 scope:** the typed epoll and timerfd subsets below are implemented and tested natively at O0–O3. AArch64/RISC-V64 execution is not claimed; those targets reject the wrappers with E0902.

`epoll_open()` creates an `Epoll` via `epoll_create1(EPOLL_CLOEXEC)`; the descriptor is a copyable nominal value and must be closed exactly once with `epoll_close`. `epoll_add`/`epoll_modify` take an `fd` plus a typed `EpollInterest` (Read/Write/Priority/Rdhup/Edge/Oneshot); an empty mask is rejected locally with `-EINVAL` before the kernel sees it. `epoll_remove` deletes the registration and reports the kernel's `ENOENT` for a descriptor that exists but was never added. The handle checks are local (`-EINVAL`); closed or foreign descriptors surface the kernel's `-EBADF`/`-EINVAL`.

`epoll_wait(handle, output, timeout_ms)` writes packed `struct epoll_event` records (12 bytes little-endian: `events` then `fd`) into a private initialized caller slice and returns the event count; `count = len/12`, so a slice shorter than 12 bytes, a negative timeout other than -1, or a timeout above INT_MAX fails locally with `-EINVAL` and the buffer stays unchanged on error. Timeout `-1` blocks indefinitely, `0` probes. `epoll_pwait` additionally takes a `&[Signal]` of at most 64 elements and converts it to an 8-byte mask. Neither wait variant restarts on EINTR: a finite timeout is never silently extended. `epoll_event_at(data, count, index)` and `epoll_event_is(event, kind)` are pure decoders over the returned bytes: count/index/stride guards return `-EINVAL`, and an fd outside `0..=INT_MAX` (the stored `epoll_data` does not fit the signed 32-bit fd domain) returns `-EIO` (`-5`). `Epoll` handles are forgeable and not linear; closing while another copy is used is a caller error.

`timerfd_open(clock)`/`timerfd_open_nonblocking(clock)` create a `TimerFd` via `timerfd_create` with a closed `TimerClock` (Monotonic/Realtime/Boottime) and CLOEXEC (+NONBLOCK); creation does not retry EINTR. `timerfd_settime(handle, when, initial_ns, interval_ns)` accepts non-negative nanoseconds in a `u64`-magnitude domain, `TimerWhen::Relative` or `::Absolute`, and writes `it_interval` at offset 0 then `it_value` at offset 16 of the kernel `itimerspec`; `0, 0` disarms. It never restarts on EINTR because the state change may already have happened. `timerfd_gettime` retries EINTR and returns a checked `TimerValue { remaining_ns, interval_ns }`. Each decoded nanosecond field must stay in `0..1_000_000_000` (any out-of-domain remainder fails locally with `-EIO`), and each decoded second count must stay at or below `9223372035` or the result is `-EOVERFLOW`. That second boundary is deliberately conservative: `seconds * 1_000_000_000` must remain inside the signed 64-bit nanosecond domain for *every* admissible nanosecond remainder, so a few totals that are still representable in `i64` (for example `seconds = 9223372036` with `nsec <= 854_775_807`) are rejected as well. In practice the kernel clamps armable relative timers further below this boundary (remaining time is `KTIME_MAX` minus monotonic uptime), so the guard is a defensive decode check, not a claim about reachable kernel values. Neither check touches caller state on failure. Expirations are consumed as an 8-byte little-endian count with the existing checked `read_some`, so periodic timers accumulate counts. All timerfd and epoll descriptors are copyable `int` values: close explicitly, never twice.

Native coverage: `tests/linux_epoll_timerfd_tests.rs` (lifecycle, readiness echo, arg validation, kernel errors, relative/periodic/absolute timers, overflow guard, nonblocking EAGAIN, decode guards, target/type/irq-safe gates, catalog constants and deterministic EINTR injection). Contract rows: `docs/LINUX_WRAPPER_CONTRACTS.md`.

## Stage 9: thematic UAPI constants — complete bounded scalar-constant set

**Stage 9 is complete for the explicitly bounded families below.** The catalog exports and tests the fixed-value scalar constants from Linux UAPI 6.1.174 for: capability IDs (`CAP_*`, including `CAP_LAST_CAP`); inotify event/mask/init flags (`IN_*`); memfd creation and huge-page encodings (`MFD_*`); the Linux-specific fcntl command numbers, all `AT_*` flags, seal bits, write-life hints and directory-notification bits (`F_*`, `AT_*`, `RWH_*`, `RWF_*`, `DN_*`); and seccomp modes, operations, filter flags, return actions/masks, notification/addfd flags and ioctl magic (`SECCOMP_*`). `EFD_*` and `PIDFD_NONBLOCK` are included in the surrounding catalog as earlier-stage constants.

The values are checked against the installed Linux UAPI 6.1.174 headers (`linux/capability.h`, `linux/inotify.h`, `linux/memfd.h`, `linux/fcntl.h`, `linux/seccomp.h`, plus `asm-generic/fcntl.h` and `asm-generic/hugetlb_encode.h`) and compile-time asserted across Linux x86-64, AArch64 and RISC-V64. The boundary intentionally excludes function-like macros such as `CAP_TO_INDEX`/`CAP_TO_MASK`, ioctl request encodings whose values depend on `_IOC` rules and kernel record layouts (including `INOTIFY_IOC_SETNEXTWD` and `SECCOMP_IOCTL_NOTIF_*`), and kernel structs/operations. These constants alone do not provide seccomp-filter or seccomp-notification APIs; separate inotify and memfd subsets are described above. Stage 9 completion does not mean that every macro in Linux headers is exported; other UAPI families remain outside this bounded stage and the global Linux UAPI catalog is not exhaustive.

## Stage 10: bounded file allocation/locking/transfer and fine-grained clock waits — bounded scope complete

**Stage 10 is complete within the agreed Linux x86-64 scope:** the typed file and readiness/time wrappers below are implemented and tested natively at O0–O3, with deterministic ptrace injections for partial progress, `-EINTR` and `-ENOSYS`. AArch64/RISC-V64/Windows targets reject the wrappers with E0902; no cross-platform execution is claimed.

`fallocate(fd, flags, offset, length)` takes a typed `FallocateFlags{keep_size,punch_hole,collapse_range,zero_range,insert_range}` closed to kernel bits 1/2/8/16/32. Local policy precedes any syscall: fd outside `0..INT_MAX` → `-EBADF`; `offset < 0` or `length <= 0` → `-EINVAL`; more than one kind set → `-EINVAL`; `punch_hole` without `keep_size` → `-EINVAL`. Plain growth may extend the file and `punch_hole` discards data irreversibly — both are documented side effects on other users of the shared open-file description. `collapse_range`/`insert_range` keep further kernel/filesystem preconditions and may surface kernel `-EINVAL`/`-ENOSYS`; no availability is claimed beyond what the kernel returns.

`fadvise64(fd, offset, length, advice)` takes the typed `Fadvise` enum (Normal/Random/Sequential/WillNeed/DontNeed/NoReuse → kernel 0..5); `length == 0` means "to EOF", `offset < 0` is a local `-EINVAL`. The call is advisory: `DontNeed` may evict cached pages (performance side effect only) and kernel rejections surface as-is.

`sync_file_range(fd, offset, nbytes, flags)` takes `SyncFileRangeFlags{wait_before,write,wait_after}` closed to bits 1/2/4; an empty mask is rejected locally with `-EINVAL` so a zero-work syscall is never issued. The flush is a filesystem-visible side effect; kernel progress status is returned unchanged. `syncfs(fd)` flushes the containing filesystem (a global side effect), returns `Ok(0)`, rejects foreign fds locally with `-EBADF` and surfaces kernel errors such as `-EINVAL` unchanged.

`flock(fd, mode)` takes `FlockMode{shared,exclusive,unlock,nonblocking}` with exactly one of shared/exclusive/unlock required (otherwise local `-EINVAL`); `nonblocking` maps to `LOCK_NB` (4), so the closed bit set is `{1,2,4,8}`. Locks are advisory per open-file description. A blocking acquisition sleeps in the kernel and `-EINTR` surfaces **without** restart — a cancelled wait never silently reacquires the lock; nonblocking contention is `-EAGAIN`. The wrapper never closes the descriptor.

`sendfile(fd_out, fd_in, offset, count)` and `copy_file_range(fd_in, offset_in, fd_out, offset_out, count)` keep every offset on a private stack slot: `copy_file_range` moves neither file position (both offsets are always non-null, so the kernel never consults the positions), while `sendfile` leaves the input position untouched and advances the seekable output position by the number of bytes written (`fd_out`'s `f_pos` grows by `n`). Short transfers are `Ok(n)` with `n <= count` (including `0` past EOF for sendfile). Negative offsets/counts are local `-EINVAL`, foreign fds are `-EBADF`, and kernel errors (`-EINVAL` for unsupported fd pairs or cross-filesystem copies without support, `-EXDEV`, `-ESPIPE`) surface without an EINTR restart. Regular-file to regular-file transfer is the tested path; other fd pairs depend on kernel support. `sendfile` also accepts pipe and stream-socket outputs, but has no `MSG_NOSIGNAL`-style per-call option: under the default `SIGPIPE` disposition a broken destination terminates the process with signal 13 before an error can be returned. `-EPIPE` surfaces whenever that terminate action does not run — `SIGPIPE` ignored, caught by a handler that returns, or blocked on the calling thread (masking is per-thread, not a process-wide state) — and a blocked `SIGPIPE` is only deferred: it stays *pending* and is delivered when the mask is relaxed, killing the process under the default disposition even though the call already returned `-EPIPE`. The facade never changes process signal disposition (`socket_send` remains the send path that passes `MSG_NOSIGNAL`). `copy_file_range` into a pipe is rejected by the kernel with an ordinary error instead.

`clock_getres(clock)` accepts only the closed `Clock` set (Realtime/Monotonic/Boottime → ids 0/1/7), stages the 16-byte kernel record privately, validates `0 <= nanoseconds < 1e9` before publishing `Ok`, and retries `-EINTR` like the clock-read contract. `clock_nanosleep(clock, ns)` is **relative only**: `ns == 0` returns `Ok(0)` locally without a syscall, negative `ns` is `-EINVAL`, absolute deadlines and `remain` are deliberately absent, and `-EINTR` surfaces without restart — the caller re-arms explicitly.

`epoll_pwait2(handle, output, timeout_ns, blocked)` extends the Stage 8b epoll contract with a nanosecond timeout (`-1` blocks, `< -1` is a local `-EINVAL`) and a closed `&[Signal]` set copied into a private 8-byte mask with `sigsetsize` fixed at 8. Kernel `-ENOSYS` (pre-5.11 kernels or filtering) surfaces as `-38` with **no fallback** to `epoll_pwait`; the readiness test accepts either a full pass or `-ENOSYS` and never requires a specific kernel version. Finite timeouts and errors are not restarted.

Ownership model unchanged: all descriptors are borrowed `int` values in `0..INT_MAX`, close stays explicit and is never retried after `-EINTR`, and no raw-syscall facade exists. Deterministic ptrace injections prove: one substitution per watched syscall with no automatic retry (`calls == 1`), short-count publication as `Ok(n)`, local rejects issuing no syscall at all, and `-ENOSYS` propagation. Injected results do not prove real signal delivery or every kernel failure mode.

Native coverage: `tests/linux_alloc_time_stage10_tests.rs` (target/type/arity gates, catalog exports, raw-SIR buffer checks, fallocate/locking/transfer/sync suites, clock queries and measured sleep, epoll_pwait2 readiness/absence, injection matrix and count-only watch). Contract rows: `docs/LINUX_WRAPPER_CONTRACTS.md`.

## Stage 13: vector I/O, pipe transfer and mapped-pages residency — bounded scope complete

**Stage 13 is complete within the agreed Linux x86-64 scope:** the typed vector, splice and page-residency wrappers below are implemented and tested natively at O0–O3, with deterministic ptrace injections for `-EINTR`, `-ENOSYS`, `-EAGAIN` and short transfers. AArch64/RISC-V64/Windows targets reject the wrappers with E0902; no cross-platform execution is claimed.

`preadv(fd, first, second, offset)` and `pwritev(fd, first, second, offset)` take exactly two checked byte slices as a private two-entry `iovec` and never consult or move the descriptor position: `preadv` reads from `offset`, `pwritev` writes at `offset`. Local policy precedes any syscall: fd outside `0..INT_MAX` → `-EBADF`, `offset < 0` → `-EINVAL`. Short transfers publish `Ok(n)` with `n <= total`, a past-EOF read is a valid `Ok(0)`, and `-EINTR` restarts the whole call before any byte is published (offset-based, nothing can be duplicated), so a cancelled attempt never leaks a partial buffer to the caller.

`preadv2(fd, first, second, offset, flags)` and `pwritev2(...)` add the typed `RwFlags{dsync,sync,nowait}` closed struct mapped to `RWF_DSYNC`/`RWF_SYNC`/`RWF_NOWAIT` (kernel bits 2/4/8); the accepted mask is `~15`, so any other bit — including `RWF_HIPRI` and `RWF_APPEND` — is a local `-EINVAL` before the syscall (the count-only watch proves no syscall is issued). `RWF_NOWAIT` may surface a kernel `-EAGAIN` unchanged. Position, short-count and EINTR contracts are identical to the base pair. The facade only opens `O_RDONLY` or `O_WRONLY` descriptors (no `O_RDWR`), so a write-only descriptor legitimately receives `-EBADF` from the read-side calls.

`splice(fd_in, offset, fd_out, count, flags)` moves bytes between descriptors without a userspace bounce buffer. The typed `SpliceOff{Advance,At(at)}` maps to the kernel's nullable offset: `At(at)` passes a private offset word so the input position is **not** advanced (the sendfile document), while `Advance` passes `NULL` so the kernel uses and advances `fd_in`'s position; `at < 0` and negative `count` are local `-EINVAL`, as are fds outside `0..INT_MAX`. `SpliceFlags{move,nonblocking,more}` maps to `SPLICE_F_*` bits 1/2/4. The output position always advances by `n`. Short transfers are `Ok(n)`; there is **no** `-EINTR` restart (a blocking pipe wait follows the `flock` contract). A broken destination raises `SIGPIPE` exactly like `sendfile` — the facade never changes process signal disposition — and `nonblocking` on a regular-file input surfaces the kernel's `-ESPIPE`.

`vmsplice(fd, buf, flags)` publishes caller bytes into a pipe through a private single-entry `iovec`; the kernel reads the caller buffer. `VmspliceFlags{nonblocking,gift}` maps to `SPLICE_F_NONBLOCK`/`SPLICE_F_GIFT` (bits 2/8) — only those two bits are meaningful here, any other combination is a local `-EINVAL` before the syscall (unreachable through the closed struct). `tee(fd_in, fd_out, count, flags)` copies pipe data without ever consuming the source; `TeeFlags{nonblocking,more}` maps to bits 2/4 under the same policy. Both return `Ok(n)` on short transfers and never restart on `-EINTR`.

`msync(mapping, offset, length, sync)` accepts the closed `MsSync{Sync,Async,Invalidate}` enum mapped to kernel bits 4/1/2. Local policy precedes the syscall: negative `offset`, non-positive `length`, either value not page-aligned, or the span outside the mapping's logical bytes → `-EINVAL` with no syscall issued. There is no `-EINTR` restart — an interrupted flush is re-requested explicitly by the caller.

`mincore(mapping, offset, length, out)` queries residency into a bounded output vector whose length must equal `length/4096` (at most 4096 slots = 16 MiB documented cap), otherwise local `-EINVAL`. The kernel writes a private zeroed stack staging buffer; the caller's bytes are published **only** after a successful syscall, so the vector is untouched on every error, and `-EINTR` restarts the query **before** any copy-out (read-only query: the retry is safe and no partial residency state can escape).

`mlock(mapping, offset, length)` and `munlock(mapping, offset, length)` share one link: the same page-aligned range validation (`-EINVAL` locally before any syscall) and no retry — a cancelled lock request must stay observable. Kernel `EPERM`/`ENOMEM` (and every other error) surface unchanged; the borrowed linear owner is never invalidated by the call.

Ownership model unchanged: page wrappers borrow the linear `MappedPages` owner (released only by the explicit unmap/cleanup path), descriptors are borrowed `int` values in `0..INT_MAX`, close stays explicit, and no raw-syscall facade exists. Deterministic ptrace injections prove: one substitution per watched syscall with the documented restart policy (`calls == 1`, or `calls == 2` after an `-EINTR` retry for the preadv family and `mincore`), short-count publication as `Ok(n)`, local rejects issuing no syscall at all (`--count-only`), and `-ENOSYS`/`-EAGAIN` propagation. Injected results do not prove real signal delivery or every kernel failure mode.

Native coverage: `tests/linux_vector_io_stage13_tests.rs` (target/type/arity gates, catalog exports, raw-SIR checks, positioned vector I/O, splice/vmsplice/tee transfer, page residency/flush/lock suites, injection matrix and count-only watch). Contract rows: `docs/LINUX_WRAPPER_CONTRACTS.md`.

## Stage 14: timestamp setters, openat2, process mutation setters, descriptor copy and mapped-slot futex — bounded scope complete

**Stage 14 is complete within the agreed Linux x86-64 scope:** the timestamp, `openat2`, process-group/priority/limit setter, `readahead`, `pidfd_getfd`, dirfd-relative runner and mapped-slot futex surfaces below are implemented and tested natively at O0–O3, with deterministic ptrace injections (EINTR restart policy, no-restart policy, forged errno verdicts) and count-only local-rejection proofs. AArch64/RISC-V64/Windows targets reject the wrappers with E0902; no cross-platform execution is claimed.

`utime(path, atime_sec, mtime_sec)` sets both timestamps to whole seconds through a private `utimbuf`; `utimes(path, a_sec, a_usec, m_sec, m_usec)` and `futimesat(dirfd, path, a_sec, a_usec, m_sec, m_usec)` use a private little-endian `timeval[2]` record, with the kernel rejecting a usec outside `[0, 999999]`. `utimensat(dirfd, path, a_sec, a_nsec, m_sec, m_nsec, flags)` packs the four time words into a private `timespec[2]` record: the nsec words **pass through unvalidated**, so the `UTIME_NOW`/`UTIME_OMIT` sentinels (`-1`/`-2`) reach the kernel exactly as written — the wrapper contract is pass-through, not sentinel support (the environment kernel in this sandbox rejects even both-`OMIT` with `-EINVAL`; that is a kernel-environment property, not a wrapper decision). `flags` is closed to `{0, AT_SYMLINK_NOFOLLOW, AT_EMPTY_PATH, both}`; any other word is a local `-EINVAL` before the syscall. All four helpers close the path to at most 4095 bytes with no interior NUL, `futimesat`/`openat2` close `dirfd` to `-100` or `0..INT_MAX`, and `-EINTR` restarts the syscall inside the host emitter before any timestamp change is observable (proven: `calls == 2`, `injected == 1` for each of `132`/`235`/`261`/`280`/`437`).

`openat2(dirfd, path, flags, perm, resolve)` builds a private 24-byte `open_how` record. `flags` is closed to the exact mode mapping `0`/`0x41`/`0x241`, `perm` to `<= 0777`, and `resolve` to `BENEATH|NO_MAGICLINKS|NO_SYMLINKS|NO_XDEV|IN_ROOT` (`0x2F`); any other word is a local `-EINVAL` before the syscall (count-only watch proves no syscall is issued). Kernel verdicts — including `-ENOENT` for a missing path — surface unchanged.

Process mutation setters are the first process-wide mutators in `std.os`: `setpgid(pid, pgid)` closes both words to `[0, INT_MAX]` before the syscall and surfaces kernel `EPERM`/`ESRCH` unchanged (the tests accept exactly `Ok(0)` or `EPERM` as the kernel's own verdict); `setsid()` returns the new session id, with `EPERM` when the caller already leads a process group; `setpriority(which, who, priority)` reuses the closed `PriorityWhich` set and full-range `who` window of `getpriority`; `setrlimit(kind, soft, hard)` reuses the closed 16-variant `RlimitKind` mapping of `getrlimit`, and the kernel enforces `soft <= hard` (roundtrip plus `soft > hard -> -EINVAL` are tested). `setuid`/`setgid`/`setgroups` remain outside this increment.

`readahead(fd, offset, count)` schedules read-ahead for `[offset, offset+count)` without moving the file position and without transferring bytes; fd/offset/count are closed to non-negative words (`fd < 0`, negative offset or count → local `-EINVAL`, no syscall), and `-EINTR` surfaces as-is (no restart — the call has no observable partial effect to protect). `pidfd_getfd(pidfd, target_fd)` copies a descriptor out of another process: both words close to `0..INT_MAX`, flags are hard-wired `0`, and kernel `EPERM` (ptrace access mode) surfaces without creating a descriptor; out-of-window words are a local `-EINVAL` with no syscall.

`run_at(dirfd, path, arguments, stdin_fd, stdout_fd, stderr_fd)` is the dirfd-relative member of the synchronous runner family: same packed argv, empty environment and status decoding as `run`, lowered to `execveat(322)` with an `AT_EMPTY_PATH` path and an `execve(59)` fallback for the working-directory form. A missing path surfaces `-ENOENT` (`-2`) and a stdio word outside `0..2^21-1` is rejected locally with `-EBADF` (`-9`).

`std.mem.futex_wake(mapping, offset, count)` and `std.mem.futex_waitv(mapping, offset, val, timeout_ns)` operate on a u32 slot inside the caller's linear `MappedPages` owner; the owner pins the address for the duration of the call and `FUTEX_PRIVATE_FLAG` is always set, so the slot is process-private by construction. Local policy precedes every syscall: `offset % 4 != 0`, `offset + 4 > capacity`, `count < 0` or `count > INT_MAX` → `-EINVAL` with no syscall; `futex_waitv` additionally requires `val` to pack into `u32` (negative or `> 0xFFFFFFFF` → `-EINVAL`) and accepts exactly one wait entry (`FUTEX_32`, relative monotonic timeout, `-1` = infinite). Kernel verdicts surface unchanged: value mismatch → `-EAGAIN` (`-11`), timeout → `-ETIMEDOUT` (`-110`), wake with `count == 0` returns `0`. `futex_waitv` carries a deadline and must **not** restart on `-EINTR` (proven: `calls == 1`, substituted `-4` surfaces to the caller); the scoped `std.os.futex_*` v3 owner API remains the cross-task surface.

**Deferred evidence (documented, not claimed):** fork-based cross-process futex proofs and `MAP_PRIVATE` file-backed mapping proofs are **not** part of Stage 14. The mapped-slot wrappers are exercised only through same-process mapped owners; multi-process waiter/waker scenarios, `SCHED_COFORK`-style sharing and private file-backed page semantics remain future evidence work, not completion claims.

Native coverage: `tests/linux_process_time_stage14_tests.rs` (17 tests: target/type/arity gates, catalog exports, `le_word`/`lstat_raw` readbacks, `utime`/`utimensat`/`utimes`/`futimesat` roundtrips with dual-accept kernel verdicts, `openat2` flags/perm/resolve gates, `setpgid`/`setsid` kernel verdicts, `setpriority` nice roundtrip, `setrlimit` roundtrip plus `soft > hard`, `readahead`, `pidfd_getfd`, `run_at`, futex waitv/wake gates, injected-EINTR restart/no-restart matrix and local-rejection count-only watch). Contract rows: `docs/LINUX_WRAPPER_CONTRACTS.md`.
## Stage 14: signal delivery, child wait and scheduler control — bounded scope complete

**Stage 14 is complete within the agreed Linux x86-64 scope:** the typed signal, wait and scheduler-setter wrappers below are implemented and tested natively at O0–O3, with deterministic ptrace injections for `-EINTR`, fabricated statuses and count-only proofs. AArch64/RISC-V64/Windows targets reject the wrappers with E0902; no cross-platform execution is claimed.

`sigprocmask(how, set)` takes the closed `SigHow{Block,Unblock,SetMask}` (kernel 0/1/2) and an arbitrary64-bit `SigSet` (bit k is signal k+1 — `SIGUSR1 = 10` is bit 9 = 512) and returns the **previous** mask from an8-byte private staging record, never from the syscall return value. `sigpending()` publishes the pending∩blocked set from the same private staging. Neither has an EINTR path; a non-zero success status is `-EIO`.

`sigtimedwait(set, timeout)` consumes one signal from `set` without changing the mask or running a handler: `Ok(n >= 1)` is the consumed signal number, `Ok(0)` is the kernel `-EAGAIN` expiry (including the all-zero timeout poll), `Err(-4)` is an unrelated-signal interruption that is **never** restarted; the timeout is a local `Timespec` (seconds `0..INT_MAX`, nanoseconds `[0, 1e9)`) rejected locally otherwise, and the siginfo payload is deliberately not exposed. `sigsuspend(set)` swaps the mask for the duration of the suspension and publishes the kernel's `-EINTR` as `Ok(0)` — the documented completion — with no restart; a suspension interrupted by a pending deliverable signal completes with the signal's default action at that very syscall exit (userspace never resumes past the facade), and a pending default-ignore signal (e.g. `SIGCHLD` at `SIG_DFL`) does not interrupt the suspension at all, matching POSIX.

`sigqueue(target, signal, value)` and `tgsigqueue(tgid, thread, signal, value)` stage a private `SI_QUEUE` siginfo carrying the caller's real `getpid`/`getuid` identity and the value; `ProcessId`/thread ids are validated to `1..INT_MAX` locally (no syscall, `-EINVAL`), the kernel resolves the tid against the tgid (`-ESRCH` on mismatch) and credential checks surface `-EPERM` unchanged. `tgkill(tgid, thread, signal)` is the plain thread-directed send with the same id domains and no restart — an unblocked fatal delivery terminates the caller by design; the facade never changes signal dispositions. `signalfd(set, nonblocking)` always sets `SFD_CLOEXEC` and adds `SFD_NONBLOCK` only for the closed boolean; the helper accepts only the flag domain `{SFD_CLOEXEC, SFD_CLOEXEC|SFD_NONBLOCK}` and hardwires a new descriptor (`fd = -1`); signals must be blocked for the fd to receive them, each `read_some` yields one128-byte `siginfo` record (`si_signo` at offset 0), and a drained nonblocking fd surfaces `-EAGAIN`.

`pselect(fds, interests, revents, timeout_seconds, timeout_nanoseconds, change_mask, mask)` runs readiness and the optional atomic mask swap in one syscall over at most64 descriptors with a closed `PollInterest` per fd, staged in a private416-byte record (timeout, mask, three fd_sets); local policy: equal slice lengths, fd `0..1023`, `timeout_seconds = -1` only with zero nanoseconds, anything else `-EINVAL` before the syscall; `EINTR` surfaces as `Err(-4)` without restart. Trust boundary: a fabricated no-write success cannot be distinguished because input and output share the fd_set buffer.

`waitid(target, flags)` takes the closed `WaitTarget{Any,Pid,Pgid}` and `WaitFlags` struct; at least one of `exited/stopped/continued` is required (local `-EINVAL`, exactly the kernel's rule), `nohang/nowait` pass `WNOHANG`/`WNOWAIT`, and the128-byte infop record is staged privately and decoded into `ChildEvent{code,pid,status}`; a caller without children gets the kernel's `-ECHILD` — there is no owned-child API, so the `Ok` path is covered through the decoded-record injection contract. `sched_yield()` is the no-EINTR reschedule.

Scheduler setters: `sched_setparam(pid, priority)` (pid `0..INT_MAX`, priority `0..99` locally; the kernel's per-policy rule — nonzero priority outside FIFO/RR — surfaces as `-EINVAL`), `sched_setscheduler(pid, policy, priority)` (closed `SchedPolicy`; an unprivileged `Fifo`/`Rr` self-set surfaces the kernel's `-EPERM`), `sched_setaffinity(pid, cpus)` (bounded CPU list staged into a private kernel mask; an empty list or an out-of-range CPU surfaces the kernel's `-EINVAL`, an unknown pid `-ESRCH`) and `sched_setattr(pid, attr)` (versioned `SchedAttr` with its own size field, published through a private56-byte record with request flags hardwired0). None of the setters restart after EINTR: a successful set is observable process state.

Ownership model unchanged: signals target nominal `ProcessId` values with no liveness/ownership claim, descriptors from `signalfd` are borrowed and closed exactly once with `std.os.close`, CPU lists and masks are plain checked slices, and no raw-syscall facade exists. Deterministic ptrace injections prove: `-EINTR` surfaced without retry (`calls == 1`, zero kernel executions), locally rejected arguments issuing no syscall at all (`--count-only`), and a fabricated non-zero status decoded as `-EIO`. Injected results do not prove real signal delivery or every kernel failure mode.

Native coverage: `tests/linux_signal_wait_sched_tests.rs` (target/type/arity gates, catalog exports, block→tgkill→sigpending→sigtimedwait consume/expiry chain, signalfd record read + `-EAGAIN`, waitid `-ECHILD`/local `-EINVAL`, pselect readiness, scheduler setter roundtrips and permission/domain errors, prompt `sigsuspend` interruption, injection matrix). Contract rows: `docs/LINUX_WRAPPER_CONTRACTS.md`.

## Stage 16: path xattrs, socket messages and memory/wait — bounded scope complete

**Stage 16 is complete within the agreed Linux x86-64 scope:** fifteen typed wrappers over path-based xattrs, socket message transfers, `membarrier`, `mlock2` and `nanosleep`, tested natively at O0–O3 (`tests/linux_xattr_msg_tests.rs`). Other targets reject the wrappers with E0902; no raw-syscall facade is exposed.

Path xattrs: `xattr_path_get`/`xattr_lpath_get`, `xattr_path_set`/`xattr_lpath_set`, `xattr_path_list`/`xattr_lpath_list` and `xattr_path_remove`/`xattr_lpath_remove` mirror the stage-8 FD forms over byte paths. Path length is 1..4095 and `user.*` names are re-validated in the host helper (6..255 bytes); output buffers are bounded to 65536 and checked before any copy or syscall. Path and name are copied into private NUL-terminated stack storage, so the kernel never sees caller-owned strings. A zero-length output is the kernel size query and leaves the buffer untouched; a too-small buffer surfaces `-ERANGE` unmodified. Set modes are the closed `XattrSetMode{Upsert,Create,Replace}` (0/1/2). Get/list retry `-EINTR` with fully reloaded arguments; set/remove never retry, so an interrupted mutation stays observable. The `l*` forms act on the link itself.

Messages: `socket_sendmsg`/`socket_recvmsg` move two iovecs through a private zeroed `msghdr` (`msg_name=NULL`, control NULL — ancillary data remains out of scope as decided in stage 7). Flags are closed structs: `SendMsgFlags{dontwait,nosignal,confirm,more}` (mask 0xC840) and `RecvMsgFlags{dontwait,peek,waitall,trunc}` (mask 0x162). Short transfers are `Ok(n)`, never an error, and `-EINTR` retries because zero bytes moved. `socket_sendmmsg` sends exactly two messages with one iovec each; `socket_recvmmsg` receives up to two and publishes `MmsgRead{messages,first_length,second_length}` only after shape-checking the lengths against the destination capacities (unpublished lengths must be 0). There is deliberately no timeout parameter: without `dontwait`, `recvmmsg` waits for both messages (kernel semantics with a NULL timeout). The message forms take no address, so an unconnected datagram socket surfaces the kernel `-ENOTCONN` as-is.

Memory/wait: `membarrier(cmd)` takes the closed `MembarrierCmd` enum (0..10) with flags pinned to 0; `Query` returns the supported mask verbatim and other commands surface kernel errnos unchanged. `std.mem.mlock2(mapping, offset, length, onfault)` forwards the bool as `MLOCK_ONFAULT` under the same page-aligned range validation as stage-13 `mlock`, returns the raw kernel status `int`, and never retries. `nanosleep(ns)` is a relative timeout only: negative values are a local `-EINVAL`, `ns == 0` returns `Ok(0)` without a syscall, and `-EINTR` surfaces without restart and without remaining time — it differs from `clock_nanosleep` only by the absent closed `Clock` parameter.

Ownership model unchanged: descriptors are borrowed `int` values in `0..INT_MAX`, byte paths are caller slices copied privately at the boundary, and no linear owner is created or invalidated by these calls.
## Constant coverage boundary

Linux UAPI is much larger than syscall numbers. It includes versioned constants for filesystems, networking, devices, ioctls, BPF, perf, namespaces, architecture-specific registers and many kernel subsystems. Stage 9's completion is limited to the fixed-value families enumerated above; it does **not** claim to export every macro from every `/usr/include/linux/*.h` or every kernel header. The complete syscall-number name sets and existing core constant groups remain as documented, while wider UAPI coverage is still incomplete. Additional constant families should be added by subsystem with provenance, architecture checks and tests rather than copied into one unreviewable global namespace.

On x86-64, AArch64 and RISC-V64 the numeric ABI is selected at compile time, but target compilation is not a native execution test. Linux-specific operation wrappers must use checked target gates and actual target/runtime tests where available. Windows support will be a separate namespace and API design; Linux syscall numbers must never be treated as Windows system-call identifiers.

## Filesystem links: readlink, symlink and hardlink

`std.os` exposes six typed link operations on Linux x86-64: `readlink_bytes`,
`readlinkat_bytes`, `symlink_bytes`, `symlinkat_bytes`, `link_bytes` and
`linkat_bytes`, implemented over `readlinkat`, `symlinkat` and `linkat`.
`DirFd::Cwd` maps to `AT_FDCWD`; `DirFd::Fd(int)` borrows an existing
directory descriptor, validated to `0..INT_MAX` in the `Fd` branch before the
conversion — so `Fd(-100)` can never alias `AT_FDCWD` from source — otherwise
local `-EBADF`. A closed in-range descriptor cannot be detected locally and
is reported by the kernel as `EBADF` from the syscall itself.
`LinkFollow::Follow` adds `AT_SYMLINK_FOLLOW` for `linkat` only — `link_bytes`
is exactly `linkat(..., NoFollow)` with both dirfds at `AT_FDCWD`, matching
POSIX `link` semantics where the final component symlink itself is linked.
There is no raw syscall executor, no caller-supplied flag word, no
`AT_EMPTY_PATH` and no non-`*at` syscall variants; the raw `host_linkat`
helper reachable from source (`std.fs.host_linkat`) keeps the same closed
flag set — only `0` and `AT_SYMLINK_FOLLOW` are accepted and anything else
returns local `-EINVAL` before the syscall.

Paths are arbitrary byte slices: non-UTF-8 names work end to end. Interior
NUL → local `-EINVAL`, length above 4095 bytes → local `-ENAMETOOLONG`,
out-of-range dirfd → local `-EBADF`, all before the kernel. `readlink` returns
`Ok(n)` with exactly `n` bytes placed and **no appended NUL**; a short output
buffer truncates silently, and `n == len(out)` cannot distinguish truncation
from an exact fit — that limitation is part of the contract. Kernel failures:
EINVAL for a non-symlink, ENOENT for a missing path, ENAMETOOLONG for long
paths. Empty paths are rejected by the API before the syscall with local
`-ENOENT`: the kernel's `O_PATH` empty-path `readlinkat` special case is not
reachable through descriptors these wrappers create, so the result is
deterministic for every descriptor a program can name here. `AT_EMPTY_PATH`
is never passed to the kernel; zero-length output buffers cannot be expressed
in source (Golda rejects `[T; 0]`).

`symlink` targets may be relative, dangling or non-UTF-8; an existing link
name returns EEXIST. `link`/`linkat(NoFollow)` never follow the final
component; `Follow` resolves it (dangling → ENOENT) and hard-links the
resolved inode, raising the target's link count. Linking a directory returns
EPERM, a missing source ENOENT, an existing destination EEXIST. Successful
calls create exactly one directory entry; failed calls leave the filesystem
unchanged. Symlinks and hardlink names are removed with `unlink_bytes` like
regular files; content persists while any hardlink name remains.

EINTR policy: `readlinkat` retries (read-only query, no side effects);
`symlinkat` and `linkat` never retry because their directory-entry effect may
already have occurred, so `-EINTR` surfaces as `Err(-4)`. The policy is
verified by test-only ptrace injection at O0–O3
(`tests/support/linux_links_eintr_fault.py`), which substitutes the syscall
result without executing the kernel call.

Only Linux x86-64 is supported; AArch64, RISC-V64, Windows and bare-metal
targets are rejected with E0902 at compile time. Tests:
`tests/linux_links_tests.rs` — native O0–O3 roundtrips on real files
(symlink/hardlink creation, both `LinkFollow` modes, relative targets and
dirfd scoping, non-UTF-8 names, buffer boundaries, error codes, cleanup),
source-level type/arity negatives, raw-SIR intrinsic arity/type/target/
lifetime negatives and injected EINTR retry policy.

## Process context: getcwd and uname

`std.os` exposes two bounded Linux x86-64 process-context queries with no
raw syscall escape: `getcwd_bytes` for the working directory and
`uname_bytes` with typed `UtsField` observers for the system identity
record.

`getcwd_bytes(out)` publishes the NUL-terminated absolute path into `out`
and returns `Ok(n)` where `n` is the kernel's total byte count — the path
plus its trailing NUL, so `out[n - 1] == 0`. The kernel never truncates:
a buffer too small for the current path is `ERANGE`, not a partial path.
The capacity policy is local and checked before the syscall: at least2
bytes (any path plus NUL) or `-ERANGE`, at most PATH_MAX (4096) bytes or
`-ENAMETOOLONG`, and a successful call must report `2 <= n <= len(out)`.
`[T; 0]` output is unreachable from source (Golda rejects it).

The publish is transactional: kernel bytes land in a private staging
buffer and are copied into `out` only after every check passes, so `out`
is unchanged on every `Err` — even a hypothetical kernel partial write
toward a faulting destination never reaches the caller. Before
publishing, the staged result must satisfy the whole promised format:
count in `[2, len(out)]`, the kernel's `"(unreachable)/..."` marker
(`fs/d_path.c`, disconnected cwd after `chroot`) rejected with
`-ENOENT`, a leading `/`, and the byte at `n - 1` equal to the NUL the
count includes (`-EINVAL` otherwise).

Trust boundary: under real Linux syscall semantics the kernel provides
this format, and the wrapper validates it anyway, so a published path is
absolute in both cases — but the guarantee is explicitly *not* claimed
for results the wrapper cannot check (a substituted syscall result that
somehow passed every validation above is published as validated). Test
evidence keeps the same distinction: ptrace/seccomp fault injection
proves how the wrapper behaves **given** a substituted result (staging,
validation and untouched-buffer guarantees on error paths, at O0–O3);
it does not prove that the kernel produces such results. Real kernel
semantics are covered by the O0–O3 roundtrip tests and by the
capability-gated namespace+chroot reproduction
(`tests/support/linux_cwd_unreachable.py`), which needs user namespaces
and therefore **skips with a loud structured report** when the policy of
the kernel/container/seccomp forbids them — only for recognized
capability errnos (EPERM/ENOSYS/EAGAIN); unexpected errnos, EOF and
internal errors are always diagnosable failures, never skips. The
mandatory execution is a real CI job,
`.github/workflows/unreachable-cwd.yml`, which sets
`GOLDA_FORCE_UNREACHABLE_TEST=1` on every push/PR so unavailability
there becomes a hard failure; the gate matrix and the harness
classification itself are covered by automatic tests
(`unreachable_gate_classifies_skip_force_and_unexpected`,
`unreachable_harness_gate_paths_are_checked_automatically`).

`uname_bytes(out)` publishes exactly the390-byte Linux x86-64
`struct utsname` — six fixed65-byte NUL-terminated slots
(sysname, nodename, release, version, machine, domainname) — and returns
`Ok(390)`. Because the kernel writes the fixed record blindly, buffers
below390 bytes are rejected locally with `-EINVAL` before the syscall;
larger buffers keep everything past byte390 untouched. The publish is
transactional here as well: the kernel writes the record into a private
staging buffer and `out` is copied only after the kernel reports
success, so `out` is unchanged on every `Err` without relying on any
assumption about kernel partial-fault writes. The typed observers read
the record without exposing
the raw layout arithmetic: `uname_field_len(out, field)` returns the
length of one `UtsField` slot (`-1` when the slot does not fit the buffer
or holds no NUL within65 bytes) and `uname_field_equals(out, field,
expected)` compares a slot against an exact byte slice (`1` or `0`,
never reading past the slot). Observers are meaningful only after a
successful `uname_bytes`.

EINTR policy: both `getcwd` and `uname` are read-only queries with no
side effects, so the host helpers retry on `-EINTR` — the same policy as
`readlinkat`. It is verified by test-only ptrace injection at O0–O3
(`tests/support/linux_cwd_uname_fault.py`), which substitutes the syscall
result without executing the kernel call; a count-only run additionally
proves that locally rejected buffers issue no syscall at all.

The same injector carries the mandatory error-path regressions that need
no special kernel policy: it writes nonzero bytes into the staging
buffer and returns a substituted result — partial write + non-restartable
`-EFAULT` for both queries, the `(unreachable)/` marker with a success
count, an anomalous getcwd count above capacity, and malformed formats
(path not starting with `/`, missing trailing NUL) — and every case must
surface the documented `Err` with the caller buffer byte-for-byte
untouched. Proof boundary, stated explicitly: these runs demonstrate the
wrapper's behavior *given* a substituted syscall result; they do not
demonstrate that Linux produces such results (that is the roundtrip and
capability-gated chroot coverage above), and they do not depend on
seccomp/userns policy because the syscall itself never executes.

Only Linux x86-64 is supported; AArch64, RISC-V64, Windows and bare-metal
targets are rejected with E0902 at compile time, including the pure field
observers (the `utsname` layout is Linux-specific). Tests:
`tests/linux_cwd_uname_tests.rs` — native O0–O3 exact-path roundtrip,
buffer bounds with untouched sentinels, the fixed390-byte record and
field layout, source-level type/arity negatives, raw-SIR intrinsic
arity/type/target/lifetime negatives, injected EINTR retry policy,
mandatory ptrace-injected error paths (partial `EFAULT`, marker,
count > capacity, malformed formats — untouched buffer each) and the
capability-gated real namespace+chroot `(unreachable)` rejection
(skips with a structured report where user namespaces are forbidden;
mandatory under `GOLDA_FORCE_UNREACHABLE_TEST`).
## Entropy: getrandom

`std.os` exposes one typed entropy query on Linux x86-64:
`std.os.getrandom(out: &mut [u8], flags: GetrandomFlags) -> Result[int, int]`,
implemented over the raw `getrandom(2)` syscall (x86-64 number 318) inside a
closed typed surface — there is no general raw-syscall executor behind it.

`GetrandomFlags { nonblock, random, insecure }` is a closed struct whose
fields map to `GRND_NONBLOCK` (1), `GRND_RANDOM` (2) and `GRND_INSECURE` (4);
the wrapper OR-combines them before the call. `random` together with
`insecure` is rejected locally with `Err(-22)` and never reaches the kernel
(verified with a `--count-only` ptrace run), as do negative flag words and
counts above `INT_MAX` arriving through forged raw-SIR calls. The local
check is fail-fast defense, not a replacement for kernel validation: Linux
itself rejects unknown `GRND` bits (8, 256, ...) and the conflicting
`RANDOM|INSECURE` combination with `EINVAL`, confirmed by a test probe of
raw syscall 318.

Field warnings: `insecure` (`GRND_INSECURE`, Linux 5.6+) may return output
produced before the CSPRNG is initialized — such output is unfit for
cryptographic secrets, and kernels without the flag (Linux older than
5.6, unless backported) may fail it with `EINVAL`. `nonblock`
(`GRND_NONBLOCK`) surfaces `-EAGAIN` when the requested source is not
ready — the CRNG not yet initialized for the default source; on kernels
before 5.6 an empty input entropy pool under `GRND_RANDOM` (since Linux
5.6 `GRND_RANDOM` is ignored and the urandom source is used) — and is
not a generic "exhausted pool" signal.

The kernel writes directly into the caller's buffer. `Ok(n)` reports the
number of bytes written: `n == len(out)` for a normal full read,
`0 < n < len(out)` whenever the kernel stops early without an error — a
signal interrupting a large `flags=0` request (reproduced on this kernel
with a 16 MiB buffer: 335872–405504 bytes returned), or, on kernels
before Linux 5.6 where `GRND_RANDOM` still selects the input pool, a
drained `GRND_RANDOM` pool (since 5.6 the flag is ignored) — and
`n == 0` only for the empty slice, which performs no syscall. Partial success is published as-is and never converted into an
error; a short read is distinguished from an error only by `Ok(n)` with
`n < len(out)`. This handling is covered by a deterministic ptrace test
that writes a known prefix into the child's buffer and returns a reduced
count (`--poke-bytes`/`--return-n`); that injection exercises the facade's
publication of `Ok(n < len)`, not real kernel signal delivery, which is
documented rather than forced.

Error guarantees are split by where they are raised. Local rejections
before the syscall — invalid flag combinations, the oversized-count guard,
the empty request — leave the caller's buffer untouched by construction
and are tested (`--count-only` runs assert that no syscall is issued).
Once the buffer has been handed to the kernel, error returns assume a
conforming kernel and memory with no trace/seccomp layer subverting the
result: `-EINTR` (-4) surfaces without a restart
(the kernel copies nothing before returning it, so re-entering a blocking
entropy wait would silently extend the caller's request), `-EAGAIN` (-11)
reports a not-ready source under `NONBLOCK`, `-ENOSYS` (-38) marks a
kernel without getrandom, and `EFAULT` is unreachable because the slice
always carries a valid pointer. No claim is made about buffer state under
a subverted syscall result or a non-conforming kernel; an anomalous
successful count above `len(out)` (possible only with a subverted result)
is converted to `Err(-5)` and tested by injection, without asserting that
the buffer stayed untouched in that case.

Only Linux x86-64 is supported; AArch64, RISC-V64, Windows and bare-metal
targets are rejected with E0902 at compile time. Tests:
`tests/linux_getrandom_tests.rs` — native O0–O3 buffer contracts (prefill,
fill, locally rejected combination, raw intrinsic path), source-level
type/arity negatives, raw-SIR intrinsic arity/type/target/lifetime
negatives, catalog exports, injected EINTR without restart, deterministic
partial-result publication (`--poke-bytes`/`--return-n` prefix write with
a reduced count), anomalous `n > len` conversion to `Err(-5)`, valid flag
combinations 3/5 proven to reach the kernel (capability-aware outcomes,
including the documented `EINVAL` for `GRND_INSECURE` on kernels without
the flag), a capability-aware kernel probe pinning `EINVAL` for
unknown/conflicting `GRND` bits without forcing blocking waits, a
deterministic injected-`EINVAL` propagation test for kernels without
`GRND_INSECURE`, and `--count-only` runs proving locally rejected flags
and the empty slice issue no syscall
(`tests/support/linux_getrandom_eintr_fault.py`, one injection per run,
`calls`/`injected` counts asserted). The oversized-count guard above
`INT_MAX` cannot be forced natively (zero-length arrays are E0107 and a
larger-than-2 GiB slice is not constructible), so it is covered by the
wrapper code and raw-SIR verification only.

## System information, priorities, scheduler attributes and capabilities: stage 11

Twelve read-only, idempotent queries on Linux x86-64. Each is a closed typed
facade over one pinned x86-64 syscall number (no general raw-syscall executor,
no setter variant): every kernel record lands in a private staging buffer and
is copied out only after the kernel reports success and the facade has
validated the shape, so the caller's state is unchanged on every error. All
twelve helpers retry `-EINTR` inside `host_runtime_x86` (a read-only query has
nothing to restart ambiguously), reject out-of-domain arguments on the full
i64 domain before any syscall (so a 64-bit value can never truncate into a
valid pid), and are rejected with E0902 on AArch64, RISC-V64, Windows and
bare-metal targets.

### `getcpu`, `sysinfo`, `times`

`std.os.getcpu() -> Result[CpuLocation, int]` — `CpuLocation { cpu, node }`
from the kernel's two u32 words. The third syscall argument (`tcache`) is
always NULL: user-side caching is out of scope. The helper presets its
private staging to an all-ones sentinel on every attempt and verifies the
kernel overwrote both words before copying, so a fabricated no-write
success (e.g. a seccomp filter returning errno 0) is `-EIO`, never copied
stale bytes. `sysinfo` publishes exactly the 112-byte x86-64
`struct sysinfo` record from a private staging buffer that is re-zeroed on
every attempt (including EINTR retries), so a no-write success publishes
defined zeros rather than stale stack — and because `total_ram` and
`mem_unit` are never zero on a real kernel, the facade then fails closed
with `-EIO`. Field widths are exact kernel widths: `uptime` is
`__kernel_long_t`, the loads and memory fields are `__kernel_ulong_t`
(exposed as the full 64-bit `int` bit pattern, never masked to 32 bits;
real values are far below 2^63), `procs` is `__u16`, `mem_unit` is
`__u32`; loads are returned raw — their fixed-point scale is 65536 — and
memory fields are in `mem_unit` units. The four alignment-padding bytes
after `mem_unit` are never published (`reserved` is always 0). `times`
classifies the raw return as errno exactly on the Linux interval
`[-4095, -1]` inside the helper (the raw syscall returns elapsed ticks in
the same register): an errno-range return is passed through WITHOUT
copying the staging record, a negative return outside the interval is
`-EIO`, and any non-negative return is the elapsed count published
verbatim with the four process-time fields as the unsigned `clock_t` bit
patterns of the 32-byte record. Kernel `-ENOSYS` (a kernel configured
without the call) surfaces as-is for all three.

### `getpriority`, `ioprio_get`

`std.os.getpriority(which: PriorityWhich, who: int) -> Result[int, int]` —
`PriorityWhich` is the closed enum `{Process, ProcessGroup, User}`. The pid
is validated `0..=INT_MAX` on the full i64 in the facade (`Err(-22)` locally,
verified by `--count-only` ptrace runs); a dead pid surfaces the kernel's
`-ESRCH`. `nice = 20 - raw`, with the raw value required in `[1, 40]`
(anything else — including a substituted result — is `-EIO`).
`std.os.ioprio_get(which: IoPrioWhich, who: int) -> Result[IoPrioInfo, int]`
decodes the packed kernel word exactly: class bits 13-15 onto the closed
`IoPrioClass` `{None, RealTime, BestEffort, Idle}`, level bits 0-2, hint bits
3-12. Raw 0 — class NONE with all data zero — is a legitimate success: it
is what an unset PROCESS target (and an aggregate with nothing set)
reports, and the helper preserves it instead of rejecting everything
below 1. By contrast, NONE with any nonzero data bit, classes 4-7, bits
above 15, or a nonzero hint with any class other than Idle are not kernel
outcomes and are `-EIO` — the facade never invents a class for you.
PROCESS reads the single thread's own priority; ProcessGroup/User read
the kernel's aggregate (highest-priority member), which this facade
passes through without reinterpretation.

### Scheduler queries

`SchedPolicy` is the closed enum `{Other, Fifo, RoundRobin, Batch, Idle,
Deadline}`; an unknown kernel code is `-EIO`, not a best-effort decode.
`sched_getscheduler(pid) -> Result[SchedPolicyInfo, int]` returns the policy
and `reset_on_fork` as an `int` 0/1 (`SCHED_RESET_ON_FORK` bit) — Golda
cannot mix enum and bool fields inside a struct returned in a `Result`, so
the flag is an int by type, not by preference. The returned word is
validated against the FULL mask: only bit 30 may accompany the policy
code, so raw 65536 (or any stray bit) is `-EIO`, not a masked-down policy
0. `sched_getparam(pid) ->
Result[int, int]` publishes only the 4-byte `sched_priority` word: the kernel
initializes nothing else of `struct sched_param`, so no other field exists to
expose. `sched_get_priority_min/max(policy)` return the kernel's static
bounds, additionally validated to `0..=INT_MAX` in the facade (`-EIO`
outside). `sched_rr_get_interval(pid) -> Result[Timespec, int]` reuses the
existing validated `Timespec` (seconds >= 0, nanoseconds in `[0, 1e9)`,
otherwise `-EIO`); an all-zero interval is also `-EIO`, since a zero
quantum is never a kernel outcome (other policies report the default
slice) — which makes a fabricated no-write success fail closed here too.
`sched_getattr(pid) -> Result[SchedAttr, int]` requests the fixed 56-byte
form of `struct sched_attr` with a zero flags word in the REQUEST (the
facade never sets `SCHED_FLAG_RESET_ON_FORK` itself) and decodes by exact
kernel widths: `nice` is the sign-extended `__s32` at offset 16 and
`priority` the separate `__u32` at offset 20 (reading one 64-bit word
across both would fold a nonzero priority into `nice`). Two explicit
policies cover the returned record: (1) flags — any combination of the
UAPI `SCHED_FLAG_*` bits (`SCHED_FLAG_ALL`, 0x7F: RESET_ON_FORK, RECLAIM,
DL_OVERRUN, KEEP_POLICY, KEEP_PARAMS, UTIL_CLAMP_MIN/MAX) is legitimate
returned state and passes through; any bit outside that mask is an
unknown future flag and fails closed with `-EIO` rather than being
silently dropped. (2) size — kernels report `min(requested, their struct
size)`: 56 currently, 48 (`SCHED_ATTR_SIZE_VER0`) on pre-util kernels, in
which case the util fields were never written and read back as 0 from the
zeroed staging ("not provided by this kernel"); any reported size outside
`[48, 56]` — including 0, which the helper deliberately leaves when it
does NOT preset the size field, so a fabricated no-write success reads 0 —
is `-EIO`. `util_min`/`util_max` must additionally lie within
`[0, 1024]` ppm.

### `capget`

`std.os.capget(pid) -> Result[Capabilities, int]` uses only capability ABI
version 3 (`0x20080522`) and exposes both 32-bit words of effective,
permitted and inheritable sets (capabilities 0..63). The bounding set is
deliberately not exposed: it needs its own contract. Versions 1 and 2 are
never offered. `capset` (privileged mutation) stays out of scope.

### Trust boundary and tests

As with the earlier query facades, the validation is a trust boundary against
substituted results as well: kernel-shaped garbage (unknown policy codes,
out-of-range priorities, malformed hint bits, records poked by the
fault-injection harness) is rejected with `-EIO`/`-EINVAL` instead of being
published. This is not a claim under an actively hostile kernel — it is the
same conforming-kernel assumption as the rest of `std.os`, plus fail-closed
decoding of anything the kernel should never return.

Staging hygiene is part of that boundary. Every record helper zeroes its
private staging on EVERY attempt (fresh EINTR retries included; `getcpu`
presets an all-ones sentinel instead), so a substituted or fabricated
no-write "success" — verified against a real seccomp filter returning
`SECCOMP_RET_ERRNO | 0`, which reports success without executing or
writing anything — can only ever publish defined bytes, never
uninitialized stack. Where the kernel contract carries an invariant, the
facade fails closed on it: sysinfo's never-zero `total_ram`/`mem_unit`,
sched_getattr's reported-size range (the buffer's size field is
deliberately not preset), getcpu's sentinel words, and rr's nonzero
quantum. For `times`, `sched_getparam` and `capget` no such invariant
exists — an all-zero record is indistinguishable from a legitimate
outcome (a just-booted elapsed count of 0, an SCHED_OTHER priority of 0,
an empty capability set) — so a fabricated success there yields the
defined zero record under the conforming-kernel assumption; the guarantee
is "no uninitialized disclosure", not proof the kernel wrote. Synthetic
fault injection (ptrace pokes/fake returns, the seccomp filter) tests
exactly this robustness/publication boundary; it is not an assertion of
ordinary kernel behavior.

Tests: `tests/linux_sysinfo_sched_tests.rs` — catalog exports, stage-11
target gate (E0902 x 12 on every non-Linux-x86-64 target), source-level
type/arity negatives, irq-safe and pure-function rejection for all twelve
facades, raw-SIR intrinsic arity/types/target/lifetime and forged-descriptor
negatives, a frozen shared-buffer lifetime negative, native O0-O3 value and
cross-consistency checks (getpriority nice vs `sched_getattr` nice, policy
agreement between scalar and record queries, per-policy priority-bound table
including the kernel-reported DEADLINE `(0, 0)` form), facade and raw-helper
error paths with count-only no-syscall proof for local rejections, injected
`-EINTR` retry for eight of the syscalls (the rest are covered by the same
helper pattern), anomalous scalar results converted to `-EIO`, and poked
records decoded exactly (capget pattern) or rejected (sched_attr size).
The injector is `tests/support/linux_sysinfo_sched_fault.py` with per-syscall
ABI assertions on the register state it intercepts. The review-regression
tests additionally pin: the exact `[-4095, -1]` errno interval (fake
returns -16/-17/-38/-4095/-4096 through facade and raw helper, with a
sentinel-filled caller buffer proving no copy on error), `sched_getattr`
nice/priority/flags/size decoding against poked records plus the real
`getpriority(pid 3)` cross-check, full-width sysinfo fields against a
poked record with high halves set, ioprio NONE and bad-shape handling,
full-mask sched_getscheduler validation, and fabricated no-write success
under a real seccomp filter (facade `-EIO` where an invariant exists,
defined zeroed bytes — never sentinel or stale stack — at the raw
helpers).
## Process identity and resources

`std.os` exposes fifteen read-only process identity and resource queries on
Linux x86-64, each a closed typed facade over its raw syscall — there is no
raw-syscall executor behind them. Since Stage 14 the catalog also contains
four process mutation setters — `setpgid`, `setsid`, `setpriority` and
`setrlimit` (documented in the Stage 14 section below) — so "read-only"
describes the query families in this section, not the whole module.
`setuid`/`setgid`/`setgroups` remain separate design work requiring its
own approval.

- Scalars `std.os.getuid()`, `geteuid()`, `getgid()`, `getegid()`,
  `getppid()`, `gettid()`, `getpgrp() -> int` are infallible kernel
  queries returned as plain non-negative ints (`getppid` reports the
  parent as seen in the caller's PID namespace and is `0` only when that
  parent lies outside the visible namespace — a same-namespace orphan
  reparented to init reports init's pid, normally `1`, not `0`;
  `gettid` equals the pid only for the
  main thread).
- `std.os.getpgid(pid)`, `getsid(pid) -> Result[int, int]`: every `pid`
  outside `0..=INT_MAX` (negative **or** above `INT_MAX`) is rejected
  locally with `Err(-22)` and issues no syscall. This is a deliberate
  local bound, not a mirror of kernel behavior: `pid_t` is signed
  32-bit, so the kernel silently truncates out-of-window pids on both
  signs (`2^32` and `-2^32` both truncate to `0` = self, and
  `-2^32 + live_pid` resolves that live pid), while an in-range
  negative like `-1` reaches the kernel and comes back `ESRCH`, not
  `EINVAL`. `pid = 0` addresses the caller; kernel `ESRCH` for
  in-window pids surfaces unchanged — observed only while the
  identifier stays unallocated, since a reaped pid may be recycled
  before this query runs. The source-callable raw helper
  `linux_host_session_query` enforces the same `0..=INT_MAX` window
  itself, so direct raw calls cannot bypass the bound either.
- `std.os.getresuid()`, `getresgid() -> Result[ResIds, int]` decode the
  real/effective/saved triplet from a private buffer that must be exactly
  12 bytes, so a forged slice can neither narrow nor widen the three
  kernel writes.
- `std.os.getgroups(&mut out) -> Result[int, int]` fills 4-byte group ids
  with `slots = len(out) / 4` checked against the real capacity without
  multiplication (a forged slot count cannot wrap past the comparison;
  a set that does not fit surfaces the kernel's `Err(-22)` with the
  documented untouched-buffer behavior), and
  `std.os.getgroups_count() -> Result[int, int]` is the `getgroups(0, NULL)`
  size query. The two calls are not atomic — only a privileged
  `setgroups(2)` can change the set in between.
- `std.os.getrlimit(kind: RlimitKind) -> Result[Rlimit, int]` is the read
  half of `prlimit64` only: pid `0`, the new-limit pointer hard-wired to
  `NULL` in the raw helper, so this path can never mutate limits;
  `RlimitKind` is a closed 16-variant enum. `-1` decodes as
  `RLIM_INFINITY` (no limit).
- `std.os.getrusage() -> Result[Rusage, int]` is `RUSAGE_SELF` only —
  `RUSAGE_CHILDREN` depends on reaping order and is deliberately not
  expressible. The kernel copy-out is a fixed 144-byte record on x86-64
  (BSD Reno layout with the always-zero `ixrss`/`idrss`/`isrss` slots), so
  the raw helper demands a slice of exactly 144 bytes — a smaller buffer
  would be overrun by the kernel — and the facade decodes from a private
  buffer (times in microseconds, `maxrss_kb` in KiB; usage is monotone
  within a process).

Numeric identifiers are not capabilities: a pid/tid/uid/gid value read
here proves nothing about ownership, authority or liveness of the process
it names — identifiers are recycled by the kernel, and the contracts say
this explicitly instead of implying handle semantics.

Error policy is split by where a rejection happens. Local guards
(negative pid, pid above `INT_MAX` in the session queries, where the
kernel would truncate `pid_t` and resolve another process,
out-of-closed-range kind/resource/who, wrong buffer
length, slot overflow) return `Err(-22)` before any syscall; kernel
errors (`ESRCH`, `EPERM`, and the kernel's own `EINVAL`) surface
unchanged as `Err(-errno)`. Under a subverted negative result the
`Result` facades return `Err` instead of decoding zeros; buffer state
after a subverted successful result is not claimed. The scalar identity
queries are infallible on the kernel path and therefore return plain
ints rather than `Result`.

Only Linux x86-64 is supported; AArch64, RISC-V64, Windows and
bare-metal targets are rejected with E0902 at compile time. Tests:
`tests/linux_identity_tests.rs` — native O0–O3 value contracts
(`getpgid(pid) == getpgrp`, `getsid` consistency, groups filled into a
`NGROUPS_MAX`-sized buffer against a baked `os.getgroups()` snapshot (no
fixed ambient-group-count assumption), `getrlimit` compared against baked
python `resource` values, rusage non-negative and monotone, real/effective
uids cross-checked against the scalar getters while the saved uid is not
assumed equal to real, `pid_t` boundaries — `getpgid(INT_MAX)` ->
`ESRCH` since `pid_max <= 2^22`, `INT_MAX+1`/`2^32`/`2^32+pid` ->
local `-EINVAL`), the negative window in both the facades and the raw
helper (`-1`, `INT_MIN-1`, `-2^32`, `-2^32 + live pid` × both kinds
-> local `-EINVAL`, no syscall — the kernel would truncate wide
negatives to `0` = self and answer `ESRCH` for `-1`),
`ESRCH` on a spawned-and-reaped child baked from the
harness while the pid stays unallocated, a recycled pid tolerated),
source-level type/arity negatives, raw-SIR
kind/buffer-length/resource/who negatives,
catalog exports, and a count-only ptrace injector proving the local
guards — including every `pid > INT_MAX` form in both facades and the
raw helper — issue no syscall. Injection evidence (forged returns,
syscall counts) is kept strictly separate from real-kernel runs.

## Stage 14b: typed path metadata and filesystem state

Fifteen closed typed facades over their raw syscalls. Every wrapper that
returns a record zeroes a private staging buffer before the call, copies
the record out **only on kernel success**, and validates published fields
before decoding; local boundary rejections return `Err(-22)`/`Err(-36)`/
`Err(-2)` **before** any syscall, kernel errors (`EPERM`, `ESRCH`,
`EBADF`, `ENOSYS`, the kernel's own `EINVAL`) surface unchanged, and
decode refusals on a subverted success return `Err(-5)` instead of a
partially published record. Path arguments are byte slices: interior NUL,
length >4095 and empty-path boundaries are decided locally, and the host
helper copies the path into private stack storage with a forced trailing
NUL so a forged slice can never expose caller memory to the kernel.

- `std.os.statx(path, flags: StatxFlags, mask: StatxMask) -> Result[Statx, int]`
  is `statx(2)` with a closed flag set (`AT_SYMLINK_NOFOLLOW=0x100`,
  `AT_EMPTY_PATH`, `AT_NO_AUTOMOUNT`) and a closed `StatxMask` record of
  `STATX_*` bits (type, mode, nlink, uid, gid, atime/mtime/ctime + nsec,
  ino, size, blocks, btime); an all-zero mask and unknown/zero-degenerate
  published masks are rejected locally (`-22`) or at decode (`-5`), paths
  longer than 4095 bytes give `-36` and an empty path without
  `AT_EMPTY_PATH` gives `-2`. The kernel may add unrequested known mask
  bits (`MNT_ID`, `DIOALIGN`); the decode accepts the full known range.
- `std.os.stat_bytes(path)`, `std.os.lstat_bytes(path)` — the same typed
  `Statx` record over `newfstatat(2)` with `flags=0` (follow) and
  `AT_SYMLINK_NOFOLLOW` (no follow). The pre-existing
  `std.os.lstat`/`lstat_raw` surface is unchanged; both new wrappers are
  built and tested uniformly over the same decode.
- `std.os.access_bytes(path, mode) -> Result[int, int]` — mode is a closed
  subset of `{read=4, write=2, execute=1}` (0 = `F_OK`, anything else
  local `-22`); real-uid semantics (not effective) are the kernel's
  `access(2)` behavior and are not re-implemented.
- `std.os.faccessat_bytes(dirfd, path, mode, flags)`,
  `std.os.faccessat2_bytes(dirfd, path, mode, flags)` — mode as above,
  flags a closed subset of `{AT_EACCESS, AT_SYMLINK_NOFOLLOW,
  AT_EMPTY_PATH}`; `faccessat2` hands the flag word to the kernel
  unchanged (no faccessat(2) unknown-bit quirk on older kernels).
- `std.os.statfs_bytes(path)`, `std.os.fstatfs(fd) -> Result[Statfs, int]`
  — zeroed 120-byte staging, copy-out only on success, published-field
  validation (`frsize > 0`, otherwise decode refusal `-5`).
- `std.os.fchmod(fd, mode)` — mode must be within `0o7777`, else local
  `-22`; `std.os.fchmodat_bytes(dirfd, path, mode, flags)` is the path
  variant over a typed `DirFd` with flags closed to
  `{AT_SYMLINK_NOFOLLOW}`.
- `std.os.fchown(fd, uid, gid)` — `uid`/`gid == -1` means "do not
  change" (documented), anything outside `[-1, 2^32-1]` is local `-22`,
  and kernel `EPERM`/`ESRCH` surface unchanged.
  `std.os.fchownat_bytes(dirfd, path, uid, gid, flags)` is the path
  variant with flags closed to `{AT_SYMLINK_NOFOLLOW, AT_EMPTY_PATH}`;
  `std.os.lchown_bytes(path, uid, gid)` changes ownership without
  following the final symlink.
- `std.os.mkdirat_bytes(dirfd, path, mode)` — the dirfd variant of
  `mkdir_bytes`; mode closed to `0o7777`, the kernel applies the process
  umask, and `EEXIST`/`EACCES` surface unchanged.
- `std.os.truncate_bytes(path, length)` — the path sibling of the
  existing FD-based `std.os.truncate`; `length < 0` is local `-22`, and
  shortening/extension keep plain kernel semantics (the tail is dropped
  immediately, extension reads as zero bytes).

EINTR policy follows the shared rule: queries (`statx`, `stat_bytes`,
`lstat_bytes`, `access_bytes`, `faccessat_bytes`, `faccessat2_bytes`,
`statfs_bytes`, `fstatfs`) retry on `EINTR` inside the host helper;
mutations (`fchmod`, `fchmodat_bytes`, `fchown`, `fchownat_bytes`,
`lchown_bytes`, `mkdirat_bytes`, `truncate_bytes`) surface `EINTR`
without a restart; no wrapper ever closes-and-retries a descriptor.

Tests: `tests/linux_paths_meta_tests.rs` — native O0–O3 value contracts
(statx fields cross-checked against `stat_bytes`/`lstat_bytes` on `/tmp`,
statfs/frsize sanity, positive calls for every wrapper), local `-EINVAL`
negatives for every closed boundary (mask/flag/mode/length windows,
path length, empty path), target-gate negatives (E0902), and ptrace
fixtures `tests/support/linux_statx_fault.py` /
`tests/support/linux_statfs_fault.py` proving a partially published
staging buffer (and a synthetic success over the zeroed buffer) is
refused with `Err(-5)` instead of decoded.

## Safe wrapper roadmap

Общие правила error/ownership/buffer contracts и Linux x86-64/AArch64/RISC-V64 syscall ABI зафиксированы в [Linux safe-wrapper rules](LINUX_SAFE_WRAPPER_RULES.md). Typed anonymous page-mapping API реализован на всех трёх Linux ABI: x86-64 native runtime tests, AArch64/RISC-V64 cross-target ELF tests O0–O3. Для последних native/emulated runtime execution пока не подтверждалась. `SYS_MADVISE` в каталоге — только номер UAPI; отдельный типизированный `std.mem.advise_pages` поддерживает недеструктивные hints на Linux x86-64.

Wrappers should provide typed, checked operations rather than forwarding arbitrary register values. Current eleven-stage progress:

1. **Inventory:** completed in [the inventory](LINUX_HOST_API_INVENTORY.md); source wrappers and per-target aliases are recorded.
2. **Safe-wrapper rules:** documented in [Linux safe-wrapper rules](LINUX_SAFE_WRAPPER_RULES.md), including errno, ownership, memory, target gates and the three Linux ABIs.
3. **Memory/mappings:** implemented as typed `std.mem` anonymous page mappings with a linear owner and checked protection transitions; `advise_pages` exposes only non-destructive hints on Linux x86-64.
4. **Files/descriptors:** checked byte-path/FD facade, exclusive create/no-replace rename, mkdir/unlink/rmdir, no-follow raw metadata and typed readlink/symlink/hardlink operations (`DirFd`, `LinkFollow`) implemented in `std.os` on Linux x86-64; descriptors are explicit borrowed integers, not linear owners.
5. **Processes/signals:** synchronous checked launch/exact-child wait, validated PID and packed argv helpers, closed signal-send enum and documented limits implemented on Linux x86-64.
6. **Time/readiness:** Realtime/Monotonic/Boottime clocks, `sleep_ms`, `poll_one` and bounded (64-FD) `poll_many` implemented on Linux x86-64; native O0–O3 coverage includes scheduler interaction. The legacy scheduler is a separate interface, not an errno-preserving checked poll replacement.
7. **Network/IPC:** bounded IPv4/IPv6 stream/datagram and AF_UNIX stream socketpair, stream send-all with progress, typed shutdown and explicit-close lifecycle are implemented and tested on Linux x86-64. DNSSEC, pathname sockets, ancillary data and linear socket ownership remain outside this bounded subset.
8. **Synchronization/specialized interfaces:** complete for the bounded Linux x86-64 eventfd, pidfd, memfd, inotify, FD-xattr, epoll, timerfd and getrandom entropy-query subsets described above. Futex is exposed as the scoped `std.os.futex_*` v3 owner API plus the Stage 14 mapped-slot `std.mem.futex_wake`/`futex_waitv` surface (cross-process fork/MAP_PRIVATE proofs deferred and documented); BPF, io_uring, mount/namespaces, perf, ptrace and device ioctl are outside this scope and require dedicated types, policy and kernel/configuration-specific tests.
9. **Thematic UAPI constants:** complete for the bounded fixed-value CAP/IN/MFD/Linux-fcntl/AT/RWH/RWF/DN/seccomp families listed above, with exhaustive name checks and compile-time value assertions on Linux x86-64, AArch64 and RISC-V64. Broader Linux UAPI macro coverage remains incomplete by design.
10. **File allocation/locking/transfer and fine-grained waits:** complete for the bounded Linux x86-64 `fallocate`/`fadvise64`/`sync_file_range`/`syncfs`/`flock`/`sendfile`/`copy_file_range`, `clock_getres`/relative `clock_nanosleep` and `epoll_pwait2` subsets described above, with native O0–O3 tests, deterministic EINTR/short/ENOSYS injections and count-only local-rejection proofs. Range/extent preconditions beyond the local checks remain kernel/filesystem-dependent and are surfaced, not hidden.
11. **Completeness matrix:** pending. Each x86-64 UAPI syscall needs an explicit wrapper/higher-level/conditional/unsupported status plus evidence appropriate to the claim. AArch64 and RISC-V64 remain experimental, outside the current completion scope; cross-compilation alone is not runtime coverage.
12. **Timestamps, openat2, process mutation setters and mapped-slot futex:** complete for the bounded Linux x86-64 `utime`/`utimes`/`futimesat`/`utimensat`, `openat2`, `setpgid`/`setsid`/`setpriority`/`setrlimit`, `readahead`, `pidfd_getfd`, `run_at` (execveat) and `std.mem.futex_wake`/`futex_waitv` subsets described in the Stage 14 section, with native O0–O3 tests, injected-EINTR restart/no-restart proofs and count-only local-rejection watches. Cross-process futex and `MAP_PRIVATE` file-backed proofs remain deferred and documented as such.
13. **Signal delivery/wait and scheduler control:** complete for the bounded Linux x86-64 `sigprocmask`/`sigpending`/`sigsuspend`/`sigtimedwait`/`sigqueue`/`tgsigqueue`/`tgkill`/`signalfd`/`pselect`/`waitid` and `sched_yield`/`sched_setparam`/`sched_setscheduler`/`sched_setaffinity`/`sched_setattr` subsets described in the signal/wait/scheduler Stage 14 section, with native O0–O3 chains (block→deliver→consume, expiry, `EAGAIN`, `ECHILD`, readiness) and ptrace-injected `-EINTR`/fabricated-status proofs; signal dispositions that terminate the process are asserted as prompt death.

A subsystem is complete only when its public signatures, target matrix, error policy, memory/ownership contract, tests and documentation are in place. The syscall number table is a foundation, not completion of all callable Linux syscalls.

### Legacy scheduler interaction

`std.io.io_future(fd)` and `std.sched.io_poll(timeout_ms)` are an older scheduler interface, separate from `std.os` checked polling. On Linux x86-64 it watches readable FDs and returns the number of resolved tasks; kernel `ppoll` errors, including EINTR, are not exposed as errno and leave I/O tasks pending. It does not offer `std.os.poll_many` output publication or closed-interest guarantees. Do not use it when distinguishing timeout from interruption is required. The Linux and bare-metal x86-64 I/O drivers now preserve callee-saved r12–r15; native scheduler/facade interaction is tested on O0–O3, while bare metal is only cross-compiled.

Stage 7 O0–O3 tests also exercise real Unix half-close, reverse-direction traffic and `MSG_NOSIGNAL`; test-only ptrace injection checks partial send, EINTR retry policy, propagated errors and untouched receive buffers. Injected results do not prove real signal delivery or all kernel failure side effects.

IPv4/IPv6 expansion remains **in progress**, not full Linux IP networking: DNSSEC, advanced multicast controls, ancillary data, batched I/O and many other socket options remain absent. The IPv6 tests cover x86-64 native loopback TCP client/server and connected UDP, plus test-only sockaddr byte/EINTR injection. IPv6 availability still depends on host and kernel policy.
