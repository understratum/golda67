#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefKind { Int, Bool, Float }
use crate::ast::{ComptimeVal, Interval};
use crate::input_budgets::{BudgetError, InvocationBudget};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StdFn {
    SretBorrow, // Address of exact nominal aggregate backing storage, write-only capability.
    SretStore { field:usize }, // Typed physical word at a validated nominal field.
    SharedBorrow, // Address of a stable, initialized scalar local.
    SharedRead { kind: RefKind },
    // I/O & Formatting (std.io)
    Print,
    Println,
    Eprintln,
    PrintInt,
    PrintHex,
    PrintBool,

    // Math (std.math)
    Abs,
    Min,
    Max,
    Clamp,
    Pow,
    Isqrt,
    Gcd,
    Lcm,
    DivOr,
    ModOr,
    DivCeil,
    ModPow,
    Fib,
    Factorial,
    Binom,
    IsPrime,
    SinFixed, // Fixed-point sin * 1_000_000 (deterministic across all CPUs!)
    CosFixed, // Fixed-point cos * 1_000_000
    Lerp,
    WrappingAdd,
    WrappingMul,
    SaturatingAdd,
    SaturatingSub,

    // Bit Manipulation & Hardware Intrinsics (std.bits)
    Popcnt,
    Clz,
    Ctz,
    Bswap,
    Rotl,
    Rotr,
    BitGet,
    BitSet,
    BitClear,
    BitToggle,
    ReverseBits,
    Parity,
    IsPowerOfTwo,
    NextPow2,
    PackU32,
    UnpackLo,
    UnpackHi,

    // Memory, Safe Linear Buffers & Slice/Array Algorithms (std.mem / std.array)
    Len,
    GetOr,
    ArraySum,
    ArrayMin,
    ArrayMax,
    DotProduct,
    ArrayContains,
    ArrayCount,
    ArraySort,
    BinarySearch,
    ArrayReverse,
    EmptyBuf, // Linear zero-capacity owner, no allocation; Linux/Windows x86-64
    TryResizeBuf, // consumes old; returns new or unchanged old; status[0]=0/-errno
    AllocBuf,   // Returns linear OwnedBuf
    BufWrite,   // Bounds-safe write to OwnedBuf
    BufRead,    // Bounds-safe read from OwnedBuf
    BufLen,     // Length of OwnedBuf
    FreeBuf,    // Consumes linear OwnedBuf
    MapPages,   // Linux x86-64/AArch64/RISC-V64 anonymous mapping; linear MappedPages, status out
    ProtectPages, // consumes/returns owner across a checked protection transition
    UnmapPages, // consumes/returns owner; empty on success, original on failure
    DropEmptyMappedPages, // consumes only an empty MappedPages lane during inactive ADT variant cleanup
    MappedLen,
    MappedRead,
    MappedWrite,
    AdvisePages, // typed non-destructive Linux x86-64 madvise on live page owner
    Msync, // flush a mapped range: MS_SYNC/MS_ASYNC/MS_INVALIDATE closed subset, page-aligned range
    Mincore, // residency query of a mapped range into a bounded output byte vector
    Mlock, // lock a mapped range into RAM; EPERM/ENOMEM surface as-is
    Munlock, // unlock a mapped range; EPERM/ENOMEM surface as-is
    Mlock2, // mlock2 a mapped range (owner, offset, len, onfault bool); range validation precedes the syscall
    // Scoped futex operations (source-spelled under `std.os` since futex
    // v3: futex_create/drop/load/store/cas/wait/wake); still fail-closed
    // in preflight — the mandatory SIR verifier is the safety gate.
    ScopedWordCreate, ScopedWordDrop, ScopedWordLoad, ScopedWordStore, ScopedWordCas, ScopedWordWait, ScopedWordWake,
    // Structured call; worker indexes the program string table and names
    // a function, never a source-level address (source-spelled as
    // `std.os.futex_run`/`futex_execute` since futex v3, with the worker
    // name bound at the call site).
    ScopedRun { worker: usize },
    // Experimental complete-scope composition; returns u32 or negative errno.
    ScopedExecute { worker: usize },

    // Strings (std.str)
    StrLen,
    StrEq,
    StrStartsWith,
    StrEndsWith,
    StrContains,
    StrFind,
    StrByteAt,
    StrParseInt,
    StrCountByte,
    StrIsAscii,

    // Crypto & Hashing (std.crypto)
    Fnv1a64,
    Wyhash64,
    Splitmix64,
    SiphashRound,
    Crc32Int,
    Crc32c,
    ChaChaQuarter,
    ConstantTimeEq,
    XorCipher64,

    // Deterministic Randomness (std.rand)
    RandNext,
    RandRange,

    // Encoding & Structured Data (std.encoding / std.json)
    HexNibble,
    Base64EncodedLen,
    PrintJsonKvInt,
    PrintJsonKvStr,

    // System, Filesystem, High-Res Timers & Benchmarking (std.sys / std.fs / std.time)
    ClockNs,
    Rdtsc,
    BlackBox,   // Prevents constant-folding in benchmarks while preserving runtime value!
    Exit,
    WriteFile,
    // R1 Linux-only checked host boundary. Explicit -errno/status, no raw pointers.
    HostEnvCount, // immutable inherited process snapshot; count or Windows init error
    HostEnvAt, // raw entry, immutable process-lifetime str (Windows strict UTF-8)
    HostArgCount,
    HostArgAt,
    HostOpen,
    HostReadByte,
    HostWriteByte,
    HostClose,
    HostRun, // (path, packed NUL-terminated argv bytes, stdin/out/err fd) -> raw wait status/-errno
    HostSignal, // checked Linux kill(pid, signal), no EINTR retry
    HostPollOne, // checked Linux ppoll for one fd; packs revents, propagates EINTR
    HostPollMany, // checked bounded Linux ppoll over initialized pollfd bytes
    HostSocketOpen, // Linux AF_INET socket with CLOEXEC
    HostSocketOpen6, // Linux AF_INET6 socket with CLOEXEC
    HostSocketError, // checked SO_ERROR query
    HostSocketDisconnect, // AF_UNSPEC datagram disconnect
    HostSocketConnect, // checked IPv4 sockaddr construction and connect
    HostSocketBind, // checked IPv4 sockaddr construction and bind
    HostSocketConnect6, // checked IPv6 sockaddr construction and connect
    HostSocketMulticast, // closed IPv4/IPv6 membership action
    HostSocketBind6, // checked IPv6 sockaddr construction and bind
    HostSocketListen, // bounded stream listen backlog
    HostSocketShutdown, // checked half-close direction
    HostSocketNonblocking, // checked fcntl status-flag update
    HostSocketLocal, // getsockname into checked private record
    HostSocketPeer, // getpeername into checked private record
    HostSocketAccept, // accept4 with CLOEXEC and no caller address pointer
    HostSocketPair, // private AF_UNIX SOCK_STREAM|CLOEXEC socketpair
    HostSocketOption, // closed SOL_SOCKET/TCP option helper
    HostSocketTimeout, // checked SO_RCVTIMEO/SO_SNDTIMEO
    HostSocketMulticastInterface, // typed outgoing interface
    HostSocketIpOption, // checked IP/IPv6 hop and loop controls
    HostSocketSend, // bounded sendto(MSG_NOSIGNAL)
    HostSocketSendTo, // addressed datagram with checked private sockaddr
    HostSocketRecvFrom, // addressed datagram with private source sockaddr
    HostSocketRecv, // bounded recvfrom with no address pointer escape
    HostSocketSendMsg, // (fd, first, second, closed MSG bits) -> bytes sent / -errno; private msghdr, no cmsg, no address; EINTR retried (zero progress)
    HostSocketRecvMsg, // (fd, &mut first, &mut second, closed MSG bits) -> bytes received / -errno; private msghdr, no cmsg; EINTR retried (zero progress)
    HostSocketSendMmsg, // (fd, first, second, closed MSG bits) -> messages sent (0..=2) / -errno; two messages with one iovec each, private mmsghdr pair
    HostSocketRecvMmsg, // (fd, &mut first, &mut second, &mut [u8;>=12] record[flags|len0|len1]) -> messages received (0..=2) / -errno
    HostXattrGet,
    HostXattrSet,
    HostXattrList,
    HostXattrRemove,
    HostXattrPathGet, // (path str, name str, &mut [u8]) -> bytes copied / -errno via getxattr; queries retry EINTR
    HostXattrPathSet, // (path str, name str, &[u8], closed flags 0..=2) -> 0 / -errno via setxattr; mutations never retry
    HostXattrPathList, // (path str, &mut [u8]) -> bytes copied / -errno via listxattr; queries retry EINTR
    HostXattrPathRemove, // (path str, name str) -> 0 / -errno via removexattr; mutations never retry
    HostXattrLpathGet, // lgetxattr twin of HostXattrPathGet (link itself, never follows)
    HostXattrLpathSet, // lsetxattr twin of HostXattrPathSet
    HostXattrLpathList, // llistxattr twin of HostXattrPathList
    HostXattrLpathRemove, // lremovexattr twin of HostXattrPathRemove
    HostInotifyOpen, // nonblocking CLOEXEC notification descriptor
    HostInotifyAdd, // bounded path and restricted event mask
    HostInotifyRemove, // validated watch descriptor
    HostTimerfdCreate, // timerfd_create with fixed CLOEXEC and closed clock
    HostTimerfdSettime, // checked relative/absolute nanosecond itimerspec
    HostTimerfdGettime, // split itimerspec into typed nanosecond fields
    HostEpollOpen, // epoll_create1 with fixed CLOEXEC
    HostEpollCtl, // typed ADD/DEL/MOD with private epoll_event record
    HostEpollWait, // bounded epoll_wait into a checked byte slice
    HostEpollPwait, // epoll_pwait with a private signal-set copy
    HostMemfdCreate, // bounded name, fixed CLOEXEC and ALLOW_SEALING
    HostMemfdGetSeals, // validated FD, fixed F_GET_SEALS
    HostReadv2, // exactly two bounded writable slices
    HostWritev2, // exactly two bounded readable slices
    HostPread, // bounded positioned read
    HostPwrite, // bounded positioned write
    HostPreadv, // vectored positioned read over two bounded writable slices, fd position unchanged
    HostPwritev, // vectored positioned write over two bounded readable slices, fd position unchanged
    HostPreadv2, // vectored positioned read + conservative RWF subset (closed bits), fd position unchanged
    HostPwritev2, // vectored positioned write + conservative RWF subset (closed bits), fd position unchanged
    HostSplice, // fd/pipe transfer with explicit input offset; output position advances, input never does
    HostVmsplice, // user buffer into a pipe over a single bounded readable slice; closed SPLICE_F subset
    HostTee, // pipe-to-pipe copy without consuming the source; closed SPLICE_F subset
    HostSetpgid, // setpgid(pid, pgid): both words closed to [0, INT_MAX]; EPERM/ESRCH surface as-is
    HostSetsid, // setsid(): create a new session; returns the new session id or -errno
    HostSetpriority, // (which 0..=2, who, nice -20..19): raw nice set; permission errors surface
    HostSetrlimit, // (resource 0..15, cur, max): setrlimit for self; kernel validates cur<=max
    HostReadahead, // (fd, offset>=0, count>=0): triggers read-ahead; no buffer, file position untouched
    HostOpenat2, // (dirfd, path, open flags, perm, resolve): open_how record with closed flag subsets
    HostPidfdGetfd, // (pidfd, target_fd): duplicate a descriptor from another process; EPERM surfaces
    HostUtime, // (path, atime_sec, mtime_sec): seconds-precision timestamps via a private utimbuf
    HostUtimes, // (path, a_sec, a_usec, m_sec, m_usec): microsecond timestamps via private timeval[2]
    HostFutimesat, // (dirfd, path, a_sec, a_usec, m_sec, m_usec): dirfd-relative microsecond set
    HostUtimensat, // (dirfd|AT bits packed, path, a_sec, a_nsec, m_sec, m_nsec): nanosecond set, closed AT subset
    HostRunAt, // (dirfd, path, arguments, packed stdio fds): fork/execveat child spawn; AT_EMPTY_PATH for an empty path
    // Mapped-slot futex primitives (std.mem): the caller's linear page owner
    // pins the u32 slot; scoped std.os futex_* remains the only cross-task
    // word protocol with provenance gates.
    FutexWaitv, // single-entry futex_waitv (NR 449): relative monotonic timeout (-1 = infinite), private FUTEX_32 waiter
    FutexWake, // FUTEX_WAKE_PRIVATE on a mapped u32 slot: wakes up to count waiters, returns the woken count
    HostFdDup3, // explicit destination, CLOEXEC
    HostFdPipe, // pipe2 CLOEXEC, optional nonblocking
    HostFdDup, // F_DUPFD_CLOEXEC with minimum 0
    HostFdSync, // fsync
    HostFdDataSync, // fdatasync
    HostMemfdAddSeal, // validated FD and one closed seal bit
    HostEventfdOpen, // Linux eventfd2 with fixed CLOEXEC and closed mode
    HostPidfdOpen, // checked Linux pidfd_open for a positive PID
    HostPidfdSendSignal, // checked pidfd_send_signal with null siginfo and no EINTR retry
    HostMkdir,
    HostRemove, // kind 0: unlink file/symlink, 1: remove empty directory
    HostRename,
    HostOpenDir,
    HostCreateNew, // exclusive 0600 file create, no final symlink follow
    HostRenameNew, // atomic renameat2(RENAME_NOREPLACE), no clobber/fallback
    HostClockRead, // (clock id 0/1/7, initialized u8 storage) -> 16/-errno
    HostSeek, // (fd, signed offset, whence 0..2) -> absolute offset/-errno
    HostTruncate, // (fd, nonnegative length) -> 0/-errno; position unchanged
    HostFstat, // (fd, &mut [u8]) -> 144-byte Linux x86-64 stat / -errno
    HostLstat, // (path, &mut [u8]) -> 144-byte Linux x86-64 stat / -errno; no final symlink follow
    HostReadDir, // (fd, &mut [u8]) -> getdents64 bytes / EOF 0 / -errno
    HostChmod, // (path, permission bits 0..0777) -> 0/-errno
    HostReadlink, // (dirfd, path, &mut [u8]) -> bytes placed / -errno via readlinkat; retries EINTR
    HostSymlink, // (target, linkpath, newdirfd) -> 0/-errno via symlinkat; no EINTR retry
    HostLinkat, // (oldpath, newpath, olddirfd, newdirfd, AT_SYMLINK_FOLLOW?) -> 0/-errno; no EINTR retry
    HostGetcwd, // (&mut [u8]) -> bytes incl NUL / -errno via getcwd; retries EINTR
    HostUname, // (&mut [u8]) -> 0/-errno into a 390-byte utsname; retries EINTR
    HostGetrandom, // (flag bits, &mut [u8]) -> bytes placed / -errno via getrandom; EINTR surfaced, never restarted
    HostGetcpu, // (&mut [u8]) -> 0 / -errno via getcpu into 8 bytes; EINTR retried (pure query)
    HostSysinfo, // (&mut [u8]) -> 0 / -errno via sysinfo into 112 bytes; EINTR retried (pure query)
    HostTimes, // (&mut [u8]) -> clock_t ticks / -errno via times into 32 bytes; EINTR retried (pure query)
    HostGetpriority, // (which 0..=2, who 0..=INT_MAX) -> raw 20-nice in [1,40] / -errno; EINTR retried
    HostIoprioGet, // (which 1..=3, who 0..=INT_MAX) -> packed ioprio / -errno; EINTR retried
    HostSchedGetscheduler, // (pid 0..=INT_MAX) -> policy | SCHED_RESET_ON_FORK / -errno; EINTR retried
    HostSchedGetparam, // (pid, &mut [u8]) -> 0 / -errno via sched_getparam (4-byte record); EINTR retried
    HostSchedGetPriorityMin, // (policy in {0,1,2,3,5,6}) -> static priority min / -errno; EINTR retried
    HostSchedGetPriorityMax, // (policy in {0,1,2,3,5,6}) -> static priority max / -errno; EINTR retried
    HostSchedRrGetInterval, // (pid, &mut [u8]) -> 0 / -errno via sched_rr_get_interval (16-byte record); EINTR retried
    HostSchedGetattr, // (pid, &mut [u8]) -> 0 / -errno via sched_getattr (56-byte record, flags=0); EINTR retried
    HostCapget, // (pid, &mut [u8]) -> 0 / -errno via capget v3 (32-byte staged record); EINTR retried
    HostFallocate, // (fd, closed mode bits, offset, length) ->0 / -errno; local bounds and closed-mode checks before the syscall
    HostFadvise64, // (fd, offset, length, closed advice) ->0 / -errno; no buffer access, kernel may EINVAL unsupported advice/filesystem
    HostSyncFileRange, // (fd, offset, nbytes, closed flag bits) ->0 / -errno; writeback control, EINTR surfaced, never restarted
    HostSyncfs, // (fd) ->0 / -errno; flushes the whole filesystem of a borrowed descriptor, may block, EINTR surfaced
    HostFlock, // (fd, closed lock bits incl. LOCK_NB) ->0 / -errno; blocking lock waits return EINTR without restart
    HostSendfile, // (fd_out, fd_in, offset, count) -> bytes copied / -errno; explicit offset on private storage, short counts are Ok(n)
    HostCopyFileRange, // (fd_in, offset_in, fd_out, offset_out, count) -> bytes copied / -errno; private offset words, short counts are Ok(n)
    HostClockRes, // (clock id, &mut [u8]) ->16 / -errno; private timespec staging, EINTR retried, output published only on success
    HostClockSleep, // (clock id, relative nanoseconds) ->0 / -errno; EINTR returned without retry and without remaining-time output
    HostNanosleep, // (relative nanoseconds) ->0 / -errno via nanosleep; EINTR surfaced without retry, no remaining-time output
    HostMembarrier, // (closed cmd 0..=10) ->0 or QUERY mask / -errno via membarrier with flags=0; out-of-interval results normalized to -EIO
    HostEpollPwait2, // (epfd, &mut [u8], timeout_ns, &[u8] mask) -> ready count / -errno; ENOSYS (-38) surfaces on kernels before 5.11
    HostIdentity, // (closed kind0..6) -> uid/euid/gid/egid/ppid/tid/pgrp, infallible query
    HostSessionQuery, // (kind0 getpgid /1 getsid, pid) -> pgid/sid or -errno; kernel EINVAL/ESRCH
    HostResIds, // (kind0 getresuid /1 getresgid, &mut [u8;12]) -> real/effective/saved or -errno
    HostGroups, // (gid slots, &mut [u8]) -> group count placed / -errno; slot count vs capacity checked
    HostGroupsCount, // () -> supplementary group count / -errno; getgroups(0, NULL)
    HostRlimit, // (resource0..15, &mut [u8;16]) -> prlimit64 read; new-limit pointer hard-wired NULL
    HostRusage, // (who0, &mut [u8;112]) -> getrusage SELF record / -errno; RUSAGE_SELF only
    HostStatx, // stage-14 path/metadata helper
    HostFstatat, // stage-14 path/metadata helper
    HostAccess, // stage-14 path/metadata helper
    HostFaccessat, // stage-14 path/metadata helper
    HostFaccessat2, // stage-14 path/metadata helper
    HostStatfs, // stage-14 path/metadata helper
    HostFstatfs, // stage-14 path/metadata helper
    HostFchmod, // stage-14 path/metadata helper
    HostFchmodat, // stage-14 path/metadata helper
    HostFchown, // stage-14 path/metadata helper
    HostFchownat, // stage-14 path/metadata helper
    HostLchown, // stage-14 path/metadata helper
    HostMkdirat, // stage-14 path/metadata helper
    HostTruncatePath, // stage-14 path/metadata helper
    HostSigProcmask, // (how0..2, mask bits, &mut [u8;8]) ->0 / -errno; old mask from private staging, no EINTR path
    HostSigpending, // (&mut [u8;8]) ->0 / -errno; pending set from private staging, no EINTR path
    HostSigsuspend, // (mask bits) ->0 / -errno; kernel EINTR is the completion (Ok(0)), never restarted
    HostSigtimedwait, // (mask bits, sec, nsec) -> signal number / -EAGAIN(timeout) / -errno; EINTR not restarted
    HostSigqueue, // (pid, signal, value) ->0 / -errno; private SI_QUEUE siginfo staged by the helper, never retried
    HostTgSigqueue, // (tgid, tid, signal, value) ->0 / -errno; private SI_QUEUE siginfo staged by the helper, never retried
    HostSignalfd, // (mask bits, closed flags0x800|0x8000) -> fd / -errno; SFD_CLOEXEC always, SFD_NONBLOCK optional
    HostTgkill, // (tgid, tid, signal) ->0 / -errno; 1..INT_MAX domains, kernel ESRCH/EPERM, never retried
    HostPselect, // (&mut [u8;416], nfds<=1024) -> ready count / -errno; fd_sets+timeout+mask staged, EINTR not restarted
    HostWaitid, // (idtype0..2, id, options, &mut [u8;128]) ->0 / -errno; siginfo staged, EINTR not restarted
    HostSchedYield, // () ->0 / -errno; voluntary reschedule, infallible kernel contract
    HostSchedSetparam, // (pid, priority0..99) ->0 / -errno; kernel per-policy EINVAL/EPERM, never retried
    HostSchedSetscheduler, // (pid, closed policy0..6, priority) ->0 / -errno; kernel EPERM/EINVAL, never retried
    HostSchedSetaffinity, // (pid,64-bit mask) ->0 / -errno; cpusetsize hard-wired8, kernel EPERM/ESRCH/EINVAL, never retried
    HostSchedSetattr, // (pid, &mut [u8;56]) ->0 / -errno; versioned sched_attr request staged, kernel EPERM/EINVAL, never retried
    HostRead,  // (fd, &mut [u8], offset, count) -> bytes/EOF(0)/-errno
    HostWrite, // (fd, &[u8], offset, count) -> bytes/-errno (may be short)
    LinuxOsFileGuard, // internal no-op marker: public std.os file facade is Linux x86-64 only
    Fence,

    // Testing & Assertions (std.test)
    Assert,
    AssertEq,
    AssertNe,

    // v0.3 Next-Gen Numerical, SIMD Data Structures & Serialization (Items #17, #18, #19)
    Fma,             // Fused multiply-add `fma(a, b, c) -> float` (`vfmadd213sd` / IEEE exact)
    Fsqrt,           // Hardware `sqrtsd` (`fsqrt(x) -> float`)
    RsqrtFast,       // Full binary64-domain RN(1 / RN(sqrt(x))) (`rsqrt_fast(x) -> float`)
    FloatToBits,     // Zero-cost bitcast `float -> int` (`movq rax, xmm0`)
    BitsToFloat,     // Zero-cost bitcast `int -> float` (`movq xmm0, rax`)
    IntToFloat,      // `cvtsi2sd` (`int -> float`)
    FloatToInt,      // `cvttsd2si` (`float -> int`)
    SwissMatchMask,  // 8-byte SWAR/SIMD SwissTable control-byte match bitmask (`0..255`)
    EytzingerSearch, // Branchless `cmov` + prefetch Eytzinger binary search
    Utf8IsValid,     // Fast SIMD/SWAR UTF-8 validation (`str -> bool`)
    StrParseFloat,   // Eisel-Lemire decimal `str -> float` parser

    // v0.4 Zero-Copy Slices `&[T]` / `&mut [T]` & Heap-Backed Typed Slice Operations
    SliceFromArray, // `(&arr, len)` -> `(ptr in rax, len in rdx)`
    SliceFromBuf,   // `(buf, elem_count)` -> borrows `OwnedBuf` as `(ptr, len)` without consuming `buf`
    SliceLen,       // `(slice)` -> `len` in `rax`
    SliceGet {
        elem_size: u8,
        signed: bool,
        bits: u8,
        is_f32: bool,
    },
    SliceSet {
        elem_size: u8,
        is_f32: bool,
    },
    SliceSum {
        elem_size: u8,
        signed: bool,
        bits: u8,
    },

    // v0.5 Hardware IEEE-754 Float, Atomics, OS/FS, Zero-Copy String & Buffer Primitives
    Fabs,
    Ffloor,
    Fceil,
    Ftrunc,
    Fround,
    Fmin,
    Fmax,
    Copysign,
    SpinLoopHint,
    AtomicLoad,
    AtomicStore,
    AtomicFetchAdd,
    AtomicCas,
    GetPid,
    FileExists,
    FileSize,
    BufCopy,
    BufFill,
    BytesAsStr, // readonly borrowed byte-string view; u8 encoding only, no UTF-8 decoding
    StrSlice,
    StrTrim,
    StrEqIgnoreCase,
    StrHash64,

    // v0.9 Zero-Copy Fat-Pointer Aggregate Scalarization (`(ptr, len)` <-> 2 scalar qwords) & Subslice
    FatPtrRawPtr,
    FatPtrRawLen,
    FatPtrMake,
    SliceSubslice {
        elem_size: u8,
    },

    // v1.0 Hardware 128-bit High-Half Multiply (`imul rdx` / `mul rdx` / `SMULH` / `MULH`)
    MulHi64,
    UMulHi64,

    // v0.6 Zero-Unsafe Hardware MMIO Capabilities & Phase-Typed Linear DMA (`sfence` / `lfence`)
    DeviceClaim,
    DeviceRelease,
    MmioRead,
    MmioWrite,
    DmaAlloc,
    DmaRead,
    DmaWrite,
    DmaSubmit,
    DmaComplete,
    DmaFree,

    // Interrupt-controller capabilities (`std.irq` / prelude)
    IrqClaim,
    IrqRelease,
    IrqEnable,
    IrqDisable,
    IrqAck,
    IrqPending,

    // Phase-2 deterministic cooperative scheduler (`std.async`)
    // Single-threaded poll/yield/select over a set of linear `Future[T]`
    // handles stored in a demand-paged BSS task table. No real concurrency.
    SchedSpawn,     // spawn(ready_after, value) -> Future[int]
    SchedPoll,      // poll(&Future[int]) -> int  (0 pending, 1 ready)
    SchedValue,     // value(&Future[int]) -> int  (resolved value, 0 if not ready)
    SchedYield,     // yield() -> int  (1 if a scheduler run is active)
    SchedSelect2,   // select2(&a, &b) -> int  (0/1 ready index, -1 none)
    SchedSelect3,   // select3(&a, &b, &c) -> int  (0/1/2 ready index, -1 none)
    SchedRun,       // run() -> int  (number of tasks driven to completion)
    SchedFree,      // free(Future[int]) -> ()  (drop a linear future handle)
    SchedCancel,    // cancel(Future[int]/scheduled) -> Future[int]/cancelled  (Phase-3 cancellation)

    // Phase-4 real async I/O (`std.async` / `std.io`)
    // Futures bound to explicit OS resources. `io_future` binds a future to a
    // file descriptor (socket/file), resolved by `poll(2)`; `irq_future` binds
    // a future to an IRQ controller, resolved when its pending register is set.
    // `io_poll` drives all bound futures to readiness via the OS.
    IoFuture,       // io_future(fd: int) -> Future[int]/scheduled  (ready_after=-1)
    IrqFuture,      // irq_future(cap: IrqCap) -> Future[int]/scheduled  (ready_after=-2)
    SchedIoPoll,    // io_poll(timeout: int) -> int  (tasks driven to readiness)

    // Phase-6 deterministic multi-core (`std.sched` parallel primitives).
    // Process-based workers (fork) + a shared anonymous mapping for partial
    // results + exact-PID waits for compiler-emitted parallel joins.
    // Index-partitioned chunks + fixed-order combine => identical results
    // regardless of worker count or kernel scheduling. Public `wait` remains
    // any-child permanent compatibility, not the parallel join mechanism.
    // See src/par_threads_x86.rs.
    SchedMmap,      // mmap(len: int) -> int  (shared anonymous mapping ptr | -1)
    SchedFork,      // fork() -> int  (pid in parent, 0 in child)
    SchedWait,      // permanent compatibility: wait() -> reaped child pid | -1
    SchedLoad,      // load(ptr: int) -> int  (raw qword load from shared memory)
    SchedStore,     // store(ptr: int, val: int) -> ()  (raw qword store)
    SchedWorkers,   // workers() -> int  (online CPU count via sched_getaffinity, >= 1)

    // Phase-3 phase-typed channels (`std.chan`)
    // Linear `Chan[T]` handles with an Open/Closed phase, backed by a BSS
    // single-slot rendezvous table. `chan_close` transitions Open -> Closed;
    // a closed channel may only be freed.
    ChanCreate,     // create() -> Chan[int]/open
    ChanSend,       // send(&mut Chan[int]/open, value) -> int  (1 buffered, 0 full)
    ChanReceive,    // receive(&mut Chan[int]/open) -> int  (value, 0 if empty)
    ChanClose,      // close(Chan[int]/open) -> Chan[int]/closed
    ChanFree,       // free(Chan[int]/{open,closed}) -> ()
}

