"""Stage-1 design decisions for x86-64 UAPI calls lacking a direct facade.

A decision is not an implementation or a guarantee that a proposal is safe.
The second element describes the contract that must be designed first. Lists
are explicit to prevent newly added syscall names from inheriting a decision.
"""

GROUPS = [
    ('P', 'FD lifecycle: dup/pipe with linear owners, CLOEXEC and rollback', '''
DUP DUP3 PIPE
'''),
    ('P', 'File I/O: bounded slices, offsets, partial progress and EINTR policy', '''
COPY_FILE_RANGE FADVISE64 FALLOCATE FDATASYNC FSYNC PREAD64 PREADV PREADV2 PWRITE64 PWRITEV PWRITEV2 READAHEAD READV WRITEV SENDFILE SPLICE TEE VMSPLICE SYNC_FILE_RANGE
'''),
    ('P', 'Paths and metadata: byte paths, dirfd ownership and typed flags/records', '''
ACCESS FACCESSAT FACCESSAT2 FCHMOD FCHMODAT FCHOWN FCHOWNAT FSTATFS FUTIMESAT GETCWD LCHOWN LSTAT MKDIRAT OPENAT2 STAT STATFS STATX TRUNCATE UTIME UTIMENSAT UTIMES
'''),
    ('P', 'Filesystem attributes: bounded byte buffers, capability and flags policy', '''
GETXATTR LGETXATTR LISTXATTR LLISTXATTR LREMOVEXATTR LSETXATTR REMOVEXATTR SETXATTR
'''),
    ('P', 'FD notifications/locking: linear owner, event record parser and cleanup', '''
FLOCK
'''),
    ('P', 'Event/epoll readiness: owned descriptor, typed interest, timeout and EINTR', '''
EPOLL_CREATE1 EPOLL_CTL EPOLL_PWAIT EPOLL_PWAIT2 EPOLL_WAIT
'''),
    ('P', 'Connected/addressed sockets: typed family/address, short I/O and close state', '''
RECVMMSG RECVMSG SENDMMSG SENDMSG
'''),
    ('P', 'Clocks and waiting: typed clock/time range and interruption semantics', '''
CLOCK_GETRES CLOCK_NANOSLEEP NANOSLEEP TIMERFD_CREATE TIMERFD_GETTIME TIMERFD_SETTIME
'''),
    ('P', 'Process identity/resources: typed PID/UID/GID and checked kernel errors', '''
GETEGID GETEUID GETGID GETGROUPS GETPGID GETPGRP GETPPID GETPRIORITY GETRESGID GETRESUID GETRLIMIT GETRUSAGE GETSID GETTID GETUID PRLIMIT64 SETPGID SETPRIORITY SETRLIMIT SETSID
'''),
    ('P', 'System information: bounded initialized output and typed records', '''
GETCPU GETRANDOM SYSINFO TIMES UNAME
'''),
    ('P', 'Memory/IPC: linear owner, layout, sharing and synchronization contract', '''
FUTEX FUTEX_WAITV MEMBARRIER MINCORE MSYNC
'''),
    ('P', 'Child lifecycle: owned child, exec failure, reap and cancellation contract', '''
EXECVEAT WAITID PIDFD_GETFD
'''),
    ('P', 'Memory mapping extension: typed owner, ranges and kernel error transitions', '''
MLOCK MLOCK2 MUNLOCK
'''),
    ('P', 'Descriptor limits and persistence: explicit ownership, blocking and OS errors', '''
SYNCFS
'''),
    ('P', 'Signal operations: typed masks/process identity and async-signal safety', '''
RT_SIGPENDING RT_SIGPROCMASK RT_SIGQUEUEINFO RT_SIGSUSPEND RT_SIGTIMEDWAIT RT_TGSIGQUEUEINFO TGKILL SIGNALFD4
'''),
    ('P', 'Scheduler priority/affinity: typed policies, bounded CPU sets and permission errors', '''
SCHED_GETATTR SCHED_GETPARAM SCHED_GETSCHEDULER SCHED_GET_PRIORITY_MAX SCHED_GET_PRIORITY_MIN SCHED_RR_GET_INTERVAL SCHED_SETAFFINITY SCHED_SETATTR SCHED_SETPARAM SCHED_SETSCHEDULER SCHED_YIELD
'''),
    ('D', 'Limited higher-level alternative exists; no general raw variant', '''
ACCEPT CREAT EVENTFD GETDENTS LINK OPEN POLL READLINK RENAMEAT RMDIR SELECT SYMLINK UNLINK
'''),
    ('D', 'Legacy or obsolete ABI; no new general wrapper (prefer maintained replacement)', '''
AFS_SYSCALL CREATE_MODULE EPOLL_CTL_OLD EPOLL_WAIT_OLD GETPMSG GET_KERNEL_SYMS GET_THREAD_AREA NFSSERVCTL EPOLL_CREATE INOTIFY_INIT SIGNALFD PUTPMSG QUERY_MODULE SECURITY SET_THREAD_AREA SYSFS TUXCALL USELIB USTAT VSERVER
'''),
    ('D', 'Privileged, global or security-sensitive state: no general wrapper in current scope', '''
ACCT ADD_KEY ADJTIMEX ARCH_PRCTL CAPSET CHDIR CHOWN CHROOT CLOCK_ADJTIME CLOCK_SETTIME FCHDIR FANOTIFY_INIT FANOTIFY_MARK FSCONFIG FSMOUNT FSOPEN FSPICK GET_MEMPOLICY IOPERM IOPL IOPRIO_SET KEXEC_FILE_LOAD KEXEC_LOAD KEYCTL LANDLOCK_ADD_RULE LANDLOCK_CREATE_RULESET LANDLOCK_RESTRICT_SELF LOOKUP_DCOOKIE MBIND MEMFD_SECRET MIGRATE_PAGES MKNOD MKNODAT MLOCKALL MODIFY_LDT MOUNT_SETATTR MOVE_MOUNT MOVE_PAGES MUNLOCKALL NAME_TO_HANDLE_AT OPEN_BY_HANDLE_AT OPEN_TREE PERSONALITY PRCTL PROCESS_MADVISE PROCESS_MRELEASE PROCESS_VM_READV PROCESS_VM_WRITEV QUOTACTL QUOTACTL_FD REBOOT REQUEST_KEY SECCOMP SETDOMAINNAME SETFSGID SETFSUID SETGID SETGROUPS SETHOSTNAME SETREGID SETRESGID SETRESUID SETREUID SETTIMEOFDAY SETUID SET_MEMPOLICY SET_MEMPOLICY_HOME_NODE SWAPOFF SWAPON SYSLOG UMASK USERFAULTFD VHANGUP
'''),
    ('D', 'Legacy kernel AIO needs a separate asynchronous lifetime and cancellation design', '''
IO_CANCEL IO_DESTROY IO_GETEVENTS IO_PGETEVENTS IO_SETUP IO_SUBMIT
'''),
    ('D', 'Raw fork/clone/VM/thread state cannot satisfy current ownership and memory contracts', '''
BRK CLONE CLONE3 GET_ROBUST_LIST MREMAP PKEY_ALLOC PKEY_FREE PKEY_MPROTECT REMAP_FILE_PAGES RSEQ SET_ROBUST_LIST SET_TID_ADDRESS VFORK
'''),
    ('D', 'POSIX or SysV IPC requires separate lifecycle, limits and shared-memory design', '''
MQ_GETSETATTR MQ_NOTIFY MQ_OPEN MQ_TIMEDRECEIVE MQ_TIMEDSEND MQ_UNLINK MSGCTL MSGGET MSGRCV MSGSND SEMCTL SEMGET SEMOP SEMTIMEDOP SHMAT SHMCTL SHMDT SHMGET
'''),
    ('D', 'Process-wide signal/clock state or callback ABI not safely modeled', '''
ALARM GETITIMER PAUSE RT_SIGACTION RT_SIGRETURN SETITIMER SIGALTSTACK TIMER_CREATE TIMER_DELETE TIMER_GETOVERRUN TIMER_GETTIME TIMER_SETTIME
'''),
    ('D', 'Legacy time interface: prefer typed clock and wait operations', '''
GETTIMEOFDAY TIME
'''),
    ('D', 'Kernel-internal restart protocol, not a general application API', '''
RESTART_SYSCALL
'''),
    ('D', 'System-wide filesystem operation: no general wrapper in current scope', '''
SYNC
'''),
    ('D', 'Thread exit or thread-directed legacy signal lacks a safe thread lifecycle contract', '''
EXIT TKILL
'''),
    ('P', 'Capability query: typed kernel-versioned records and explicit permission contract', '''
CAPGET
'''),
    ('D', 'Process identity comparison requires permissions and cross-process ownership design', '''
KCMP
'''),
    ('P', 'Priority query: typed target and permission/error contract', '''
IOPRIO_GET
'''),
    ('P', 'Readiness: bounded descriptor sets, signal-mask and timeout ownership', '''
PSELECT6
'''),
]


