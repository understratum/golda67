# `std.os`: Linux syscall catalog and safe wrapper policy

## Status of this increment

`std.os` contains a versioned **Linux syscall-number catalog** for the Linux 64-bit targets supported by Golda, plus checked file, clock, bounded polling, synchronous process/signal, bounded IPv4/Unix-stream socket, eventfd and pidfd facades currently implemented for Linux x86-64:

- `SYS_*` values select the x86-64 Linux ABI when `@target_arch() == "x86_64"`;
- AArch64 and RISC-V64 use the 64-bit asm-generic Linux numbering;
- on non-Linux targets and for an entry absent from an ABI table, the number is `-1`;
- syscall constants come from a pinned Linux UAPI **6.1.174** snapshot: x86-64 has 362 named entries in the header table; the generic 64-bit table has 299 entries. Maximum syscall number in both source tables is 450.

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
- `read_some(fd, out, offset, count)` and `write_some(fd, data, offset, count)` return `Result[count, -errno]`. Short transfer is successful; read count 0 means EOF. Bounds and the signed 32-bit Linux FD domain are checked before lowering. Zero-count operations still reach the kernel so a closed-but-numeric FD reports `EBADF`.
- `write_all` returns `WriteAllResult::Complete(bytes)` or `WriteAllResult::Failed(bytes_done, -errno)`, preserving partial progress.
- `close`, `seek` (`SeekOrigin::{Start, Current, End}`), and `truncate` preserve negative errno. `close` is never retried after `EINTR` because Linux may already have released the descriptor.
- `fstat_raw` requires at least 144 initialized writable bytes and returns the Linux x86-64 `struct stat` byte count. This is an ABI record, not a portable metadata type; existing typed `std.fs` decoders remain the higher-level route. `read_dir` returns a `getdents64` byte count, `0` at EOF, or negative errno; record parsing remains in the existing `std.fs` layer.

Descriptors intentionally remain borrowed raw `int` values. `open_bytes` returns a descriptor the caller must close explicitly; this layer does not claim linear/RAII FD ownership because Golda does not yet provide an opaque, exactly-once owned-FD abstraction. `std.os` wrappers are target-gated: Linux x86-64 is native-tested; Windows, bare-metal, Linux AArch64 and Linux RISC-V64 reject these file wrappers with E0902. Existing `std.fs` operations retain their own target contracts.

The host runtime retries `EINTR` for open/read/write/seek/truncate/stat/directory syscalls and does not retry `close`. The native suite covers a non-UTF-8 filename, short reads, EOF, empty transfers, invalid/closed FDs, invalid ranges, `ENOSPC` from `/dev/full`, write/truncate/seek/stat and directory reads. Existing `host_bulk_tests` also exercises nonblocking short writes and `EAGAIN`. EINTR is verified from the retry lowering, not by deterministic signal injection; AArch64/RISC-V64 file-runtime execution is not claimed.

## Stage 5: process identity, synchronous launch and signals

Implemented API (Linux x86-64 only):

- `current_pid() -> ProcessId` and `process_id_value(pid)` provide a nominal PID value. This is an identifier, **not** a live-process capability or an owned child handle.
- `run(path: &[u8], argv: &[u8], stdin_fd, stdout_fd, stderr_fd) -> Result[ProcessStatus, int]` reuses the existing checked synchronous launch/exec/wait helper. `argv` is the existing initialized NUL-separated byte format including `argv[0]`. `Err(-errno)` is a launch/wait/FD error; `Ok(Exited(code))` and `Ok(Signaled(signal))` are child outcomes, not errno. The helper reaps the exact child before returning and retains its existing FD cleanup policy.
- `send_signal(pid: ProcessId, signal: Signal) -> Result[int, int]` exposes a fixed whitelist of common Linux signals. The backend requires positive `pid <= INT_MAX`, checks signal range, returns kernel errno and deliberately does not retry `kill` after EINTR because delivery may already have occurred.
- `Signal` is a closed source-level enum; `ProcessStatus::Signaled(u7)` preserves child signal numbers beyond the enum whitelist. The catalog exports the standard Linux signal numbers and aliases, including RT signal bounds for this UAPI baseline.

This deliberately does **not** expose separate `fork`, `execve`, `waitpid`, raw wait-status integers, signal-handler installation, masks, alternate stacks, or process-group signaling. The synchronous runner keeps fork/exec/wait as one ownership boundary; unmanaged child PIDs, handler function pointers and caller-built kernel sigaction layouts do not have a safe lifecycle/type contract here. Existing `std.sched` multiprocess primitives remain a separate, Linux-x86-64-only scheduler implementation and are not a general process API.