impl StdFn {
    pub fn requires_linux_host(self)->bool {
        matches!(self,Self::ScopedExecute {..}|Self::ScopedRun {..}|Self::ScopedWordCreate|Self::ScopedWordDrop|Self::ScopedWordLoad|Self::ScopedWordStore|Self::ScopedWordCas|Self::ScopedWordWait|Self::ScopedWordWake|Self::MapPages|Self::ProtectPages|Self::UnmapPages|Self::DropEmptyMappedPages|Self::MappedLen|Self::MappedRead|Self::MappedWrite|Self::AdvisePages|Self::Msync|Self::Mincore|Self::Mlock|Self::Munlock|Self::LinuxOsFileGuard|Self::HostReadlink|Self::HostSymlink|Self::HostLinkat|Self::HostGetcwd|Self::HostUname|Self::HostGetrandom|Self::HostGetcpu|Self::HostSysinfo|Self::HostTimes|Self::HostGetpriority|Self::HostIoprioGet|Self::HostSchedGetscheduler|Self::HostSchedGetparam|Self::HostSchedGetPriorityMin|Self::HostSchedGetPriorityMax|Self::HostSchedRrGetInterval|Self::HostSchedGetattr|Self::HostCapget|Self::HostFallocate|Self::HostFadvise64|Self::HostSyncFileRange|Self::HostSyncfs|Self::HostFlock|Self::HostSendfile|Self::HostCopyFileRange|Self::HostClockRes|Self::HostClockSleep|Self::HostEpollPwait2|Self::HostIdentity|Self::HostSessionQuery|Self::HostResIds|Self::HostGroups|Self::HostGroupsCount|Self::HostRlimit|Self::HostRusage|Self::HostSignal|Self::HostPollOne|Self::HostPollMany|Self::HostSocketOpen|Self::HostSocketOpen6|Self::HostSocketError|Self::HostSocketDisconnect|Self::HostSocketConnect|Self::HostSocketBind|Self::HostSocketConnect6|Self::HostSocketMulticast|Self::HostSocketBind6|Self::HostSocketListen|Self::HostSocketShutdown|Self::HostSocketNonblocking|Self::HostSocketLocal|Self::HostSocketPeer|Self::HostSocketAccept|Self::HostSocketPair|Self::HostSocketOption|Self::HostSocketTimeout|Self::HostSocketMulticastInterface|Self::HostSocketIpOption|Self::HostSocketSend|Self::HostSocketSendTo|Self::HostSocketRecvFrom|Self::HostSocketRecv|Self::HostXattrGet|Self::HostXattrSet|Self::HostXattrList|Self::HostXattrRemove|Self::HostInotifyOpen|Self::HostInotifyAdd|Self::HostInotifyRemove|Self::HostMemfdCreate|Self::HostTimerfdCreate|Self::HostTimerfdSettime|Self::HostTimerfdGettime|Self::HostEpollOpen|Self::HostEpollCtl|Self::HostEpollWait|Self::HostEpollPwait|Self::HostReadv2|Self::HostWritev2|Self::HostPread|Self::HostPwrite|Self::HostPreadv|Self::HostPwritev|Self::HostPreadv2|Self::HostPwritev2|Self::HostSplice|Self::HostVmsplice|Self::HostTee|Self::HostFdDup3|Self::HostFdPipe|Self::HostFdDup|Self::HostFdSync|Self::HostFdDataSync|Self::HostMemfdGetSeals|Self::HostMemfdAddSeal|Self::HostEventfdOpen|Self::HostPidfdOpen|Self::HostPidfdSendSignal|Self::HostClockRead|Self::HostReadByte|Self::HostWriteByte|Self::HostRun|Self::HostChmod|Self::HostRename|Self::Mlock2|Self::HostNanosleep|Self::HostMembarrier|Self::HostSocketSendMsg|Self::HostSocketRecvMsg|Self::HostSocketSendMmsg|Self::HostSocketRecvMmsg|Self::HostXattrPathGet|Self::HostXattrPathSet|Self::HostXattrPathList|Self::HostXattrPathRemove|Self::HostXattrLpathGet|Self::HostXattrLpathSet|Self::HostXattrLpathList|Self::HostXattrLpathRemove|Self::HostStatx|Self::HostFstatat|Self::HostAccess|Self::HostFaccessat|Self::HostFaccessat2|Self::HostStatfs|Self::HostFstatfs|Self::HostFchmod|Self::HostFchmodat|Self::HostFchown|Self::HostFchownat|Self::HostLchown|Self::HostMkdirat|Self::HostTruncatePath|Self::HostSetpgid|Self::HostSetsid|Self::HostSetpriority|Self::HostSetrlimit|Self::HostReadahead|Self::HostOpenat2|Self::HostPidfdGetfd|Self::HostUtime|Self::HostUtimes|Self::HostFutimesat|Self::HostUtimensat|Self::HostRunAt|Self::FutexWaitv|Self::FutexWake|Self::HostSigProcmask|Self::HostSigpending|Self::HostSigsuspend|Self::HostSigtimedwait|Self::HostSigqueue|Self::HostTgSigqueue|Self::HostSignalfd|Self::HostTgkill|Self::HostPselect|Self::HostWaitid|Self::HostSchedYield|Self::HostSchedSetparam|Self::HostSchedSetscheduler|Self::HostSchedSetaffinity|Self::HostSchedSetattr)    }