def decisions():
    result = {}
    for status, description, names in GROUPS:
        for name in names.split():
            if name in result:
                raise ValueError(f'duplicate decision for {name}')
            result[name] = (status, description)
    return result

# Important per-call distinctions; alternatives are narrower, not equivalence.
DETAILS = {
    'ACCEPT': 'std.os.socket_accept uses accept4 with CLOEXEC; no peer sockaddr output',
    'CREAT': 'std.os.open_bytes(CreateTruncate) uses openat; modes are restricted',
    'EVENTFD': 'std.os.eventfd_open uses eventfd2 with CLOEXEC; blocking and nonblocking modes',
    'GETDENTS': 'std.os.read_dir uses getdents64 and returns x86-64 ABI bytes',
    'OPEN': 'std.os.open_bytes uses openat with a closed OpenMode set',
    'POLL': 'std.os.poll_one/poll_many use ppoll; at most 64 descriptors',
    'RENAMEAT': 'std.fs.rename provides a path-based subset, not arbitrary dirfds',
    'RMDIR': 'std.fs.remove supports directory removal via unlinkat',
    'SELECT': 'std.os.poll_many is a bounded readiness alternative, not select semantics',
    'UNLINK': 'std.fs.remove uses unlinkat for the checked path subset',
    'LINK': 'std.os.link_bytes/linkat_bytes provide the checked path subset via linkat with AT_FDCWD; no direct link syscall',
    'SYMLINK': 'std.os.symlink_bytes/symlinkat_bytes provide the checked path subset via symlinkat with AT_FDCWD; no direct symlink syscall',
    'READLINK': 'std.os.readlink_bytes/readlinkat_bytes provide the checked path subset via readlinkat with AT_FDCWD; no direct readlink syscall',
    'STAT': 'Propose typed following-path metadata; std.fs.lstat and fstat cover other cases only',
    'LSTAT': 'std.fs.lstat exists via newfstatat; no direct lstat syscall wrapper',
    'MKDIRAT': 'std.fs.mkdir exists for path/mode; no arbitrary dirfd',
    'FUTIMESAT': 'Propose typed timestamps/dirfd; consider utimensat semantics',
    'TRUNCATE': 'std.os.truncate handles borrowed FD, not path-based truncate',
    'FCHMOD': 'std.fs.chmod handles path, not owned FD semantics',
    'EPOLL_CREATE': 'No wrapper; prefer future CLOEXEC epoll_create1 design',
    'INOTIFY_INIT': 'std.os.inotify_open uses inotify_init1 with CLOEXEC and NONBLOCK',
    'SIGNALFD': 'No wrapper; prefer future CLOEXEC signalfd4 design',
    'IO_SETUP': 'No wrapper: legacy kernel AIO requires separate buffer lifetime and cancellation design',
    'CLOCK_GETRES': 'Propose typed clock resolution; current std.os.clock_gettime exposes only monotonic/boottime',
    'PIDFD_GETFD': 'std.os.pidfd_open/send_signal exist; descriptor transfer needs ownership and permission design',
}