Native O0–O3 tests cover current PID, harmless self-SIGCONT, invalid PID, normal exit, nonzero exit, signal termination, exec ENOENT versus child outcome, invalid stdio FD and child cleanup. Target checks require E0902 on Windows, bare-metal, Linux AArch64 and Linux RISC-V64. This is native Linux x86-64 evidence only; no other ABI's process runtime is claimed.

## Stage 6: time, waiting and I/O readiness

`std.os.clock_gettime(Clock)` supports only `Clock::Monotonic` and `Clock::Boottime`, returning `Result[Timespec, int]` with signed seconds and nanoseconds. It uses the existing checked Linux x86-64 clock helper, which writes into a zero-initialized private 16-byte buffer and publishes data only after a successful kernel call; the facade checks the exact extent and nanosecond domain before constructing `Timespec`. The kernel ABI layout is decoded as two little-endian signed 64-bit words, without pointer reinterpretation or an unchecked struct overlay. The runtime retries `EINTR` for this idempotent read-only clock query.

These clocks have unspecified epochs: they are for measuring elapsed monotonic time, not wall-clock timestamps. `Monotonic` excludes suspend; `Boottime` includes it. Realtime, process/thread CPU clocks, arbitrary clock IDs, setting the clock, and `nanosleep` remain unsupported. The API is Linux x86-64 only; other targets fail E0902.

`std.os.poll_one(fd, interest, timeout_ms) -> Result[PollResult, int]` polls one descriptor; `poll_many(fds, interests, revents, timeout_ms) -> Result[int, int]` polls up to 64 descriptors. The batch API takes equal-length `&[int]` and `&[PollInterest]` inputs and a separate `&mut [int]` result slice. It validates the three lengths, each FD's nonnegative signed-Linux-int range, the closed interest values and timeout, then marshals into a private initialized kernel buffer. The caller's `revents` slice is only updated after successful `ppoll`; the return value is the count of descriptors with nonzero `revents`.

`PollInterest` is closed (`Readable`, `Priority`, `Writable`, `ReadWrite`); timeout `-1` waits indefinitely, `0` probes, and positive values are milliseconds. `PollResult.ready` is `0` or `1`; `events`, and each batch `revents` entry, preserve raw 16-bit kernel event bits including error/hangup/invalid flags. A numeric but invalid FD is reported as `POLLNVAL` in the result, per Linux semantics; malformed local arguments return `Err(-EINVAL)` before publishing output. EINTR is propagated, not retried, so a finite timeout is never silently restarted. These wrappers do not expose caller memory as a kernel-layout `pollfd` array. `epoll` and scheduler-driven `std.sched.io_poll` remain separate APIs with separate contracts.

## Stage 7: network and IPC — bounded sockets

Implemented socket API (Linux x86-64 only):

- `socket_open(SocketKind::{Stream, Datagram}) -> Result[SocketFd, int]` creates only `AF_INET` sockets with `SOCK_CLOEXEC`; the kind is closed and callers cannot pass arbitrary domain/type/flag bitmasks.
- `socket_connect_ipv4(socket, Ipv4Endpoint { address, port })` accepts a big-endian numeric IPv4 address (`0x7f000001` is `127.0.0.1`) and a nonzero port. The host boundary marshals a private, zeroed `sockaddr_in`; no user-provided pointer or ABI overlay is accepted.
- `socket_bind_ipv4` uses the same private marshalling; port zero asks the kernel for an ephemeral port. `socket_listen` is stream/IPv4-only with backlog in `1..=4096`. `socket_accept` blocks until a peer arrives, retries EINTR, returns an IPv4 stream descriptor created with `SOCK_CLOEXEC`, and deliberately does not expose a peer sockaddr.
- `socket_pair()` creates a private `AF_UNIX/SOCK_STREAM|SOCK_CLOEXEC` pair and returns two `SocketFd`s tagged `SocketFamily::Unix`. The endpoints work with the same bounded send/receive APIs, but are still explicitly closed one by one; no filesystem pathname or caller-owned address buffer is involved.
- `socket_option` accepts only `ReuseAddress` (`SOL_SOCKET/SO_REUSEADDR`) and `NoDelay` (`IPPROTO_TCP/TCP_NODELAY`) on IPv4 sockets. `NoDelay` is restricted to IPv4 stream sockets; option values are booleans, not arbitrary kernel integers.
- `socket_send` and `socket_recv` take immutable/mutable byte slices plus checked offset/count ranges. They perform a single bounded transfer and return the actual byte count, so short I/O is successful and the caller decides whether to continue. Send uses `MSG_NOSIGNAL` to avoid process-wide SIGPIPE behavior; receive uses no caller-owned kernel-layout structures. A zero-byte stream receive is EOF; on a datagram socket, a zero-byte packet is not reported as EOF.
- `socket_close` delegates to the existing Linux close helper and preserves its negative-errno policy; descriptors are explicitly closed by callers.