    /// Intrinsics whose only implemented host encoding is Linux. `HostRun` has a
    /// separate Win64 B0 encoding, so it is excluded from this stricter gate.
    pub fn linux_only_host(self)->bool {
        self.requires_linux_host() && !matches!(self,Self::HostRun)
    }

    pub fn resolve(module: Option<&str>, name: &str) -> Option<StdFn> {
        match (module, name) {
            // Top-level prelude + std.io
            (None | Some("io"), "print") => Some(StdFn::Print),
            (None | Some("io"), "println") => Some(StdFn::Println),
            (None | Some("io"), "eprintln") => Some(StdFn::Eprintln),
            (None | Some("io"), "print_int") => Some(StdFn::PrintInt),
            (None | Some("io"), "print_hex") => Some(StdFn::PrintHex),
            (None | Some("io"), "print_bool") => Some(StdFn::PrintBool),

            // Math
            (None | Some("math"), "abs") => Some(StdFn::Abs),
            (None | Some("math"), "min") => Some(StdFn::Min),
            (None | Some("math"), "max") => Some(StdFn::Max),
            (None | Some("math"), "clamp") => Some(StdFn::Clamp),
            (None | Some("math"), "pow") => Some(StdFn::Pow),
            (None | Some("math"), "isqrt") | (Some("math"), "sqrt") => Some(StdFn::Isqrt),
            (None | Some("math"), "gcd") => Some(StdFn::Gcd),
            (None | Some("math"), "lcm") => Some(StdFn::Lcm),
            (None | Some("math"), "div_or") => Some(StdFn::DivOr),
            (None | Some("math"), "mod_or") => Some(StdFn::ModOr),
            (None | Some("math"), "div_ceil") => Some(StdFn::DivCeil),
            (None | Some("math"), "mod_pow") => Some(StdFn::ModPow),
            (None | Some("math"), "fib") => Some(StdFn::Fib),
            (None | Some("math"), "factorial") => Some(StdFn::Factorial),
            (None | Some("math"), "binom") => Some(StdFn::Binom),
            (None | Some("math"), "is_prime") => Some(StdFn::IsPrime),
            (Some("math"), "sin_fixed") => Some(StdFn::SinFixed),
            (Some("math"), "cos_fixed") => Some(StdFn::CosFixed),
            (Some("math"), "lerp") => Some(StdFn::Lerp),
            (None | Some("math"), "wrapping_add") => Some(StdFn::WrappingAdd),
            (None | Some("math"), "wrapping_mul") => Some(StdFn::WrappingMul),
            (None | Some("math"), "saturating_add") => Some(StdFn::SaturatingAdd),
            (None | Some("math"), "saturating_sub") => Some(StdFn::SaturatingSub),

            // Bits
            (None | Some("bits"), "popcnt") => Some(StdFn::Popcnt),
            (None | Some("bits"), "clz") => Some(StdFn::Clz),
            (None | Some("bits"), "ctz") => Some(StdFn::Ctz),
            (None | Some("bits"), "bswap") => Some(StdFn::Bswap),
            (None | Some("bits"), "rotl") => Some(StdFn::Rotl),
            (None | Some("bits"), "rotr") => Some(StdFn::Rotr),
            (Some("bits"), "bit_get") => Some(StdFn::BitGet),
            (Some("bits"), "bit_set") => Some(StdFn::BitSet),
            (Some("bits"), "bit_clear") => Some(StdFn::BitClear),
            (Some("bits"), "bit_toggle") => Some(StdFn::BitToggle),
            (Some("bits"), "reverse_bits") => Some(StdFn::ReverseBits),
            (Some("bits"), "parity") => Some(StdFn::Parity),
            (None | Some("bits"), "is_power_of_two") => Some(StdFn::IsPowerOfTwo),
            (None | Some("bits"), "next_pow2") => Some(StdFn::NextPow2),
            (Some("bits"), "pack_u32") => Some(StdFn::PackU32),
            (Some("bits"), "unpack_lo") => Some(StdFn::UnpackLo),
            (Some("bits"), "unpack_hi") => Some(StdFn::UnpackHi),

            // Mem / Array / Slice
            (None | Some("mem") | Some("array"), "len") => Some(StdFn::Len),
            (None | Some("mem") | Some("array"), "get_or") => Some(StdFn::GetOr),
            (None | Some("mem") | Some("array"), "sum")
            | (None | Some("mem") | Some("array"), "array_sum")
            | (None | Some("mem") | Some("array"), "slice_sum") => Some(StdFn::ArraySum),
            (Some("mem") | Some("array"), "min_slice") => Some(StdFn::ArrayMin),
            (Some("mem") | Some("array"), "max_slice") => Some(StdFn::ArrayMax),
            (None | Some("mem") | Some("array"), "dot_product") => Some(StdFn::DotProduct),
            (Some("mem") | Some("array"), "contains") => Some(StdFn::ArrayContains),
            (Some("mem") | Some("array"), "count") => Some(StdFn::ArrayCount),
            (Some("mem") | Some("array"), "sort") => Some(StdFn::ArraySort),
            (Some("mem") | Some("array"), "binary_search") => Some(StdFn::BinarySearch),
            (Some("mem") | Some("array"), "reverse") => Some(StdFn::ArrayReverse),
            (None | Some("mem") | Some("heap"), "empty_buf") => Some(StdFn::EmptyBuf),
            (None | Some("mem") | Some("heap"), "try_resize_buf") | (Some("heap"), "try_resize") => Some(StdFn::TryResizeBuf),
            (None | Some("mem"), "alloc_buf") | (Some("mem") | Some("heap"), "alloc") => {
                Some(StdFn::AllocBuf)
            }
            (None | Some("mem") | Some("heap"), "buf_write") => Some(StdFn::BufWrite),
            (None | Some("mem") | Some("heap"), "buf_read") => Some(StdFn::BufRead),
            (None | Some("mem") | Some("heap"), "buf_len") => Some(StdFn::BufLen),
            (None | Some("mem") | Some("heap"), "buf_slice") | (None | Some("mem") | Some("heap"), "slice_from_buf") => {
                Some(StdFn::SliceFromBuf)
            }
            (None | Some("mem"), "free_buf") | (Some("mem") | Some("heap"), "free") => {
                Some(StdFn::FreeBuf)
            }

            // Str
            (None | Some("str"), "str_len") | (Some("str"), "len") => Some(StdFn::StrLen),
            (None | Some("str"), "str_eq") | (Some("str"), "eq") => Some(StdFn::StrEq),
            (Some("str"), "starts_with") => Some(StdFn::StrStartsWith),
            (Some("str"), "ends_with") => Some(StdFn::StrEndsWith),
            (Some("str"), "contains") => Some(StdFn::StrContains),
            (Some("str"), "find") => Some(StdFn::StrFind),
            (None | Some("str"), "str_byte_at") | (Some("str"), "byte_at") => {
                Some(StdFn::StrByteAt)
            }
            (None | Some("str"), "parse_int") => Some(StdFn::StrParseInt),
            (Some("str"), "count_byte") => Some(StdFn::StrCountByte),
            (Some("str"), "is_ascii") => Some(StdFn::StrIsAscii),

            // Crypto & Hash
            (None | Some("crypto") | Some("hash"), "fnv1a_64") => Some(StdFn::Fnv1a64),
            (None | Some("crypto") | Some("hash"), "wyhash64") => Some(StdFn::Wyhash64),
            (None | Some("crypto") | Some("rand"), "splitmix64") => Some(StdFn::Splitmix64),
            (Some("crypto") | Some("hash"), "siphash_round") => Some(StdFn::SiphashRound),
            (None | Some("crypto") | Some("hash"), "crc32") => Some(StdFn::Crc32Int),
            (None | Some("crypto") | Some("hash"), "crc32c") => Some(StdFn::Crc32c),
            (Some("crypto"), "chacha_quarter") => Some(StdFn::ChaChaQuarter),
            (Some("crypto"), "constant_time_eq") => Some(StdFn::ConstantTimeEq),
            (Some("crypto"), "xor_cipher64") => Some(StdFn::XorCipher64),

            // Deterministic Rand
            (Some("rand"), "next") => Some(StdFn::RandNext),
            (Some("rand"), "range") => Some(StdFn::RandRange),

            // Encoding & JSON
            (Some("encoding"), "hex_nibble") => Some(StdFn::HexNibble),
            (Some("encoding"), "base64_len") => Some(StdFn::Base64EncodedLen),
            (Some("json"), "print_kv_int") => Some(StdFn::PrintJsonKvInt),
            (Some("json"), "print_kv_str") => Some(StdFn::PrintJsonKvStr),

            // Time / Sys / FS / Sync / Atomic / OS / Posix / Process
            (None | Some("time") | Some("os") | Some("posix"), "clock_ns") => Some(StdFn::ClockNs),
            (None | Some("time"), "rdtsc") => Some(StdFn::Rdtsc),
            (None | Some("bench") | Some("sys") | Some("mem"), "black_box") => {
                Some(StdFn::BlackBox)
            }
            (None | Some("sys") | Some("os") | Some("process") | Some("posix"), "exit") => {
                Some(StdFn::Exit)
            }
            (None | Some("sys") | Some("os") | Some("process") | Some("posix"), "getpid") => {
                Some(StdFn::GetPid)
            }
            (None | Some("process"), "host_env_count") => Some(StdFn::HostEnvCount),
            (None | Some("process"), "host_env_at") => Some(StdFn::HostEnvAt),
            (None | Some("process"), "host_arg_count") => Some(StdFn::HostArgCount),
            (None | Some("process"), "host_arg_at") => Some(StdFn::HostArgAt),
            (None | Some("fs"), "host_open") => Some(StdFn::HostOpen),
            (None | Some("fs"), "host_read_byte") => Some(StdFn::HostReadByte),
            (None | Some("fs"), "host_write_byte") => Some(StdFn::HostWriteByte),
            (None | Some("process"), "host_run") => Some(StdFn::HostRun),
            (None | Some("fs"), "host_mkdir") => Some(StdFn::HostMkdir),
            (None | Some("fs"), "host_remove") => Some(StdFn::HostRemove),
            (None | Some("fs"), "host_create_new") => Some(StdFn::HostCreateNew),
            (None | Some("fs"), "host_rename_new") => Some(StdFn::HostRenameNew),
            (None | Some("fs"), "host_rename") => Some(StdFn::HostRename),
            (None | Some("fs"), "host_open_dir") => Some(StdFn::HostOpenDir),
            (None | Some("time"), "host_clock_read") => Some(StdFn::HostClockRead),
            (None | Some("fs"), "host_seek") => Some(StdFn::HostSeek),
            (None | Some("fs"), "host_truncate") => Some(StdFn::HostTruncate),
            (None | Some("fs"), "host_fstat") => Some(StdFn::HostFstat),
            (None | Some("fs"), "host_lstat") => Some(StdFn::HostLstat),
            (None | Some("fs"), "host_read_dir") => Some(StdFn::HostReadDir),
            (None | Some("fs"), "host_readlink") => Some(StdFn::HostReadlink),
            (None | Some("fs"), "host_symlink") => Some(StdFn::HostSymlink),
            (None | Some("fs"), "host_linkat") => Some(StdFn::HostLinkat),
            (None | Some("fs"), "host_getcwd") => Some(StdFn::HostGetcwd),
            (None | Some("fs"), "host_uname") => Some(StdFn::HostUname),
            (None, "linux_host_getrandom") => Some(StdFn::HostGetrandom),
            (None, "linux_host_getcpu") => Some(StdFn::HostGetcpu),
            (None, "linux_host_sysinfo") => Some(StdFn::HostSysinfo),
            (None, "linux_host_times") => Some(StdFn::HostTimes),
            (None, "linux_host_getpriority") => Some(StdFn::HostGetpriority),
            (None, "linux_host_ioprio_get") => Some(StdFn::HostIoprioGet),
            (None, "linux_host_sched_getscheduler") => Some(StdFn::HostSchedGetscheduler),
            (None, "linux_host_sched_getparam") => Some(StdFn::HostSchedGetparam),
            (None, "linux_host_sched_get_priority_min") => Some(StdFn::HostSchedGetPriorityMin),
            (None, "linux_host_sched_get_priority_max") => Some(StdFn::HostSchedGetPriorityMax),
            (None, "linux_host_sched_rr_get_interval") => Some(StdFn::HostSchedRrGetInterval),
            (None, "linux_host_sched_getattr") => Some(StdFn::HostSchedGetattr),
            (None, "linux_host_capget") => Some(StdFn::HostCapget),
            (None, "linux_host_fallocate") => Some(StdFn::HostFallocate),
            (None, "linux_host_fadvise64") => Some(StdFn::HostFadvise64),
            (None, "linux_host_sync_file_range") => Some(StdFn::HostSyncFileRange),
            (None, "linux_host_syncfs") => Some(StdFn::HostSyncfs),
            (None, "linux_host_flock") => Some(StdFn::HostFlock),
            (None, "linux_host_sendfile") => Some(StdFn::HostSendfile),
            (None, "linux_host_copy_file_range") => Some(StdFn::HostCopyFileRange),
            (None, "linux_host_preadv") => Some(StdFn::HostPreadv),
            (None, "linux_host_pwritev") => Some(StdFn::HostPwritev),
            (None, "linux_host_preadv2") => Some(StdFn::HostPreadv2),
            (None, "linux_host_pwritev2") => Some(StdFn::HostPwritev2),
            (None, "linux_host_splice") => Some(StdFn::HostSplice),
            (None, "linux_host_vmsplice") => Some(StdFn::HostVmsplice),
            (None, "linux_host_tee") => Some(StdFn::HostTee),
            (None, "linux_host_setpgid") => Some(StdFn::HostSetpgid),
            (None, "linux_host_setsid") => Some(StdFn::HostSetsid),
            (None, "linux_host_setpriority") => Some(StdFn::HostSetpriority),
            (None, "linux_host_setrlimit") => Some(StdFn::HostSetrlimit),
            (None, "linux_host_readahead") => Some(StdFn::HostReadahead),
            (None, "linux_host_openat2") => Some(StdFn::HostOpenat2),
            (None, "linux_host_pidfd_getfd") => Some(StdFn::HostPidfdGetfd),
            (None, "linux_host_utime") => Some(StdFn::HostUtime),
            (None, "linux_host_utimes") => Some(StdFn::HostUtimes),
            (None, "linux_host_futimesat") => Some(StdFn::HostFutimesat),
            (None, "linux_host_utimensat") => Some(StdFn::HostUtimensat),
            (None, "linux_host_run_at") => Some(StdFn::HostRunAt),
            (None, "linux_host_clock_getres") => Some(StdFn::HostClockRes),
            (None, "linux_host_clock_nanosleep") => Some(StdFn::HostClockSleep),
            (None, "linux_host_nanosleep") => Some(StdFn::HostNanosleep),
            (None, "linux_host_membarrier") => Some(StdFn::HostMembarrier),
            (None, "linux_host_epoll_pwait2") => Some(StdFn::HostEpollPwait2),
            (None, "linux_host_identity") => Some(StdFn::HostIdentity),
            (None, "linux_host_session_query") => Some(StdFn::HostSessionQuery),
            (None, "linux_host_res_ids") => Some(StdFn::HostResIds),
            (None, "linux_host_groups") => Some(StdFn::HostGroups),
            (None, "linux_host_groups_count") => Some(StdFn::HostGroupsCount),
            (None, "linux_host_rlimit") => Some(StdFn::HostRlimit),
            (None, "linux_host_rusage") => Some(StdFn::HostRusage),
            (None, "host_statx") => Some(StdFn::HostStatx),
            (None, "host_fstatat") => Some(StdFn::HostFstatat),
            (None, "host_access") => Some(StdFn::HostAccess),
            (None, "host_faccessat") => Some(StdFn::HostFaccessat),
            (None, "host_faccessat2") => Some(StdFn::HostFaccessat2),
            (None, "host_statfs") => Some(StdFn::HostStatfs),
            (None, "host_fstatfs") => Some(StdFn::HostFstatfs),
            (None, "host_fchmod") => Some(StdFn::HostFchmod),
            (None, "host_fchmodat") => Some(StdFn::HostFchmodat),
            (None, "host_fchown") => Some(StdFn::HostFchown),
            (None, "host_fchownat") => Some(StdFn::HostFchownat),
            (None, "host_lchown") => Some(StdFn::HostLchown),
            (None, "host_mkdirat") => Some(StdFn::HostMkdirat),
            (None, "host_truncate_path") => Some(StdFn::HostTruncatePath),
            (None | Some("fs"), "host_chmod") => Some(StdFn::HostChmod),
            (None | Some("fs"), "host_read") => Some(StdFn::HostRead),
            (None | Some("fs"), "host_write") => Some(StdFn::HostWrite),
            (None | Some("fs"), "host_close") => Some(StdFn::HostClose),
            (None, "linux_os_file_api_guard") => Some(StdFn::LinuxOsFileGuard),
            (None, "linux_host_signal") => Some(StdFn::HostSignal),
            (None, "linux_host_poll_one") => Some(StdFn::HostPollOne),
            (None, "linux_host_poll_many") => Some(StdFn::HostPollMany),
            (None, "linux_host_socket_open") => Some(StdFn::HostSocketOpen),
            (None, "linux_host_socket_open6") => Some(StdFn::HostSocketOpen6),
            (None, "linux_host_socket_error") => Some(StdFn::HostSocketError),
            (None, "linux_host_socket_disconnect") => Some(StdFn::HostSocketDisconnect),
            (None, "linux_host_socket_connect") => Some(StdFn::HostSocketConnect),
            (None, "linux_host_socket_bind") => Some(StdFn::HostSocketBind),
            (None, "linux_host_socket_connect6") => Some(StdFn::HostSocketConnect6),
            (None, "linux_host_socket_multicast") => Some(StdFn::HostSocketMulticast),
            (None, "linux_host_socket_bind6") => Some(StdFn::HostSocketBind6),
            (None, "linux_host_socket_listen") => Some(StdFn::HostSocketListen),
            (None, "linux_host_socket_shutdown") => Some(StdFn::HostSocketShutdown),
            (None, "linux_host_socket_nonblocking") => Some(StdFn::HostSocketNonblocking),
            (None, "linux_host_socket_local") => Some(StdFn::HostSocketLocal),
            (None, "linux_host_socket_peer") => Some(StdFn::HostSocketPeer),
            (None, "linux_host_socket_accept") => Some(StdFn::HostSocketAccept),
            (None, "linux_host_socket_pair") => Some(StdFn::HostSocketPair),
            (None, "linux_host_socket_option") => Some(StdFn::HostSocketOption),
            (None, "linux_host_socket_timeout") => Some(StdFn::HostSocketTimeout),
            (None, "linux_host_socket_multicast_interface") => Some(StdFn::HostSocketMulticastInterface),
            (None, "linux_host_socket_ip_option") => Some(StdFn::HostSocketIpOption),
            (None, "linux_host_socket_send") => Some(StdFn::HostSocketSend),
            (None, "linux_host_socket_send_to") => Some(StdFn::HostSocketSendTo),
            (None, "linux_host_socket_recv_from") => Some(StdFn::HostSocketRecvFrom),
            (None, "linux_host_socket_recv") => Some(StdFn::HostSocketRecv),
            (None, "linux_host_socket_sendmsg") => Some(StdFn::HostSocketSendMsg),
            (None, "linux_host_socket_recvmsg") => Some(StdFn::HostSocketRecvMsg),
            (None, "linux_host_socket_sendmmsg") => Some(StdFn::HostSocketSendMmsg),
            (None, "linux_host_socket_recvmmsg") => Some(StdFn::HostSocketRecvMmsg),
            (None, "linux_host_xattr_get") => Some(StdFn::HostXattrGet),
            (None, "linux_host_xattr_set") => Some(StdFn::HostXattrSet),
            (None, "linux_host_xattr_list") => Some(StdFn::HostXattrList),
            (None, "linux_host_xattr_remove") => Some(StdFn::HostXattrRemove),
            (None, "linux_host_xattr_path_get") => Some(StdFn::HostXattrPathGet),
            (None, "linux_host_xattr_path_set") => Some(StdFn::HostXattrPathSet),
            (None, "linux_host_xattr_path_list") => Some(StdFn::HostXattrPathList),
            (None, "linux_host_xattr_path_remove") => Some(StdFn::HostXattrPathRemove),
            (None, "linux_host_xattr_lpath_get") => Some(StdFn::HostXattrLpathGet),
            (None, "linux_host_xattr_lpath_set") => Some(StdFn::HostXattrLpathSet),
            (None, "linux_host_xattr_lpath_list") => Some(StdFn::HostXattrLpathList),
            (None, "linux_host_xattr_lpath_remove") => Some(StdFn::HostXattrLpathRemove),
            (None, "linux_host_inotify_open") => Some(StdFn::HostInotifyOpen),
            (None, "linux_host_inotify_add") => Some(StdFn::HostInotifyAdd),
            (None, "linux_host_inotify_remove") => Some(StdFn::HostInotifyRemove),
            (None, "linux_host_timerfd_create") => Some(StdFn::HostTimerfdCreate),
            (None, "linux_host_timerfd_settime") => Some(StdFn::HostTimerfdSettime),
            (None, "linux_host_timerfd_gettime") => Some(StdFn::HostTimerfdGettime),
            (None, "linux_host_epoll_open") => Some(StdFn::HostEpollOpen),
            (None, "linux_host_epoll_ctl") => Some(StdFn::HostEpollCtl),
            (None, "linux_host_epoll_wait") => Some(StdFn::HostEpollWait),
            (None, "linux_host_epoll_pwait") => Some(StdFn::HostEpollPwait),
            (None, "linux_host_memfd_create") => Some(StdFn::HostMemfdCreate),
            (None, "linux_host_readv2") => Some(StdFn::HostReadv2),
            (None, "linux_host_writev2") => Some(StdFn::HostWritev2),
            (None, "linux_host_pread") => Some(StdFn::HostPread),
            (None, "linux_host_pwrite") => Some(StdFn::HostPwrite),
            (None, "linux_host_fd_dup3") => Some(StdFn::HostFdDup3),
            (None, "linux_host_fd_pipe") => Some(StdFn::HostFdPipe),
            (None, "linux_host_fd_dup") => Some(StdFn::HostFdDup),
            (None, "linux_host_fd_sync") => Some(StdFn::HostFdSync),
            (None, "linux_host_fd_data_sync") => Some(StdFn::HostFdDataSync),
            (None, "linux_host_memfd_get_seals") => Some(StdFn::HostMemfdGetSeals),
            (None, "linux_host_memfd_add_seal") => Some(StdFn::HostMemfdAddSeal),
            (None, "linux_host_eventfd_open") => Some(StdFn::HostEventfdOpen),
            (None, "linux_host_pidfd_open") => Some(StdFn::HostPidfdOpen),
            (None, "linux_host_pidfd_send_signal") => Some(StdFn::HostPidfdSendSignal),
            (None, "linux_host_sigprocmask") => Some(StdFn::HostSigProcmask),
            (None, "linux_host_sigpending") => Some(StdFn::HostSigpending),
            (None, "linux_host_sigsuspend") => Some(StdFn::HostSigsuspend),
            (None, "linux_host_sigtimedwait") => Some(StdFn::HostSigtimedwait),
            (None, "linux_host_sigqueue") => Some(StdFn::HostSigqueue),
            (None, "linux_host_tgsigqueue") => Some(StdFn::HostTgSigqueue),
            (None, "linux_host_signalfd") => Some(StdFn::HostSignalfd),
            (None, "linux_host_tgkill") => Some(StdFn::HostTgkill),
            (None, "linux_host_pselect") => Some(StdFn::HostPselect),
            (None, "linux_host_waitid") => Some(StdFn::HostWaitid),
            (None, "linux_host_sched_yield") => Some(StdFn::HostSchedYield),
            (None, "linux_host_sched_setparam") => Some(StdFn::HostSchedSetparam),
            (None, "linux_host_sched_setscheduler") => Some(StdFn::HostSchedSetscheduler),
            (None, "linux_host_sched_setaffinity") => Some(StdFn::HostSchedSetaffinity),
            (None, "linux_host_sched_setattr") => Some(StdFn::HostSchedSetattr),
            (None | Some("fs"), "write_file") => Some(StdFn::WriteFile),
            (None | Some("fs"), "file_exists") | (Some("fs"), "exists") => Some(StdFn::FileExists),
            (None | Some("fs"), "file_size") | (Some("fs"), "size") => Some(StdFn::FileSize),
            (Some("sync") | Some("par") | Some("atomic"), "fence") => Some(StdFn::Fence),
            (None | Some("atomic") | Some("sync"), "spin_loop_hint") => Some(StdFn::SpinLoopHint),
            (None | Some("atomic"), "atomic_load") | (Some("atomic"), "load") => {
                Some(StdFn::AtomicLoad)
            }
            (None | Some("atomic"), "atomic_store") | (Some("atomic"), "store") => {
                Some(StdFn::AtomicStore)
            }
            (None | Some("atomic"), "atomic_fetch_add") | (Some("atomic"), "fetch_add") => {
                Some(StdFn::AtomicFetchAdd)
            }
            (None | Some("atomic"), "atomic_cas")
            | (Some("atomic"), "cas" | "cmpxchg" | "compare_and_swap") => Some(StdFn::AtomicCas),
            (None | Some("mem") | Some("heap"), "buf_copy") | (Some("mem") | Some("heap"), "copy") => Some(StdFn::BufCopy),
            (None | Some("mem") | Some("heap"), "buf_fill") | (Some("mem") | Some("heap"), "fill") => Some(StdFn::BufFill),
            (Some("mem") | Some("vm"), "map_pages") => Some(StdFn::MapPages),
            (Some("mem") | Some("vm"), "protect_pages") => Some(StdFn::ProtectPages),
            (Some("mem") | Some("vm"), "unmap_pages") => Some(StdFn::UnmapPages),
            (Some("mem") | Some("vm"), "mapped_len") => Some(StdFn::MappedLen),
            (Some("mem") | Some("vm"), "mapped_read") => Some(StdFn::MappedRead),
            (Some("mem") | Some("vm"), "mapped_write") => Some(StdFn::MappedWrite),
            (Some("mem") | Some("vm"), "advise_pages") => Some(StdFn::AdvisePages),
            (Some("mem") | Some("vm"), "msync") => Some(StdFn::Msync),
            (Some("mem") | Some("vm"), "mincore") => Some(StdFn::Mincore),
            (Some("mem") | Some("vm"), "mlock") => Some(StdFn::Mlock),
            (Some("mem") | Some("vm"), "mlock2") => Some(StdFn::Mlock2),
            (Some("mem") | Some("vm"), "munlock") => Some(StdFn::Munlock),

            // Test / Testing / Debug
            (None | Some("test") | Some("testing") | Some("debug"), "assert") => {
                Some(StdFn::Assert)
            }
            (None | Some("test") | Some("testing"), "assert_eq")
            | (Some("testing"), "expect_equal") => Some(StdFn::AssertEq),
            (None | Some("test") | Some("testing"), "assert_ne") => Some(StdFn::AssertNe),

            // v0.3 & v0.5 Next-Gen Numerical, SwissTable, Eytzinger & String/Float Serialization
            (None | Some("math"), "fma") => Some(StdFn::Fma),
            (None | Some("math"), "fsqrt") => Some(StdFn::Fsqrt),
            (None | Some("math"), "rsqrt_fast") => Some(StdFn::RsqrtFast),
            (None | Some("math"), "fabs") => Some(StdFn::Fabs),
            (None | Some("math"), "ffloor") | (Some("math"), "floor") => Some(StdFn::Ffloor),
            (None | Some("math"), "fceil") | (Some("math"), "ceil") => Some(StdFn::Fceil),
            (None | Some("math"), "ftrunc") | (Some("math"), "trunc") => Some(StdFn::Ftrunc),
            (None | Some("math"), "fround") | (Some("math"), "round") => Some(StdFn::Fround),
            (None | Some("math"), "fmin") => Some(StdFn::Fmin),
            (None | Some("math"), "fmax") => Some(StdFn::Fmax),
            (None | Some("math"), "copysign") => Some(StdFn::Copysign),
            (None | Some("math"), "float_to_bits") => Some(StdFn::FloatToBits),
            (None | Some("math"), "bits_to_float") => Some(StdFn::BitsToFloat),
            (None | Some("math"), "int_to_float") => Some(StdFn::IntToFloat),
            (None | Some("math"), "float_to_int") => Some(StdFn::FloatToInt),
            (None | Some("ds") | Some("mem") | Some("simd"), "swiss_match_mask") => {
                Some(StdFn::SwissMatchMask)
            }
            (None | Some("ds") | Some("array") | Some("sort"), "eytzinger_search") => {
                Some(StdFn::EytzingerSearch)
            }
            (None | Some("str") | Some("unicode"), "utf8_is_valid") => Some(StdFn::Utf8IsValid),
            (None | Some("str") | Some("fmt"), "parse_float") => Some(StdFn::StrParseFloat),
            (None | Some("str"), "bytes_as_str") => Some(StdFn::BytesAsStr),
            (None | Some("str"), "str_slice") | (Some("str"), "slice") => Some(StdFn::StrSlice),
            (None | Some("str") | Some("ascii"), "str_trim") | (Some("str"), "trim") => {
                Some(StdFn::StrTrim)
            }
            (None | Some("str") | Some("ascii"), "str_eq_ignore_case")
            | (Some("ascii"), "eql_ignore_case") => Some(StdFn::StrEqIgnoreCase),
            (None | Some("str") | Some("hash"), "str_hash64") => Some(StdFn::StrHash64),

            // Hardware MMIO Capabilities & Phase-Typed Linear DMA (`std.hw` / `std.dma` / prelude)
            (None | Some("hw") | Some("mmio"), "claim_device") => Some(StdFn::DeviceClaim),
            (None | Some("hw") | Some("mmio"), "release_device") => Some(StdFn::DeviceRelease),
            (None | Some("hw") | Some("mmio"), "mmio_read") => Some(StdFn::MmioRead),
            (None | Some("hw") | Some("mmio"), "mmio_write") => Some(StdFn::MmioWrite),
            (None | Some("dma") | Some("hw"), "dma_alloc") => Some(StdFn::DmaAlloc),
            (None | Some("dma") | Some("hw"), "dma_read") => Some(StdFn::DmaRead),
            (None | Some("dma") | Some("hw"), "dma_write") => Some(StdFn::DmaWrite),
            (None | Some("dma") | Some("hw"), "dma_submit") => Some(StdFn::DmaSubmit),
            (None | Some("dma") | Some("hw"), "dma_complete") => Some(StdFn::DmaComplete),
            (None | Some("dma") | Some("hw"), "dma_free") => Some(StdFn::DmaFree),

            // Interrupt-controller capabilities (`std.irq` / prelude)
            (None | Some("irq") | Some("hw"), "irq_claim") => Some(StdFn::IrqClaim),
            (None | Some("irq") | Some("hw"), "irq_release") => Some(StdFn::IrqRelease),
            (None | Some("irq") | Some("hw"), "irq_enable") => Some(StdFn::IrqEnable),
            (None | Some("irq") | Some("hw"), "irq_disable") => Some(StdFn::IrqDisable),
            (None | Some("irq") | Some("hw"), "irq_ack") => Some(StdFn::IrqAck),
            (None | Some("irq") | Some("hw"), "irq_pending") => Some(StdFn::IrqPending),

            // Phase-2 deterministic cooperative scheduler (`std.sched`)
            (Some("sched"), "spawn") => Some(StdFn::SchedSpawn),
            (Some("sched"), "poll") => Some(StdFn::SchedPoll),
            (Some("sched"), "value") => Some(StdFn::SchedValue),
            (Some("sched"), "yield") => Some(StdFn::SchedYield),
            (Some("sched"), "select2") => Some(StdFn::SchedSelect2),
            (Some("sched"), "select3") => Some(StdFn::SchedSelect3),
            (Some("sched"), "run") => Some(StdFn::SchedRun),
            (Some("sched"), "free") => Some(StdFn::SchedFree),
            (Some("sched"), "cancel") => Some(StdFn::SchedCancel),

            // Phase-6 deterministic multi-core parallel primitives
            (Some("sched"), "mmap") => Some(StdFn::SchedMmap),
            (Some("sched"), "fork") => Some(StdFn::SchedFork),
            (Some("sched"), "wait") => Some(StdFn::SchedWait),
            (Some("sched"), "load") => Some(StdFn::SchedLoad),
            (Some("sched"), "store") => Some(StdFn::SchedStore),
            (Some("sched"), "workers") => Some(StdFn::SchedWorkers),

            // Phase-4 real async I/O (`std.async` / `std.io`)
            (Some("async"), "io_future") | (Some("io"), "io_future") => Some(StdFn::IoFuture),
            (Some("async"), "irq_future") | (Some("io"), "irq_future") => Some(StdFn::IrqFuture),
            (Some("sched"), "io_poll") | (Some("async"), "io_poll") | (Some("io"), "io_poll") => Some(StdFn::SchedIoPoll),

            // Phase-3 phase-typed channels (`std.chan`)
            (Some("chan"), "create") => Some(StdFn::ChanCreate),
            (Some("chan"), "send") => Some(StdFn::ChanSend),
            (Some("chan"), "receive") => Some(StdFn::ChanReceive),
            (Some("chan"), "close") => Some(StdFn::ChanClose),
            (Some("chan"), "free") => Some(StdFn::ChanFree),

            // Scoped futex source API (futex v3): the bounded owner form and
            // the complete-scope execute form spelled for `std.os`. The
            // worker-ident argument of run/execute is consumed by the parser
            // (it becomes the variant's symbol field, not an SIR operand);
            // every spelling below is still gated by the mandatory SIR
            // verifier, which remains the fail-closed safety boundary.
            (Some("os"), "futex_create") => Some(StdFn::ScopedWordCreate),
            (Some("os"), "futex_drop") => Some(StdFn::ScopedWordDrop),
            (Some("os"), "futex_run") => Some(StdFn::ScopedRun { worker: 0 }),
            (Some("os"), "futex_execute") => Some(StdFn::ScopedExecute { worker: 0 }),
            (Some("os"), "futex_load") => Some(StdFn::ScopedWordLoad),
            (Some("os"), "futex_store") => Some(StdFn::ScopedWordStore),
            (Some("os"), "futex_cas") => Some(StdFn::ScopedWordCas),
            (Some("os"), "futex_wait") => Some(StdFn::ScopedWordWait),
            (Some("os"), "futex_wake") => Some(StdFn::ScopedWordWake),
            // Mapped-slot futex primitives live under std.mem: they wait on a
            // u32 inside the caller's linear page owner, never on scoped words.
            (Some("mem"), "futex_waitv") => Some(StdFn::FutexWaitv),
            (Some("mem"), "futex_wake") => Some(StdFn::FutexWake),

            _ => None,
        }
    }

    pub fn all_names() -> &'static [&'static str] {
        &[
            "print", "println", "eprintln", "print_int", "print_hex", "print_bool",
            "abs", "min", "max", "clamp", "pow", "isqrt", "gcd", "lcm", "div_or",
            "mod_or", "div_ceil", "mod_pow", "fib", "factorial", "binom", "is_prime",
            "wrapping_add", "wrapping_mul", "saturating_add", "saturating_sub",
            "fabs", "ffloor", "fceil", "ftrunc", "fround", "fmin", "fmax", "copysign",
            "popcnt", "clz", "ctz", "bswap", "rotl", "rotr", "is_power_of_two",
            "next_pow2", "len", "get_or", "sum", "dot_product", "alloc_buf",
            "buf_write", "buf_read", "buf_len", "buf_copy", "buf_fill", "free_buf",
            "map_pages", "protect_pages", "unmap_pages", "mapped_len", "mapped_read", "mapped_write", "advise_pages", "msync", "mincore", "mlock", "munlock", "mlock2", "futex_waitv", "futex_wake",
            "claim_device", "release_device", "mmio_read", "mmio_write",
            "dma_alloc", "dma_read", "dma_write", "dma_submit", "dma_complete", "dma_free",
            "irq_claim", "irq_release", "irq_enable", "irq_disable", "irq_ack", "irq_pending",
            "bytes_as_str", "str_len", "str_byte_at", "str_eq", "str_slice", "str_trim",
            "str_eq_ignore_case", "str_hash64", "parse_int", "parse_float",
            "fnv1a_64", "wyhash64", "splitmix64", "crc32", "crc32c",
            "host_env_count", "host_env_at", "host_arg_count", "host_arg_at", "host_open", "host_read_byte", "host_write_byte", "host_close", "host_read", "host_write", "host_run", "host_chmod", "host_mkdir", "host_remove", "host_rename", "host_open_dir", "host_read_dir", "host_lstat", "host_readlink", "host_symlink", "host_linkat", "host_getcwd", "host_uname", "host_seek", "host_truncate", "host_fstat", "host_statx", "host_fstatat", "host_access", "host_faccessat", "host_faccessat2", "host_statfs", "host_fstatfs", "host_fchmod", "host_fchmodat", "host_fchown", "host_fchownat", "host_lchown", "host_mkdirat", "host_truncate_path",
            "empty_buf", "try_resize_buf", "host_create_new", "host_rename_new", "host_clock_read", "clock_ns", "rdtsc", "getpid", "file_exists", "file_size", "write_file",
            "spin_loop_hint", "atomic_load", "atomic_store", "atomic_fetch_add", "atomic_cas",
            "black_box", "exit", "assert", "assert_eq", "assert_ne",
            "spawn", "poll", "value", "yield", "select2", "select3", "sched_run", "sched_free", "sched_cancel",
            "chan_create", "chan_send", "chan_receive", "chan_close", "chan_free",
            "io_future", "irq_future", "io_poll",
            "mmap", "fork", "wait", "load", "store", "workers",
        ]
    }

    pub fn is_pure(&self) -> bool {
        !matches!(
            self,
            StdFn::LinuxOsFileGuard | StdFn::HostCreateNew | StdFn::HostRenameNew | StdFn::HostClockRead | StdFn::HostEnvCount | StdFn::HostEnvAt | StdFn::HostArgCount | StdFn::HostArgAt | StdFn::HostOpen | StdFn::HostReadByte | StdFn::HostWriteByte | StdFn::HostClose | StdFn::HostRead | StdFn::HostWrite | StdFn::HostRun | StdFn::HostSignal | StdFn::HostPollOne | StdFn::HostPollMany | StdFn::HostSocketOpen | StdFn::HostSocketOpen6 | StdFn::HostSocketError | StdFn::HostSocketDisconnect | StdFn::HostSocketConnect | StdFn::HostSocketBind | StdFn::HostSocketConnect6 | StdFn::HostSocketMulticast | StdFn::HostSocketBind6 | StdFn::HostSocketListen | StdFn::HostSocketShutdown | StdFn::HostSocketNonblocking | StdFn::HostSocketAccept | StdFn::HostSocketPair | StdFn::HostSocketOption | StdFn::HostSocketTimeout | StdFn::HostSocketMulticastInterface | StdFn::HostSocketIpOption | StdFn::HostSocketSend | StdFn::HostSocketSendTo | StdFn::HostSocketRecvFrom | StdFn::HostSocketRecv | StdFn::HostXattrGet | StdFn::HostXattrSet | StdFn::HostXattrList | StdFn::HostXattrRemove | StdFn::HostInotifyOpen | StdFn::HostInotifyAdd | StdFn::HostInotifyRemove | StdFn::HostMemfdCreate | StdFn::HostTimerfdCreate | StdFn::HostTimerfdSettime | StdFn::HostTimerfdGettime | StdFn::HostEpollOpen | StdFn::HostEpollCtl | StdFn::HostEpollWait | StdFn::HostEpollPwait | StdFn::HostReadv2 | StdFn::HostWritev2 | StdFn::HostPread | StdFn::HostPwrite | StdFn::HostPreadv | StdFn::HostPwritev | StdFn::HostPreadv2 | StdFn::HostPwritev2 | StdFn::HostSplice | StdFn::HostVmsplice | StdFn::HostTee | StdFn::HostFdDup3 | StdFn::HostFdPipe | StdFn::HostFdDup | StdFn::HostFdSync | StdFn::HostFdDataSync | StdFn::HostMemfdGetSeals | StdFn::HostMemfdAddSeal | StdFn::HostEventfdOpen | StdFn::HostPidfdOpen | StdFn::HostPidfdSendSignal | StdFn::HostChmod | StdFn::HostMkdir | StdFn::HostRemove | StdFn::HostRename | StdFn::HostOpenDir | StdFn::HostReadDir | StdFn::HostLstat | StdFn::HostReadlink | StdFn::HostSymlink | StdFn::HostLinkat | StdFn::HostGetcwd | StdFn::HostUname | StdFn::HostGetrandom | StdFn::HostGetcpu | StdFn::HostSysinfo | StdFn::HostTimes | StdFn::HostGetpriority | StdFn::HostIoprioGet | StdFn::HostSchedGetscheduler | StdFn::HostSchedGetparam | StdFn::HostSchedGetPriorityMin | StdFn::HostSchedGetPriorityMax | StdFn::HostSchedRrGetInterval | StdFn::HostSchedGetattr | StdFn::HostCapget | StdFn::HostFallocate | StdFn::HostFadvise64 | StdFn::HostSyncFileRange | StdFn::HostSyncfs | StdFn::HostFlock | StdFn::HostSendfile | StdFn::HostCopyFileRange | StdFn::HostClockRes | StdFn::HostClockSleep | StdFn::HostEpollPwait2 | StdFn::HostIdentity | StdFn::HostSessionQuery | StdFn::HostResIds | StdFn::HostGroups | StdFn::HostGroupsCount | StdFn::HostRlimit | StdFn::HostRusage | StdFn::HostSeek | StdFn::HostTruncate | StdFn::HostFstat                | StdFn::SretStore {..}| StdFn::HostSocketSendMsg | StdFn::HostSocketRecvMsg | StdFn::HostSocketSendMmsg | StdFn::HostSocketRecvMmsg | StdFn::HostXattrPathGet | StdFn::HostXattrPathSet | StdFn::HostXattrPathList | StdFn::HostXattrPathRemove | StdFn::HostXattrLpathGet | StdFn::HostXattrLpathSet | StdFn::HostXattrLpathList | StdFn::HostXattrLpathRemove | StdFn::HostNanosleep | StdFn::HostMembarrier | StdFn::HostStatx | StdFn::HostFstatat | StdFn::HostAccess | StdFn::HostFaccessat | StdFn::HostFaccessat2 | StdFn::HostStatfs | StdFn::HostFstatfs | StdFn::HostFchmod | StdFn::HostFchmodat | StdFn::HostFchown | StdFn::HostFchownat | StdFn::HostLchown | StdFn::HostMkdirat | StdFn::HostTruncatePath | StdFn::HostSigProcmask | StdFn::HostSigpending | StdFn::HostSigsuspend | StdFn::HostSigtimedwait | StdFn::HostSigqueue | StdFn::HostTgSigqueue | StdFn::HostSignalfd | StdFn::HostTgkill | StdFn::HostPselect | StdFn::HostWaitid | StdFn::HostSchedYield | StdFn::HostSchedSetparam | StdFn::HostSchedSetscheduler | StdFn::HostSchedSetaffinity | StdFn::HostSchedSetattr 
                | StdFn::Print
                | StdFn::Println
                | StdFn::Eprintln
                | StdFn::PrintInt
                | StdFn::PrintHex
                | StdFn::PrintBool
                | StdFn::PrintJsonKvInt
                | StdFn::PrintJsonKvStr
                | StdFn::ClockNs
                | StdFn::Rdtsc
                | StdFn::BlackBox
                | StdFn::Exit
                | StdFn::GetPid
                | StdFn::WriteFile
                | StdFn::FileExists
                | StdFn::FileSize
                | StdFn::Fence
                | StdFn::SpinLoopHint
                | StdFn::AtomicLoad
                | StdFn::AtomicStore
                | StdFn::AtomicFetchAdd
                | StdFn::AtomicCas
                | StdFn::ScopedExecute {..} | StdFn::ScopedRun {..} | StdFn::ScopedWordCreate | StdFn::ScopedWordDrop | StdFn::ScopedWordLoad | StdFn::ScopedWordStore | StdFn::ScopedWordCas | StdFn::ScopedWordWait | StdFn::ScopedWordWake
                | StdFn::EmptyBuf | StdFn::TryResizeBuf
                | StdFn::MapPages | StdFn::ProtectPages | StdFn::UnmapPages | StdFn::DropEmptyMappedPages | StdFn::MappedLen | StdFn::MappedRead | StdFn::MappedWrite | StdFn::AdvisePages | StdFn::Msync | StdFn::Mincore | StdFn::Mlock | StdFn::Munlock
                | StdFn::AllocBuf
                | StdFn::BufWrite
                | StdFn::BufCopy
                | StdFn::BufFill
                | StdFn::FreeBuf
                | StdFn::DeviceClaim
                | StdFn::DeviceRelease
                | StdFn::MmioRead
                | StdFn::MmioWrite
                | StdFn::DmaAlloc
                | StdFn::DmaRead
                | StdFn::DmaWrite
                | StdFn::DmaSubmit
                | StdFn::DmaComplete
                | StdFn::DmaFree
                | StdFn::IrqClaim
                | StdFn::IrqRelease
                | StdFn::IrqEnable
                | StdFn::IrqDisable
                | StdFn::IrqAck
                | StdFn::IrqPending
                | StdFn::Assert
                | StdFn::AssertEq
                | StdFn::AssertNe
                | StdFn::SliceFromBuf
                | StdFn::SliceSet { .. }
                | StdFn::SchedSpawn
                | StdFn::SchedPoll
                | StdFn::SchedValue
                | StdFn::SchedYield
                | StdFn::SchedSelect2
                | StdFn::SchedSelect3
                | StdFn::SchedRun
                | StdFn::SchedFree
                | StdFn::SchedMmap
                | StdFn::SchedFork
                | StdFn::SchedWait
                | StdFn::SchedLoad
                | StdFn::SchedStore
                | StdFn::SchedWorkers
        )
    }

    /// Static output interval proof for pure std functions!
    pub fn result_interval(&self, arg_ivs: &[Interval]) -> Interval {
        match self {
            StdFn::Popcnt | StdFn::Clz | StdFn::Ctz => Interval::range(0, 64),
            StdFn::Parity => Interval::range(0, 1),
            StdFn::BitGet => Interval::range(0, 1),
            StdFn::HexNibble => Interval::range(48, 70), // '0'..'F'
            StdFn::Abs => {
                if let Some(a) = arg_ivs.first() {
                    if a.lo > Interval::MIN_I64 {
                        let hi = a.lo.abs().max(a.hi.abs());
                        let lo = if a.lo <= 0 && a.hi >= 0 {
                            0
                        } else {
                            a.lo.abs().min(a.hi.abs())
                        };
                        return Interval::range(lo, hi);
                    }
                }
                Interval::range(0, Interval::MAX_I64)
            }
            StdFn::Min => {
                if arg_ivs.len() == 2 {
                    return Interval::range(
                        arg_ivs[0].lo.min(arg_ivs[1].lo),
                        arg_ivs[0].hi.min(arg_ivs[1].hi),
                    );
                }
                Interval::full_i64()
            }
            StdFn::Max => {
                if arg_ivs.len() == 2 {
                    return Interval::range(
                        arg_ivs[0].lo.max(arg_ivs[1].lo),
                        arg_ivs[0].hi.max(arg_ivs[1].hi),
                    );
                }
                Interval::full_i64()
            }
            StdFn::Clamp => {
                if arg_ivs.len() == 3 {
                    let lo = arg_ivs[1].lo;
                    let hi = arg_ivs[2].hi;
                    if lo <= hi {
                        return Interval::range(
                            arg_ivs[0].lo.max(lo).min(hi),
                            arg_ivs[0].hi.min(hi).max(lo),
                        );
                    }
                }
                Interval::full_i64()
            }
            StdFn::Isqrt => Interval::range(0, 3_037_000_499),
            StdFn::FatPtrRawLen | StdFn::SliceLen | StdFn::StrLen => {
                Interval::range(0, Interval::MAX_I64)
            }
            StdFn::SinFixed | StdFn::CosFixed => Interval::range(-1_000_000, 1_000_000),
            StdFn::RandRange => {
                if arg_ivs.len() == 3 && arg_ivs[1].lo <= arg_ivs[2].hi {
                    return Interval::range(arg_ivs[1].lo, arg_ivs[2].hi);
                }
                Interval::full_i64()
            }
            _ => Interval::full_i64(),
        }
    }

    /// Evaluates any pure `std` function at compile time (for `comptime` and automatic superoptimization).
    ///
    /// This compatibility API has no invocation budget and therefore retains
    /// the original optional-fold behavior. Compiler paths with an invocation
    /// budget must use `eval_comptime_with_budget` so resource exhaustion is
    /// not mistaken for an unsupported/runtime-only fold.
    pub fn eval_comptime(&self, args: &[ComptimeVal]) -> Option<ComptimeVal> {
        self.eval_comptime_impl(args, None)
    }

    /// Budgeted evaluator entry point.  All scanner storage, clone results,
    /// and evaluator work are charged before the corresponding operation.
    /// A local compatibility limit can still decline a fold with `Ok(None)`;
    /// an invocation-budget failure is always returned as `Err`.
    pub fn eval_comptime_with_budget(
        &self,
        args: &[ComptimeVal],
        budget: &InvocationBudget,
    ) -> Result<Option<ComptimeVal>, BudgetError> {
        budget.ensure_ok()?;
        let result = self.eval_comptime_impl(args, Some(budget));
        // Speculative folds use Option internally.  Never hide a sticky resource
        // failure behind their ordinary None fallback.
        if let Some(error) = budget.failure() {
            Err(error)
        } else {
            Ok(result)
        }
    }

    fn eval_comptime_impl(
        &self,
        args: &[ComptimeVal],
        budget: Option<&InvocationBudget>,
    ) -> Option<ComptimeVal> {
        // This legacy Option API declines folding on work/representation
        // limits; None must never be interpreted as an equivalence proof.
        if !self.source_arity().accepts(args.len()) { return None; }
        eval_charge_work(budget, 1)?;
        if !bounded_comptime_inputs_impl(args, budget) { return None; }
        let i = |idx: usize| -> Option<i64> {
            match args.get(idx)? {
                ComptimeVal::Int(v) => Some(*v),
                _ => None,
            }
        };
        let s = |idx: usize| -> Option<&str> {
            match args.get(idx)? {
                ComptimeVal::Str(v) => Some(v.as_str()),
                _ => None,
            }
        };

        match self {
            StdFn::Abs => Some(ComptimeVal::Int(i(0)?.wrapping_abs())),
            StdFn::Min => Some(ComptimeVal::Int(i(0)?.min(i(1)?))),
            StdFn::Max => Some(ComptimeVal::Int(i(0)?.max(i(1)?))),
            StdFn::Clamp => {
                let (v, lo, hi) = (i(0)?, i(1)?, i(2)?);
                Some(ComptimeVal::Int(v.max(lo).min(hi)))
            }
            StdFn::Pow => {
                let (mut base, mut exp) = (i(0)?, i(1)?);
                if exp < 0 {
                    return Some(ComptimeVal::Int(0));
                }
                let mut res = 1i64;
                while exp > 0 {
                    eval_charge_work(budget, 1)?;
                    if exp & 1 == 1 {
                        res = res.wrapping_mul(base);
                    }
                    base = base.wrapping_mul(base);
                    exp >>= 1;
                }
                Some(ComptimeVal::Int(res))
            }
            StdFn::Isqrt => {
                let n = i(0)?;
                if n <= 0 {
                    return Some(ComptimeVal::Int(0));
                }
                let mut x = (n as f64).sqrt() as i64;
                while (x as i128 + 1) * (x as i128 + 1) <= n as i128 {
                    eval_charge_work(budget, 1)?;
                    x += 1;
                }
                while (x as i128) * (x as i128) > n as i128 {
                    eval_charge_work(budget, 1)?;
                    x -= 1;
                }
                Some(ComptimeVal::Int(x))
            }
            StdFn::Gcd => {
                let (mut a, mut b) = (i(0)?.unsigned_abs(), i(1)?.unsigned_abs());
                while b != 0 {
                    eval_charge_work(budget, 1)?;
                    let t = b;
                    b = a % b;
                    a = t;
                }
                Some(ComptimeVal::Int(a as i64))
            }
            StdFn::Lcm => {
                let (a, b) = (i(0)?, i(1)?);
                if a == 0 || b == 0 {
                    return Some(ComptimeVal::Int(0));
                }
                let (mut ua, mut ub) = (a.unsigned_abs(), b.unsigned_abs());
                while ub != 0 {
                    eval_charge_work(budget, 1)?;
                    let t = ub;
                    ub = ua % ub;
                    ua = t;
                }
                Some(ComptimeVal::Int(
                    ((a.unsigned_abs() / ua).wrapping_mul(b.unsigned_abs())) as i64,
                ))
            }
            StdFn::DivOr => {
                let (a, b, fb) = (i(0)?, i(1)?, i(2)?);
                if b == 0 || (a == i64::MIN && b == -1) {
                    Some(ComptimeVal::Int(fb))
                } else {
                    Some(ComptimeVal::Int(a / b))
                }
            }
            StdFn::ModOr => {
                let (a, b, fb) = (i(0)?, i(1)?, i(2)?);
                if b == 0 || (a == i64::MIN && b == -1) {
                    Some(ComptimeVal::Int(fb))
                } else {
                    Some(ComptimeVal::Int(a % b))
                }
            }
            StdFn::DivCeil => {
                let (a, b) = (i(0)?, i(1)?);
                if b == 0 {
                    return Some(ComptimeVal::Int(0));
                }
                // Rust `div_ceil`: ceiling toward +infinity. Use truncating
                // quotient/remainder, then round up only when the remainder is
                // non-zero and `a`, `b` share a sign (so `a/b` is positive).
                let a128 = a as i128;
                let b128 = b as i128;
                let q = a128 / b128;
                let r = a128 % b128;
                let res = if r == 0 {
                    q
                } else {
                    q + if (a >= 0) == (b >= 0) { 1 } else { 0 }
                };
                if res < i64::MIN as i128 || res > i64::MAX as i128 {
                    return Some(ComptimeVal::Int(0));
                }
                Some(ComptimeVal::Int(res as i64))
            }
            StdFn::ModPow => {
                let (base, mut exp, m) = (i(0)? as i128, i(1)?, i(2)? as i128);
                if m <= 0 || exp < 0 {
                    return Some(ComptimeVal::Int(0));
                }
                let mut res = 1i128 % m;
                let mut b = base.rem_euclid(m);
                while exp > 0 {
                    eval_charge_work(budget, 1)?;
                    if exp & 1 == 1 {
                        res = (res * b) % m;
                    }
                    b = (b * b) % m;
                    exp >>= 1;
                }
                Some(ComptimeVal::Int(res as i64))
            }
            StdFn::Fib => {
                let n = i(0)?;
                if n <= 0 {
                    return Some(ComptimeVal::Int(0));
                }
                // Fast doubling preserves wrapping-i64 semantics while taking
                // at most 63 steps even for adversarial i64::MAX input.
                let (mut a,mut b)=(0i64,1i64);
                for bit in (0..63).rev() {
                    eval_charge_work(budget, 1)?;
                    let c=a.wrapping_mul(b.wrapping_mul(2).wrapping_sub(a));
                    let d=a.wrapping_mul(a).wrapping_add(b.wrapping_mul(b));
                    if (n>>bit)&1==0 { a=c;b=d; } else { a=d;b=c.wrapping_add(d); }
                }
                Some(ComptimeVal::Int(a))
            }
            StdFn::Factorial => {
                let n = i(0)?;
                if n <= 1 {
                    return Some(ComptimeVal::Int(1));
                }
                let mut acc = 1i64;
                for k in 2..=n.min(20) {
                    eval_charge_work(budget, 1)?;
                    acc = acc.wrapping_mul(k);
                }
                Some(ComptimeVal::Int(acc))
            }
            StdFn::Binom => {
                let (n, k) = (i(0)?, i(1)?);
                if k < 0 || k > n {
                    return Some(ComptimeVal::Int(0));
                }
                let k = k.min(n - k);
                if k>4096 { return None; }
                let mut res: i128 = 1;
                for j in 0..k {
                    eval_charge_work(budget, 1)?;
                    res = res.checked_mul((n-j) as i128)? / (j+1) as i128;
                }
                Some(ComptimeVal::Int(res as i64))
            }
            StdFn::IsPrime => {
                let n = i(0)?;
                if n < 2 {
                    return Some(ComptimeVal::Bool(false));
                }
                if n == 2 || n == 3 {
                    return Some(ComptimeVal::Bool(true));
                }
                if n % 2 == 0 || n % 3 == 0 {
                    return Some(ComptimeVal::Bool(false));
                }
                let mut d = 5i64;
                let mut steps = 100_000usize;
                while (d as i128) * (d as i128) <= n as i128 {
                    steps = steps.checked_sub(1)?;
                    eval_charge_work(budget, 1)?;
                    if n % d == 0 || n % (d + 2) == 0 {
                        return Some(ComptimeVal::Bool(false));
                    }
                    d += 6;
                }
                Some(ComptimeVal::Bool(true))
            }
            StdFn::SinFixed => {
                // Deterministic Bhaskara / integer polynomial approximation for milliradians!
                let deg = i(0)?.rem_euclid(360);
                let sign = if deg >= 180 { -1i64 } else { 1i64 };
                let x = if deg >= 180 { deg - 180 } else { deg };
                // Bhaskara I's formula: sin(x°) ≈ 4x(180 - x) / (40500 - x(180 - x))
                let p = x * (180 - x);
                let val = (4_000_000 * p) / (40500 - p);
                Some(ComptimeVal::Int(sign * val))
            }
            StdFn::CosFixed => {
                let deg = (i(0)?.rem_euclid(360) + 90).rem_euclid(360);
                let sign = if deg >= 180 { -1i64 } else { 1i64 };
                let x = if deg >= 180 { deg - 180 } else { deg };
                let p = x * (180 - x);
                let val = (4_000_000 * p) / (40500 - p);
                Some(ComptimeVal::Int(sign * val))
            }
            StdFn::Lerp => {
                // lerp(a, b, t_permille) where t in 0..1000
                let (a, b, t) = (i(0)?, i(1)?, i(2)?);
                Some(ComptimeVal::Int((a as i128 + (b as i128-a as i128).checked_mul(t as i128)?/1000) as i64))
            }
            StdFn::WrappingAdd => Some(ComptimeVal::Int(i(0)?.wrapping_add(i(1)?))),
            StdFn::WrappingMul => Some(ComptimeVal::Int(i(0)?.wrapping_mul(i(1)?))),
            StdFn::SaturatingAdd => Some(ComptimeVal::Int(i(0)?.saturating_add(i(1)?))),
            StdFn::SaturatingSub => Some(ComptimeVal::Int(i(0)?.saturating_sub(i(1)?))),
            StdFn::MulHi64 => Some(ComptimeVal::Int(
                (((i(0)? as i128) * (i(1)? as i128)) >> 64) as i64,
            )),
            StdFn::UMulHi64 => Some(ComptimeVal::Int(
                ((((i(0)? as u64) as u128) * ((i(1)? as u64) as u128)) >> 64) as i64,
            )),

            // Bits
            StdFn::Popcnt => Some(ComptimeVal::Int((i(0)? as u64).count_ones() as i64)),
            StdFn::Clz => Some(ComptimeVal::Int((i(0)? as u64).leading_zeros() as i64)),
            StdFn::Ctz => Some(ComptimeVal::Int((i(0)? as u64).trailing_zeros() as i64)),
            StdFn::Bswap => Some(ComptimeVal::Int((i(0)? as u64).swap_bytes() as i64)),
            StdFn::Rotl => Some(ComptimeVal::Int(
                (i(0)? as u64).rotate_left(i(1)? as u32) as i64,
            )),
            StdFn::Rotr => Some(ComptimeVal::Int(
                (i(0)? as u64).rotate_right(i(1)? as u32) as i64,
            )),
            StdFn::BitGet => Some(ComptimeVal::Int(((i(0)? as u64 >> (i(1)? & 63)) & 1) as i64)),
            StdFn::BitSet => Some(ComptimeVal::Int(
                ((i(0)? as u64) | (1u64 << (i(1)? & 63))) as i64,
            )),
            StdFn::BitClear => Some(ComptimeVal::Int(
                ((i(0)? as u64) & !(1u64 << (i(1)? & 63))) as i64,
            )),
            StdFn::BitToggle => Some(ComptimeVal::Int(
                ((i(0)? as u64) ^ (1u64 << (i(1)? & 63))) as i64,
            )),
            StdFn::ReverseBits => Some(ComptimeVal::Int((i(0)? as u64).reverse_bits() as i64)),
            StdFn::Parity => Some(ComptimeVal::Int(((i(0)? as u64).count_ones() & 1) as i64)),
            StdFn::IsPowerOfTwo => {
                let v = i(0)?;
                Some(ComptimeVal::Bool(v > 0 && (v as u64).is_power_of_two()))
            }
            StdFn::NextPow2 => {
                let v = i(0)?;
                if v <= 1 {
                    Some(ComptimeVal::Int(1))
                } else {
                    Some(ComptimeVal::Int((v as u64).next_power_of_two() as i64))
                }
            }
            StdFn::PackU32 => {
                let (lo, hi) = (i(0)? as u64 & 0xFFFF_FFFF, i(1)? as u64 & 0xFFFF_FFFF);
                Some(ComptimeVal::Int((lo | (hi << 32)) as i64))
            }
            StdFn::UnpackLo => Some(ComptimeVal::Int((i(0)? as u64 & 0xFFFF_FFFF) as i64)),
            StdFn::UnpackHi => Some(ComptimeVal::Int(((i(0)? as u64) >> 32) as i64)),

            // Arrays & Strings
            StdFn::Len => match args.first()? {
                ComptimeVal::Array(a) => Some(ComptimeVal::Int(a.len() as i64)),
                ComptimeVal::Str(st) => Some(ComptimeVal::Int(st.len() as i64)),
                _ => None,
            },
            StdFn::GetOr => match args.first()? {
                ComptimeVal::Array(a) => {
                    let idx = i(1)?;
                    if idx >= 0 && (idx as usize) < a.len() {
                        let value = &a[idx as usize];
                        eval_charge_clone(budget, value)?;
                        Some(value.clone())
                    } else if let Some(value) = args.get(2) {
                        eval_charge_clone(budget, value)?;
                        Some(value.clone())
                    } else {
                        None
                    }
                }
                _ => None,
            },
            StdFn::ArraySum => match args.first()? {
                ComptimeVal::Array(a) => {
                    let mut sum = 0i64;
                    for item in a {
                        eval_charge_work(budget, 1)?;
                        if let ComptimeVal::Int(v) = item {
                            sum = sum.wrapping_add(*v);
                        }
                    }
                    Some(ComptimeVal::Int(sum))
                }
                _ => None,
            },
            StdFn::ArrayMin => match args.first()? {
                ComptimeVal::Array(a) => {
                    let mut m = i64::MAX;
                    for item in a {
                        eval_charge_work(budget, 1)?;
                        if let ComptimeVal::Int(v) = item {
                            m = m.min(*v);
                        }
                    }
                    Some(ComptimeVal::Int(m))
                }
                _ => None,
            },
            StdFn::ArrayMax => match args.first()? {
                ComptimeVal::Array(a) => {
                    let mut m = i64::MIN;
                    for item in a {
                        eval_charge_work(budget, 1)?;
                        if let ComptimeVal::Int(v) = item {
                            m = m.max(*v);
                        }
                    }
                    Some(ComptimeVal::Int(m))
                }
                _ => None,
            },
            StdFn::DotProduct => match (args.first()?, args.get(1)?) {
                (ComptimeVal::Array(a), ComptimeVal::Array(b)) => {
                    let mut sum = 0i64;
                    for (x, y) in a.iter().zip(b.iter()) {
                        eval_charge_work(budget, 1)?;
                        if let (ComptimeVal::Int(vx), ComptimeVal::Int(vy)) = (x, y) {
                            sum = sum.wrapping_add(vx.wrapping_mul(*vy));
                        }
                    }
                    Some(ComptimeVal::Int(sum))
                }
                _ => None,
            },
            StdFn::StrLen => Some(ComptimeVal::Int(s(0)?.len() as i64)),
            StdFn::StrEq => Some(ComptimeVal::Bool(s(0)? == s(1)?)),
            StdFn::StrStartsWith => Some(ComptimeVal::Bool(s(0)?.starts_with(s(1)?))),
            StdFn::StrEndsWith => Some(ComptimeVal::Bool(s(0)?.ends_with(s(1)?))),
            StdFn::StrContains => Some(ComptimeVal::Bool(s(0)?.contains(s(1)?))),
            StdFn::StrFind => Some(ComptimeVal::Int(
                s(0)?.find(s(1)?).map(|p| p as i64).unwrap_or(-1),
            )),
            StdFn::StrByteAt => {
                let bytes = s(0)?.as_bytes();
                let idx = i(1)?;
                if idx >= 0 && (idx as usize) < bytes.len() {
                    Some(ComptimeVal::Int(bytes[idx as usize] as i64))
                } else {
                    Some(ComptimeVal::Int(-1))
                }
            }
            StdFn::StrParseInt => Some(ComptimeVal::Int(
                s(0)?.trim().parse::<i64>().unwrap_or(i(1).unwrap_or(0)),
            )),
            StdFn::StrCountByte => {
                let target = i(1)? as u8;
                let cnt = s(0)?.as_bytes().iter().filter(|&&b| b == target).count();
                Some(ComptimeVal::Int(cnt as i64))
            }
            StdFn::StrIsAscii => Some(ComptimeVal::Bool(s(0)?.is_ascii())),

            // Crypto & Hashing
            StdFn::Fnv1a64 => {
                let mut hash: u64 = 0xcbf29ce484222325;
                match args.first()? {
                    ComptimeVal::Str(text) => {
                        for &b in text.as_bytes() {
                            hash ^= b as u64;
                            hash = hash.wrapping_mul(0x100000001b3);
                        }
                    }
                    ComptimeVal::Int(v) => {
                        for b in (*v as u64).to_le_bytes() {
                            hash ^= b as u64;
                            hash = hash.wrapping_mul(0x100000001b3);
                        }
                    }
                    _ => return None,
                }
                Some(ComptimeVal::Int(hash as i64))
            }
            StdFn::Wyhash64 | StdFn::Splitmix64 | StdFn::RandNext => {
                let mut z = (i(0)? as u64).wrapping_add(0x9e3779b97f4a7c15);
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
                z = z ^ (z >> 31);
                Some(ComptimeVal::Int(z as i64))
            }
            StdFn::SiphashRound => {
                let (mut v0, mut v1) = (i(0)? as u64, i(1)? as u64);
                v0 = v0.wrapping_add(v1);
                v1 = v1.rotate_left(13) ^ v0;
                v0 = v0.rotate_left(32);
                Some(ComptimeVal::Int((v0 ^ v1) as i64))
            }
            StdFn::Crc32Int => {
                let input = i(0)?;
                let mut crc: u32 = 0xFFFF_FFFF;
                // Eight input bytes, each with eight bitwise rounds.
                eval_charge_work(budget, 64)?;
                for b in (input as u64).to_le_bytes() {
                    crc ^= b as u32;
                    for _ in 0..8 {
                        let mask = (crc & 1).wrapping_neg();
                        crc = (crc >> 1) ^ (0xEDB88320 & mask);
                    }
                }
                Some(ComptimeVal::Int((!crc) as u64 as i64))
            }
            StdFn::Crc32c => {
                let bytes = s(0)?.as_bytes();
                let Some(rounds) = bytes.len().checked_mul(8) else {
                    eval_record_error(
                        budget,
                        BudgetError::overflow("CRC-32C work count overflow"),
                    );
                    return None;
                };
                eval_charge_work(budget, rounds)?;
                let mut crc: u32 = 0xFFFF_FFFF;
                for &b in bytes {
                    crc ^= u32::from(b);
                    for _ in 0..8 {
                        let mask = (crc & 1).wrapping_neg();
                        crc = (crc >> 1) ^ (0x82F63B78 & mask);
                    }
                }
                Some(ComptimeVal::Int((!crc) as u64 as i64))
            }
            StdFn::ChaChaQuarter => {
                let (mut a, b, mut c) = (i(0)? as u32, i(1)? as u32, i(2)? as u32);
                a = a.wrapping_add(b);
                c ^= a;
                c = c.rotate_left(16);
                Some(ComptimeVal::Int(((a as u64) | ((c as u64) << 32)) as i64))
            }
            StdFn::ConstantTimeEq => Some(ComptimeVal::Bool(i(0)? == i(1)?)),
            StdFn::XorCipher64 => Some(ComptimeVal::Int(i(0)? ^ i(1)?)),
            StdFn::RandRange => {
                let (seed, lo, hi) = (i(0)? as u64, i(1)?, i(2)?);
                if hi <= lo {
                    return Some(ComptimeVal::Int(lo));
                }
                let mut z = seed.wrapping_add(0x9e3779b97f4a7c15);
                z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
                z ^= z >> 31;
                let span = (hi as i128 - lo as i128 + 1) as u128;
                let offset = ((z as u128) % span) as i128;
                Some(ComptimeVal::Int((lo as i128 + offset) as i64))
            }
            StdFn::HexNibble => {
                let nib = (i(0)? & 0xF) as u8;
                let ch = if nib < 10 { b'0' + nib } else { b'A' + (nib - 10) };
                Some(ComptimeVal::Int(ch as i64))
            }
            StdFn::Base64EncodedLen => {
                let n = i(0)?.max(0);
                Some(ComptimeVal::Int((((n as i128 + 2) / 3) * 4) as i64))
            }
            StdFn::Fma => {
                let f = |idx: usize| match args.get(idx)? {
                    ComptimeVal::FloatBits(b) => Some(f64::from_bits(*b)),
                    ComptimeVal::Int(v) => Some(*v as f64),
                    _ => None,
                };
                Some(ComptimeVal::FloatBits(f(0)?.mul_add(f(1)?, f(2)?).to_bits()))
            }
            StdFn::Fsqrt => {
                let fv = match args.first()? {
                    ComptimeVal::FloatBits(b) => f64::from_bits(*b),
                    ComptimeVal::Int(v) => *v as f64,
                    _ => return None,
                };
                Some(ComptimeVal::FloatBits(fv.sqrt().to_bits()))
            }
            StdFn::RsqrtFast => {
                let fv = match args.first()? {
                    ComptimeVal::FloatBits(b) => f64::from_bits(*b),
                    ComptimeVal::Int(v) => *v as f64,
                    _ => return None,
                };
                Some(ComptimeVal::FloatBits((1.0/fv.sqrt()).to_bits()))
            }
            StdFn::FloatToBits => match args.first()? {
                ComptimeVal::FloatBits(b) => Some(ComptimeVal::Int(*b as i64)),
                _ => None,
            },
            StdFn::BitsToFloat => Some(ComptimeVal::FloatBits(i(0)? as u64)),
            StdFn::IntToFloat => Some(ComptimeVal::FloatBits((i(0)? as f64).to_bits())),
            StdFn::FloatToInt => match args.first()? {
                ComptimeVal::FloatBits(b) => Some(ComptimeVal::Int(f64::from_bits(*b) as i64)),
                _ => None,
            },
            StdFn::SwissMatchMask => {
                // 8-byte SWAR SwissTable H2 control-byte probe!
                let ctrl = i(0)? as u64;
                let tag = (i(1)? as u64) & 0x7F;
                let broadcast = tag.wrapping_mul(0x0101_0101_0101_0101);
                let x = ctrl ^ broadcast;
                // Zero-byte detection (`((x - 0x0101...) & ~x & 0x8080...)`) packed to 8-bit mask!
                let high_bits = x.wrapping_sub(0x0101_0101_0101_0101) & (!x) & 0x8080_8080_8080_8080;
                let mut mask = 0i64;
                for lane in 0..8 {
                    if ((high_bits >> (lane * 8 + 7)) & 1) == 1 {
                        mask |= 1 << lane;
                    }
                }
                Some(ComptimeVal::Int(mask))
            }
            StdFn::Utf8IsValid => Some(ComptimeVal::Bool(std::str::from_utf8(s(0)?.as_bytes()).is_ok())),
            StdFn::StrParseFloat => {
                let fv = crate::lexer::eisel_lemire_or_std_parse_f64(s(0)?.trim()).unwrap_or(0.0);
                Some(ComptimeVal::FloatBits(fv.to_bits()))
            }
            StdFn::Fabs | StdFn::Ffloor | StdFn::Fceil | StdFn::Ftrunc | StdFn::Fround => {
                let fv = match args.first()? {
                    ComptimeVal::FloatBits(b) => f64::from_bits(*b),
                    ComptimeVal::Int(v) => *v as f64,
                    _ => return None,
                };
                let bits=if *self==StdFn::Fabs{fv.to_bits()&0x7fff_ffff_ffff_ffff}else{crate::fp_policy::round(fv.to_bits(),*self)};
                Some(ComptimeVal::FloatBits(bits))
            }
            StdFn::Fmin | StdFn::Fmax | StdFn::Copysign => {
                let f = |idx: usize| match args.get(idx)? {
                    ComptimeVal::FloatBits(b) => Some(f64::from_bits(*b)),
                    ComptimeVal::Int(v) => Some(*v as f64),
                    _ => None,
                };
                let (a, b) = (f(0)?, f(1)?);
                let out = match self {
                    StdFn::Fmin => f64::from_bits(crate::fp_policy::minmax(a.to_bits(),b.to_bits(),true)),
                    StdFn::Fmax => f64::from_bits(crate::fp_policy::minmax(a.to_bits(),b.to_bits(),false)),
                    _ => a.copysign(b),
                };
                Some(ComptimeVal::FloatBits(out.to_bits()))
            }
            StdFn::StrSlice => {
                let bytes = s(0)?.as_bytes();
                let len = bytes.len() as i64;
                let st = i(1)?.clamp(0, len) as usize;
                let en = i(2)?.clamp(st as i64, len) as usize;
                let output_len = match lossy_utf8_output_len(&bytes[st..en]) {
                    Some(len) => len,
                    None => {
                        eval_record_error(
                            budget,
                            BudgetError::overflow("lossy UTF-8 output length overflow"),
                        );
                        return None;
                    }
                };
                eval_charge_allocation_bytes(budget, output_len)?;
                let sub = String::from_utf8_lossy(&bytes[st..en]).into_owned();
                Some(ComptimeVal::Str(sub))
            }
            StdFn::StrTrim => {
                let trimmed = s(0)?.trim_ascii();
                eval_charge_allocation_bytes(budget, trimmed.len())?;
                Some(ComptimeVal::Str(trimmed.to_string()))
            },
            StdFn::StrEqIgnoreCase => {
                Some(ComptimeVal::Bool(s(0)?.eq_ignore_ascii_case(s(1)?)))
            }
            StdFn::StrHash64 => {
                let mut h: u64 = 0xcbf29ce484222325;
                for &b in s(0)?.as_bytes() {
                    h ^= u64::from(b);
                    h = h.wrapping_mul(0x100000001b3);
                }
                Some(ComptimeVal::Int(h as i64))
            }
            _ => None,
        }
    }
}