Local malformed values return `Err(-EINVAL)`; syscall failures return `Err(-errno)`. Connect, bind, listen and accept are blocking operations; connect/bind/listen propagate kernel errors, while accept retries EINTR. These wrappers do not implement DNS, IPv6, Unix pathname sockets, datagram per-call destination/source addresses (connected UDP is supported), nonblocking mode, socket timeouts, ancillary data, peer-address queries or arbitrary `setsockopt`. `SocketFd` is a checked descriptor value, not an exactly-once linear owner, so it can be copied/forged and does not prevent double-close; do not mistake it for RAII ownership. `SocketPair` groups two explicit descriptors but does not make them linear. All socket operations are E0902-gated away from Linux x86-64. Native loopback TCP client/server and AF_UNIX socketpair integration coverage runs O0–O3, including options, transfer, EOF and close.

## Stage 8: synchronization and specialized IPC — eventfd/pidfd subsets

`eventfd_open(EventFdMode::{Counter, Semaphore}, initial: u32) -> Result[EventFd, int]` creates Linux `eventfd2` descriptors with `EFD_CLOEXEC`; callers cannot choose raw flags. `eventfd_read` returns a typed `u64` and preserves counter versus semaphore semantics. `eventfd_write` accepts a `u64`, rejects zero locally, and propagates kernel errors (including the reserved all-ones value). Read/write marshal exactly eight initialized bytes through the existing checked byte-I/O boundary; no user pointer or kernel record layout is exposed. `eventfd_close` is explicit, and `EventFd` is not a linear owner.

Operations are blocking: read waits when the counter is zero, and a write can wait when the counter would overflow. Nonblocking mode, poll/deadline integration and cancellation are not exposed by this API. The facade is Linux x86-64 only (other targets E0902); O0–O3 native tests cover counter accumulation, semaphore reads, zero-write validation and close.

`pidfd_open(ProcessId) -> Result[PidFd, int]` and `pidfd_send_signal(PidFd, Signal)` provide a small process-handle subset over Linux `pidfd_open`/`pidfd_send_signal`; the kernel descriptor refers to the process identity, and the signal remains from the existing closed enum. `pidfd_process_id` returns the nominal PID captured at open, and `pidfd_close` closes explicitly. This does not add wait/status decoding, `pidfd_getfd`, or a linear FD owner. Older kernels may return `ENOSYS`; the API is Linux x86-64 only, with native self-`SIGCONT` and invalid-argument tests at O0–O3.

| Candidate | Decision in this increment | Why / remaining requirement |
|---|---|---|
| `eventfd` | Typed counter/semaphore wrapper implemented above | Blocking only; no cancellation or nonblocking mode. |
| `pidfd` | Typed open/signal/close subset implemented above | No wait/status decoding or close-once ownership; existing synchronous runner remains separate. |
| `futex` | Not exposed | A generic futex wrapper needs a typed atomic-word capability and wait/wake lifecycle; a raw address/operation pair would violate the pointer boundary. |
| `inotify` | Deferred; no wrapper | Needs an owned watch/FD lifecycle plus a bounded, validated event-record parser and overflow semantics. |
| `memfd` | Deferred; no wrapper | Requires an owned-FD abstraction, size/seal policy and lifecycle semantics beyond returning a raw integer. |
| xattrs | Deferred; no wrapper | Needs typed byte names/values, explicit path-vs-FD and symlink semantics, and bounded size-query behavior. |
| BPF, `io_uring`, mount/namespaces, perf, ptrace, device `ioctl` | No generic wrappers; each requires dedicated design | Privilege/configuration conditions and subsystem-specific pointer/record contracts preclude a general safe syscall surface. |

## Stage 9: thematic UAPI constants — complete bounded scalar-constant set

**Stage 9 is complete for the explicitly bounded families below.** The catalog exports and tests the fixed-value scalar constants from Linux UAPI 6.1.174 for: capability IDs (`CAP_*`, including `CAP_LAST_CAP`); inotify event/mask/init flags (`IN_*`); memfd creation and huge-page encodings (`MFD_*`); the Linux-specific fcntl command numbers, all `AT_*` flags, seal bits, write-life hints and directory-notification bits (`F_*`, `AT_*`, `RWH_*`, `RWF_*`, `DN_*`); and seccomp modes, operations, filter flags, return actions/masks, notification/addfd flags and ioctl magic (`SECCOMP_*`). `EFD_*` and `PIDFD_NONBLOCK` are included in the surrounding catalog as earlier-stage constants.