/// Exact owned length of `String::from_utf8_lossy`, without constructing the
/// lossy string.  An incomplete trailing sequence is replaced once, while an
/// invalid sequence with a known error length is replaced once per error.
fn lossy_utf8_output_len(mut input: &[u8]) -> Option<usize> {
    let mut total = 0usize;
    while !input.is_empty() {
        match std::str::from_utf8(input) {
            Ok(valid) => {
                total = total.checked_add(valid.len())?;
                return Some(total);
            }
            Err(error) => {
                let valid_up_to = error.valid_up_to();
                total = total.checked_add(valid_up_to)?;
                let invalid_len = error.error_len().unwrap_or(input.len() - valid_up_to);
                if invalid_len == 0 {
                    return None;
                }
                total = total.checked_add('\u{fffd}'.len_utf8())?;
                let consumed = valid_up_to.checked_add(invalid_len)?;
                input = &input[consumed..];
            }
        }
    }
    Some(total)
}

fn eval_record_error(budget: Option<&InvocationBudget>, error: BudgetError) -> Option<()> {
    if let Some(budget) = budget {
        budget.record_failure(error);
    }
    None
}

fn eval_charge_work(budget: Option<&InvocationBudget>, amount: usize) -> Option<()> {
    let result = match budget {
        Some(budget) => budget.charge_ctfe_work(amount),
        None => Ok(()),
    };
    match result {
        Ok(()) => Some(()),
        Err(error) => eval_record_error(budget, error),
    }
}

fn eval_charge_allocation(
    budget: Option<&InvocationBudget>,
    elements: usize,
    element_bytes: usize,
) -> Option<()> {
    let result = match budget {
        Some(budget) => budget.charge_allocation(elements, element_bytes),
        None => Ok(()),
    };
    match result {
        Ok(()) => Some(()),
        Err(error) => eval_record_error(budget, error),
    }
}

fn eval_charge_allocation_bytes(
    budget: Option<&InvocationBudget>,
    amount: usize,
) -> Option<()> {
    let result = match budget {
        Some(budget) => budget.charge_allocation_bytes(amount),
        None => Ok(()),
    };
    match result {
        Ok(()) => Some(()),
        Err(error) => eval_record_error(budget, error),
    }
}

/// Charge a complete owned clone, including its iterative measurement
/// worklist, before calling Rust's recursive `Clone` implementation.
fn eval_charge_clone(
    budget: Option<&InvocationBudget>,
    value: &ComptimeVal,
) -> Option<()> {
    let Some(budget) = budget else { return Some(()); };
    let size = match value.checked_allocation_size(budget) {
        Ok(size) => size,
        Err(error) => return eval_record_error(Some(budget), error),
    };
    eval_charge_allocation_bytes(Some(budget), size)
}

/// Reserve scanner storage only after charging its growth.  The legacy path
/// still uses the same checked reservation, but without invocation accounting.
fn eval_reserve_vec<T>(
    values: &mut Vec<T>,
    additional: usize,
    budget: Option<&InvocationBudget>,
) -> Option<()> {
    let needed = match values.len().checked_add(additional) {
        Some(needed) => needed,
        None => {
            return eval_record_error(
                budget,
                BudgetError::overflow("comptime input worklist length overflow"),
            )
        }
    };
    let grow = needed.saturating_sub(values.capacity());
    if grow != 0 && eval_charge_allocation(budget, grow, std::mem::size_of::<T>()).is_none() {
        return None;
    }
    if values.try_reserve_exact(additional).is_err() {
        return eval_record_error(
            budget,
            BudgetError::allocation_failed("cannot reserve comptime input worklist"),
        );
    }
    Some(())
}