The values are checked against the installed Linux UAPI 6.1.174 headers (`linux/capability.h`, `linux/inotify.h`, `linux/memfd.h`, `linux/fcntl.h`, `linux/seccomp.h`, plus `asm-generic/fcntl.h` and `asm-generic/hugetlb_encode.h`) and compile-time asserted across Linux x86-64, AArch64 and RISC-V64. The boundary intentionally excludes function-like macros such as `CAP_TO_INDEX`/`CAP_TO_MASK`, ioctl request encodings whose values depend on `_IOC` rules and kernel record layouts (including `INOTIFY_IOC_SETNEXTWD` and `SECCOMP_IOCTL_NOTIF_*`), and kernel structs/operations. These are constants only: they do not provide memfd, inotify, seccomp-filter or notification APIs. Stage 9 completion does not mean that every macro in Linux headers is exported; other UAPI families remain outside this bounded stage and the global Linux UAPI catalog is not exhaustive.

## Constant coverage boundary

Linux UAPI is much larger than syscall numbers. It includes versioned constants for filesystems, networking, devices, ioctls, BPF, perf, namespaces, architecture-specific registers and many kernel subsystems. Stage 9's completion is limited to the fixed-value families enumerated above; it does **not** claim to export every macro from every `/usr/include/linux/*.h` or every kernel header. The complete syscall-number name sets and existing core constant groups remain as documented, while wider UAPI coverage is still incomplete. Additional constant families should be added by subsystem with provenance, architecture checks and tests rather than copied into one unreviewable global namespace.

On x86-64, AArch64 and RISC-V64 the numeric ABI is selected at compile time, but target compilation is not a native execution test. Linux-specific operation wrappers must use checked target gates and actual target/runtime tests where available. Windows support will be a separate namespace and API design; Linux syscall numbers must never be treated as Windows system-call identifiers.

## Safe wrapper roadmap

Общие правила error/ownership/buffer contracts и Linux x86-64/AArch64/RISC-V64 syscall ABI зафиксированы в [Linux safe-wrapper rules](LINUX_SAFE_WRAPPER_RULES.md). Typed anonymous page-mapping API реализован на всех трёх Linux ABI: x86-64 native runtime tests, AArch64/RISC-V64 cross-target ELF tests O0–O3. Для последних native/emulated runtime execution пока не подтверждалась. `SYS_MADVISE` в каталоге — только номер UAPI: typed `madvise` wrapper сознательно не предоставляется.

Wrappers should provide typed, checked operations rather than forwarding arbitrary register values. Current ten-stage progress:

1. **Inventory:** completed in [the inventory](LINUX_HOST_API_INVENTORY.md); source wrappers and per-target aliases are recorded.
2. **Safe-wrapper rules:** documented in [Linux safe-wrapper rules](LINUX_SAFE_WRAPPER_RULES.md), including errno, ownership, memory, target gates and the three Linux ABIs.
3. **Memory/mappings:** implemented as typed `std.mem` anonymous page mappings with a linear owner and checked protection transitions; `madvise` remains intentionally unavailable.
4. **Files/descriptors:** checked byte-path/FD facade implemented in `std.os` on Linux x86-64; descriptors are explicit borrowed integers, not linear owners.
5. **Processes/signals:** synchronous checked launch/reaping, nominal PID, closed signal-send enum and documented limits implemented on Linux x86-64.
6. **Time/readiness:** monotonic/boottime clocks, `poll_one` and bounded (64-FD) `poll_many` implemented on Linux x86-64. Sleep/realtime clock work and scheduler/io-poll integration remain future work.
7. **Network/IPC — in progress:** this increment adds IPv4 stream/datagram client/server operations plus AF_UNIX stream `socket_pair`, all with private kernel address/descriptor buffers and bounded transfers. Ownership remains explicit close rather than a linear FD owner. DNS, IPv6, pathname sockets, per-call UDP addresses, nonblocking/timeouts and ancillary data remain unsupported.
8. **Synchronization/specialized interfaces:** typed blocking eventfd counter/semaphore and pidfd open/signal subsets are implemented on Linux x86-64. Futex, inotify, memfd, xattrs and other candidates still need per-operation contracts; BPF, io_uring, mount/namespaces, perf, ptrace and device ioctl require dedicated types, policy and kernel/configuration-specific tests.
9. **Thematic UAPI constants:** complete for the bounded fixed-value CAP/IN/MFD/Linux-fcntl/AT/RWH/RWF/DN/seccomp families listed above, with exhaustive name checks and compile-time value assertions on Linux x86-64, AArch64 and RISC-V64. Broader Linux UAPI macro coverage remains incomplete by design.
10. **Completeness matrix:** pending. Each UAPI syscall still needs an explicit wrapper/higher-level/conditional/unsupported status across x86-64, AArch64 and RISC-V64 plus evidence appropriate to the claim. Cross-compilation alone is not runtime coverage.

A subsystem is complete only when its public signatures, target matrix, error policy, memory/ownership contract, tests and documentation are in place. The syscall number table is a foundation, not completion of all callable Linux syscalls.