/// Bound all input-driven scans and recursive clones before entering a fold.
/// Limits apply to this intrinsic call, not total compiler allocations.  When
/// an invocation budget is supplied, every worklist growth and input work unit
/// is charged as it is encountered.
fn bounded_comptime_inputs_impl(
    args: &[ComptimeVal],
    budget: Option<&InvocationBudget>,
) -> bool {
    let mut nodes = 100_000usize;
    let mut bytes = 1024 * 1024usize;
    if args.len() > nodes {
        return false;
    }
    // Common scalar/string folds do not need a heap worklist.  Charge their
    // input scan as evaluator work without introducing a temporary allocation.
    if args.iter().all(|v| !matches!(v, ComptimeVal::Array(_) | ComptimeVal::Struct(_, _))) {
        for value in args {
            if eval_charge_work(budget, 1).is_none() {
                return false;
            }
            if let ComptimeVal::Str(text) = value {
                let Some(next) = bytes.checked_sub(text.len()) else { return false; };
                bytes = next;
                if eval_charge_work(budget, text.len()).is_none() {
                    return false;
                }
            }
        }
        return true;
    }

    let mut pending: Vec<(&ComptimeVal, usize)> = Vec::new();
    if eval_reserve_vec(&mut pending, args.len(), budget).is_none() {
        return false;
    }
    pending.extend(args.iter().map(|value| (value, 0usize)));
    while let Some((value, depth)) = pending.pop() {
        if depth > 64 || nodes == 0 {
            return false;
        }
        nodes -= 1;
        if eval_charge_work(budget, 1).is_none() {
            return false;
        }
        match value {
            ComptimeVal::Str(text) => {
                let Some(next) = bytes.checked_sub(text.len()) else { return false; };
                bytes = next;
                if eval_charge_work(budget, text.len()).is_none() {
                    return false;
                }
            }
            ComptimeVal::Array(items) => {
                if items.len() > nodes.saturating_sub(pending.len()) {
                    return false;
                }
                let next_depth = match depth.checked_add(1) {
                    Some(depth) => depth,
                    None => return false,
                };
                if eval_reserve_vec(&mut pending, items.len(), budget).is_none() {
                    return false;
                }
                pending.extend(items.iter().map(|value| (value, next_depth)));
            }
            ComptimeVal::Struct(name, fields) => {
                let Some(next) = bytes.checked_sub(name.len()) else { return false; };
                bytes = next;
                if eval_charge_work(budget, name.len()).is_none() {
                    return false;
                }
                if fields.len() > nodes.saturating_sub(pending.len()) {
                    return false;
                }
                // Scan and charge every field name before growing the
                // worklist, so a late hostile name cannot follow an uncharged
                // allocation or an ordinary fallback.
                for (field_name, _) in fields.iter() {
                    let Some(next) = bytes.checked_sub(field_name.len()) else { return false; };
                    bytes = next;
                    if eval_charge_work(budget, field_name.len()).is_none() {
                        return false;
                    }
                }
                let next_depth = match depth.checked_add(1) {
                    Some(depth) => depth,
                    None => return false,
                };
                if eval_reserve_vec(&mut pending, fields.len(), budget).is_none() {
                    return false;
                }
                for (_, value) in fields.iter() {
                    pending.push((value, next_depth));
                }
            }
            ComptimeVal::Int(_)
            | ComptimeVal::FloatBits(_)
            | ComptimeVal::Bool(_)
            | ComptimeVal::Void => {}
        }
    }
    true
}
