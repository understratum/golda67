#![forbid(unsafe_code)]

use golda::ast::TargetOs;
use golda::std_catalog::find_module;

fn compile_with(target: TargetOs, expected: [i64; 8]) {
    let src = format!(
        "@comptime_assert(std.os.SYS_READ == {})\n\
         @comptime_assert(std.os.SYS_WRITE == {})\n\
         @comptime_assert(std.os.SYS_OPENAT == {})\n\
         @comptime_assert(std.os.SYS_MMAP == {})\n\
         @comptime_assert(std.os.SYS_EXIT_GROUP == {})\n\
         @comptime_assert(std.os.SYS_GETPID == {})\n\
         @comptime_assert(std.os.SYS_KILL == {})\n\
         @comptime_assert(std.os.SYS_PPOLL == {})\n\
         @comptime_assert(std.os.PROT_READ == 1 and std.os.PROT_WRITE == 2)\n\
         @comptime_assert(std.os.O_CLOEXEC == 524288 and std.os.AT_FDCWD == -100 and std.os.AT_SYMLINK_NOFOLLOW == 256 and std.os.AT_REMOVEDIR == 512 and std.os.AT_EACCESS == 512 and std.os.AT_SYMLINK_FOLLOW == 1024 and std.os.AT_NO_AUTOMOUNT == 2048 and std.os.AT_EMPTY_PATH == 4096 and std.os.AT_STATX_SYNC_TYPE == 24576 and std.os.AT_STATX_SYNC_AS_STAT == 0 and std.os.AT_STATX_FORCE_SYNC == 8192 and std.os.AT_STATX_DONT_SYNC == 16384 and std.os.AT_RECURSIVE == 32768)\n\
         @comptime_assert(std.os.SIGCONT == 18 and std.os.SIGSYS == 31)\n\
         @comptime_assert(std.os.CAP_CHOWN == 0 and std.os.CAP_DAC_OVERRIDE == 1 and std.os.CAP_DAC_READ_SEARCH == 2 and std.os.CAP_FOWNER == 3 and std.os.CAP_FSETID == 4 and std.os.CAP_KILL == 5 and std.os.CAP_SETGID == 6 and std.os.CAP_SETUID == 7 and std.os.CAP_SETPCAP == 8 and std.os.CAP_LINUX_IMMUTABLE == 9 and std.os.CAP_NET_BIND_SERVICE == 10 and std.os.CAP_NET_BROADCAST == 11 and std.os.CAP_NET_ADMIN == 12 and std.os.CAP_NET_RAW == 13 and std.os.CAP_IPC_LOCK == 14 and std.os.CAP_IPC_OWNER == 15 and std.os.CAP_SYS_MODULE == 16 and std.os.CAP_SYS_RAWIO == 17 and std.os.CAP_SYS_CHROOT == 18 and std.os.CAP_SYS_PTRACE == 19 and std.os.CAP_SYS_PACCT == 20 and std.os.CAP_SYS_ADMIN == 21 and std.os.CAP_SYS_BOOT == 22 and std.os.CAP_SYS_NICE == 23 and std.os.CAP_SYS_RESOURCE == 24 and std.os.CAP_SYS_TIME == 25 and std.os.CAP_SYS_TTY_CONFIG == 26 and std.os.CAP_MKNOD == 27 and std.os.CAP_LEASE == 28 and std.os.CAP_AUDIT_WRITE == 29 and std.os.CAP_AUDIT_CONTROL == 30 and std.os.CAP_SETFCAP == 31 and std.os.CAP_MAC_OVERRIDE == 32 and std.os.CAP_MAC_ADMIN == 33 and std.os.CAP_SYSLOG == 34 and std.os.CAP_WAKE_ALARM == 35 and std.os.CAP_BLOCK_SUSPEND == 36 and std.os.CAP_AUDIT_READ == 37 and std.os.CAP_PERFMON == 38 and std.os.CAP_BPF == 39 and std.os.CAP_CHECKPOINT_RESTORE == 40 and std.os.CAP_LAST_CAP == 40)\n\
         @comptime_assert(std.os.IN_ACCESS == 1 and std.os.IN_MODIFY == 2 and std.os.IN_ATTRIB == 4 and std.os.IN_CLOSE_WRITE == 8 and std.os.IN_CLOSE_NOWRITE == 16 and std.os.IN_OPEN == 32 and std.os.IN_MOVED_FROM == 64 and std.os.IN_MOVED_TO == 128 and std.os.IN_CREATE == 256 and std.os.IN_DELETE == 512 and std.os.IN_DELETE_SELF == 1024 and std.os.IN_MOVE_SELF == 2048 and std.os.IN_UNMOUNT == 8192 and std.os.IN_Q_OVERFLOW == 16384 and std.os.IN_IGNORED == 32768 and std.os.IN_ONLYDIR == 16777216 and std.os.IN_DONT_FOLLOW == 33554432 and std.os.IN_EXCL_UNLINK == 67108864 and std.os.IN_MASK_CREATE == 268435456 and std.os.IN_MASK_ADD == 536870912 and std.os.IN_ISDIR == 1073741824 and std.os.IN_ONESHOT == 2147483648 and std.os.IN_CLOEXEC == 524288 and std.os.IN_NONBLOCK == 2048 and std.os.IN_CLOSE == 24 and std.os.IN_MOVE == 192 and std.os.IN_ALL_EVENTS == 4095)\n\
         @comptime_assert(std.os.PIDFD_NONBLOCK == 2048)\n\
         @comptime_assert(std.os.MFD_CLOEXEC == 1 and std.os.MFD_ALLOW_SEALING == 2 and std.os.MFD_HUGETLB == 4 and std.os.MFD_HUGE_SHIFT == 26 and std.os.MFD_HUGE_MASK == 63)\n\
         @comptime_assert(std.os.MFD_HUGE_64KB == 1073741824 and std.os.MFD_HUGE_512KB == 1275068416 and std.os.MFD_HUGE_1MB == 1342177280 and std.os.MFD_HUGE_2MB == 1409286144 and std.os.MFD_HUGE_8MB == 1543503872 and std.os.MFD_HUGE_16MB == 1610612736 and std.os.MFD_HUGE_32MB == 1677721600 and std.os.MFD_HUGE_256MB == 1879048192 and std.os.MFD_HUGE_512MB == 1946157056 and std.os.MFD_HUGE_1GB == 2013265920 and std.os.MFD_HUGE_2GB == 2080374784 and std.os.MFD_HUGE_16GB == 2281701376)\n\
         @comptime_assert(std.os.F_SETLEASE == 1024 and std.os.F_GETLEASE == 1025 and std.os.F_NOTIFY == 1026 and std.os.F_CANCELLK == 1029 and std.os.F_DUPFD_CLOEXEC == 1030 and std.os.F_SETPIPE_SZ == 1031 and std.os.F_GETPIPE_SZ == 1032 and std.os.F_ADD_SEALS == 1033 and std.os.F_GET_SEALS == 1034 and std.os.F_GET_RW_HINT == 1035 and std.os.F_SET_RW_HINT == 1036 and std.os.F_GET_FILE_RW_HINT == 1037 and std.os.F_SET_FILE_RW_HINT == 1038 and std.os.F_SEAL_SEAL == 1 and std.os.F_SEAL_SHRINK == 2 and std.os.F_SEAL_GROW == 4 and std.os.F_SEAL_WRITE == 8 and std.os.F_SEAL_FUTURE_WRITE == 16 and std.os.RWH_WRITE_LIFE_NOT_SET == 0 and std.os.RWH_WRITE_LIFE_NONE == 1 and std.os.RWH_WRITE_LIFE_SHORT == 2 and std.os.RWH_WRITE_LIFE_MEDIUM == 3 and std.os.RWH_WRITE_LIFE_LONG == 4 and std.os.RWH_WRITE_LIFE_EXTREME == 5 and std.os.RWF_WRITE_LIFE_NOT_SET == 0 and std.os.DN_ACCESS == 1 and std.os.DN_MODIFY == 2 and std.os.DN_CREATE == 4 and std.os.DN_DELETE == 8 and std.os.DN_RENAME == 16 and std.os.DN_ATTRIB == 32 and std.os.DN_MULTISHOT == 2147483648)\n\
         @comptime_assert(std.os.SECCOMP_MODE_DISABLED == 0 and std.os.SECCOMP_MODE_STRICT == 1 and std.os.SECCOMP_MODE_FILTER == 2 and std.os.SECCOMP_SET_MODE_STRICT == 0 and std.os.SECCOMP_SET_MODE_FILTER == 1 and std.os.SECCOMP_GET_ACTION_AVAIL == 2 and std.os.SECCOMP_GET_NOTIF_SIZES == 3 and std.os.SECCOMP_FILTER_FLAG_NEW_LISTENER == 8 and std.os.SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV == 32)\n\
         @comptime_assert(std.os.SECCOMP_FILTER_FLAG_TSYNC == 1 and std.os.SECCOMP_FILTER_FLAG_LOG == 2 and std.os.SECCOMP_FILTER_FLAG_SPEC_ALLOW == 4 and std.os.SECCOMP_FILTER_FLAG_NEW_LISTENER == 8 and std.os.SECCOMP_FILTER_FLAG_TSYNC_ESRCH == 16 and std.os.SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV == 32 and std.os.SECCOMP_USER_NOTIF_FLAG_CONTINUE == 1 and std.os.SECCOMP_ADDFD_FLAG_SETFD == 1 and std.os.SECCOMP_ADDFD_FLAG_SEND == 2 and std.os.SECCOMP_IOC_MAGIC == 33)\n\
         @comptime_assert(std.os.SECCOMP_RET_KILL_PROCESS == 2147483648 and std.os.SECCOMP_RET_KILL_THREAD == 0 and std.os.SECCOMP_RET_KILL == 0 and std.os.SECCOMP_RET_TRAP == 196608 and std.os.SECCOMP_RET_ERRNO == 327680 and std.os.SECCOMP_RET_USER_NOTIF == 2143289344 and std.os.SECCOMP_RET_TRACE == 2146435072 and std.os.SECCOMP_RET_LOG == 2147221504 and std.os.SECCOMP_RET_ALLOW == 2147418112 and std.os.SECCOMP_RET_ACTION_FULL == 4294901760 and std.os.SECCOMP_RET_ACTION == 2147418112 and std.os.SECCOMP_RET_DATA == 65535 and std.os.SECCOMP_IOC_MAGIC == 33)\n\
         fn main() -> int {{ return 0 }}\n",
        expected[0], expected[1], expected[2], expected[3], expected[4], expected[5], expected[6], expected[7]
    );
    golda::compile_source(&src, target).unwrap_or_else(|error| {
        panic!("Linux syscall catalog failed for {target:?}: {}", error.title)
    });
}

#[test]
fn catalog_contains_the_versioned_syscall_table_and_core_uapi_constants() {
    let os = find_module("os").expect("std.os module exists");
    assert!(os.exported_consts.len() >= 450, "catalogued {} constants", os.exported_consts.len());
    for name in [
        "LINUX_UAPI_VERSION_MAJOR",
        "LINUX_UAPI_VERSION_MINOR",
        "LINUX_UAPI_VERSION_PATCH",
        "LINUX_X86_64_SYSCALL_COUNT",
        "LINUX_GENERIC_64_SYSCALL_COUNT",
        "SYS_READ",
        "SYS_WRITE",
        "SYS_OPENAT",
        "SYS_MMAP",
        "SYS_EXIT_GROUP",
        "SYS_FUTEX_WAITV",
        "SYS_PPOLL",
        "PROT_READ",
        "MAP_PRIVATE",
        "O_CLOEXEC",
        "AT_FDCWD",
        "AT_SYMLINK_NOFOLLOW",
        "AT_REMOVEDIR",
        "AT_EACCESS",
        "AT_SYMLINK_FOLLOW",
        "AT_NO_AUTOMOUNT",
        "AT_EMPTY_PATH",
        "AT_STATX_SYNC_TYPE",
        "AT_STATX_SYNC_AS_STAT",
        "AT_STATX_FORCE_SYNC",
        "AT_STATX_DONT_SYNC",
        "AT_RECURSIVE",
        "EINTR",
        "SIGTERM",
        "SIGHUP",
        "SIGCONT",
        "SIGSYS",
        "CLOCK_MONOTONIC",
        "CLOCK_BOOTTIME",
        "POLLIN",
        "POLLPRI",
        "POLLOUT",
        "POLLERR",
        "POLLHUP",
        "POLLNVAL",
        "AF_INET",
        "SOCK_CLOEXEC",
        "EFD_SEMAPHORE",
        "EFD_NONBLOCK",
        "EFD_CLOEXEC",
        "CAP_CHOWN",
        "CAP_DAC_OVERRIDE",
        "CAP_DAC_READ_SEARCH",
        "CAP_FOWNER",
        "CAP_FSETID",
        "CAP_KILL",
        "CAP_SETGID",
        "CAP_SETUID",
        "CAP_SETPCAP",
        "CAP_LINUX_IMMUTABLE",
        "CAP_NET_BIND_SERVICE",
        "CAP_NET_BROADCAST",
        "CAP_NET_ADMIN",
        "CAP_NET_RAW",
        "CAP_IPC_LOCK",
        "CAP_IPC_OWNER",
        "CAP_SYS_MODULE",
        "CAP_SYS_RAWIO",
        "CAP_SYS_CHROOT",
        "CAP_SYS_PTRACE",
        "CAP_SYS_PACCT",
        "CAP_SYS_ADMIN",
        "CAP_SYS_BOOT",
        "CAP_SYS_NICE",
        "CAP_SYS_RESOURCE",
        "CAP_SYS_TIME",
        "CAP_SYS_TTY_CONFIG",
        "CAP_MKNOD",
        "CAP_LEASE",
        "CAP_AUDIT_WRITE",
        "CAP_AUDIT_CONTROL",
        "CAP_SETFCAP",
        "CAP_MAC_OVERRIDE",
        "CAP_MAC_ADMIN",
        "CAP_SYSLOG",
        "CAP_WAKE_ALARM",
        "CAP_BLOCK_SUSPEND",
        "CAP_AUDIT_READ",
        "CAP_PERFMON",
        "CAP_BPF",
        "CAP_CHECKPOINT_RESTORE",
        "CAP_LAST_CAP",
        "IN_ACCESS",
        "IN_MODIFY",
        "IN_ATTRIB",
        "IN_CLOSE_WRITE",
        "IN_CLOSE_NOWRITE",
        "IN_OPEN",
        "IN_MOVED_FROM",
        "IN_MOVED_TO",
        "IN_CREATE",
        "IN_DELETE",
        "IN_DELETE_SELF",
        "IN_MOVE_SELF",
        "IN_UNMOUNT",
        "IN_Q_OVERFLOW",
        "IN_IGNORED",
        "IN_ONLYDIR",
        "IN_DONT_FOLLOW",
        "IN_EXCL_UNLINK",
        "IN_MASK_CREATE",
        "IN_MASK_ADD",
        "IN_ISDIR",
        "IN_ONESHOT",
        "IN_CLOEXEC",
        "IN_NONBLOCK",
        "IN_CLOSE",
        "IN_MOVE",
        "IN_ALL_EVENTS",
        "PIDFD_NONBLOCK",
        "MFD_CLOEXEC",
        "MFD_ALLOW_SEALING",
        "MFD_HUGETLB",
        "MFD_HUGE_SHIFT",
        "MFD_HUGE_MASK",
        "MFD_HUGE_64KB",
        "MFD_HUGE_512KB",
        "MFD_HUGE_1MB",
        "MFD_HUGE_2MB",
        "MFD_HUGE_8MB",
        "MFD_HUGE_16MB",
        "MFD_HUGE_32MB",
        "MFD_HUGE_256MB",
        "MFD_HUGE_512MB",
        "MFD_HUGE_1GB",
        "MFD_HUGE_2GB",
        "MFD_HUGE_16GB",
        "F_SETLEASE",
        "F_GETLEASE",
        "F_NOTIFY",
        "F_CANCELLK",
        "F_DUPFD_CLOEXEC",
        "F_SETPIPE_SZ",
        "F_GETPIPE_SZ",
        "F_ADD_SEALS",
        "F_GET_SEALS",
        "F_SEAL_SEAL",
        "F_SEAL_SHRINK",
        "F_SEAL_GROW",
        "F_SEAL_WRITE",
        "F_SEAL_FUTURE_WRITE",
        "F_GET_RW_HINT",
        "F_SET_RW_HINT",
        "F_GET_FILE_RW_HINT",
        "F_SET_FILE_RW_HINT",
        "RWH_WRITE_LIFE_NOT_SET",
        "RWH_WRITE_LIFE_NONE",
        "RWH_WRITE_LIFE_SHORT",
        "RWH_WRITE_LIFE_MEDIUM",
        "RWH_WRITE_LIFE_LONG",
        "RWH_WRITE_LIFE_EXTREME",
        "RWF_WRITE_LIFE_NOT_SET",
        "DN_ACCESS",
        "DN_MODIFY",
        "DN_CREATE",
        "DN_DELETE",
        "DN_RENAME",
        "DN_ATTRIB",
        "DN_MULTISHOT",
        "SECCOMP_MODE_DISABLED",
        "SECCOMP_MODE_STRICT",
        "SECCOMP_MODE_FILTER",
        "SECCOMP_SET_MODE_STRICT",
        "SECCOMP_SET_MODE_FILTER",
        "SECCOMP_GET_ACTION_AVAIL",
        "SECCOMP_GET_NOTIF_SIZES",
        "SECCOMP_FILTER_FLAG_TSYNC",
        "SECCOMP_FILTER_FLAG_LOG",
        "SECCOMP_FILTER_FLAG_SPEC_ALLOW",
        "SECCOMP_FILTER_FLAG_NEW_LISTENER",
        "SECCOMP_FILTER_FLAG_TSYNC_ESRCH",
        "SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV",
        "SECCOMP_RET_KILL_PROCESS",
        "SECCOMP_RET_KILL_THREAD",
        "SECCOMP_RET_KILL",
        "SECCOMP_RET_TRAP",
        "SECCOMP_RET_ERRNO",
        "SECCOMP_RET_USER_NOTIF",
        "SECCOMP_RET_TRACE",
        "SECCOMP_RET_LOG",
        "SECCOMP_RET_ALLOW",
        "SECCOMP_RET_ACTION_FULL",
        "SECCOMP_RET_ACTION",
        "SECCOMP_RET_DATA",
        "SECCOMP_USER_NOTIF_FLAG_CONTINUE",
        "SECCOMP_ADDFD_FLAG_SETFD",
        "SECCOMP_ADDFD_FLAG_SEND",
        "SECCOMP_IOC_MAGIC",
        "SO_REUSEADDR",
        "TCP_NODELAY",
        "MSG_NOSIGNAL",
        "IPPROTO_TCP",
        "EPOLLIN",
        "EPOLL_CTL_ADD",
        "EPOLL_CTL_DEL",
        "EPOLL_CTL_MOD",
        "EPOLL_CLOEXEC",
        "TFD_CLOEXEC",
        "TFD_NONBLOCK",
        "TFD_TIMER_ABSTIME",
        "TFD_TIMER_CANCEL_ON_SET",
    ] {
        assert!(os.exported_consts.contains(&name), "missing std.os.{name}");
        assert!(
            golda::std_catalog::catalog_mangled_const("os", name).is_some(),
            "constant resolver cannot find std.os.{name}"
        );
    }
    for name in ["OpenMode", "SeekOrigin", "WriteAllResult", "Clock", "Timespec", "PollInterest", "PollResult", "SocketKind", "SocketFamily", "SocketOption", "SocketFd", "SocketPair", "Ipv4Endpoint", "SocketRead", "EventFdMode", "EventFd", "ProcessId", "PidFd", "Signal", "ProcessStatus", "Epoll", "EpollInterest", "EpollEvent", "EpollEventKind", "TimerFd", "TimerClock", "TimerWhen", "TimerValue"] {
        assert!(os.exported_types.contains(&name), "missing std.os type {name}");
    }
    for name in ["open_bytes", "open_dir_bytes", "read_some", "write_some", "write_all", "close", "seek", "truncate", "fstat_raw", "read_dir", "clock_gettime", "poll_one", "poll_many", "socket_open", "socket_connect_ipv4", "socket_bind_ipv4", "socket_listen", "socket_accept", "socket_pair", "socket_option", "socket_send", "socket_recv", "socket_close", "eventfd_open", "eventfd_read", "eventfd_write", "eventfd_close", "current_pid", "process_id_value", "send_signal", "pidfd_open", "pidfd_process_id", "pidfd_send_signal", "pidfd_close", "run", "epoll_open", "epoll_add", "epoll_modify", "epoll_remove", "epoll_wait", "epoll_pwait", "epoll_event_at", "epoll_event_is", "epoll_close", "timerfd_open", "timerfd_open_nonblocking", "timerfd_settime", "timerfd_gettime", "timerfd_close"] {
        assert!(os.exported_fns.contains(&name), "missing std.os function {name}");
        assert!(golda::std_catalog::catalog_mangled_fn("os", name).is_some(), "missing resolver for std.os.{name}");
    }
}

#[test]
fn syscall_and_uapi_values_match_linux_64_bit_abis() {
    compile_with(TargetOs::LinuxX86_64, [0, 1, 257, 9, 231, 39, 62, 271]);
    compile_with(TargetOs::LinuxAarch64, [63, 64, 56, 222, 94, 172, 129, 73]);
    compile_with(TargetOs::LinuxRiscv64, [63, 64, 56, 222, 94, 172, 129, 73]);
}

#[test]
fn linux_syscall_numbers_are_not_misrepresented_as_windows_numbers() {
    compile_with(TargetOs::WindowsX86_64, [-1, -1, -1, -1, -1, -1, -1, -1]);
}

const FILE_API_SMOKE: &str = r#"
fn main() -> int {
    let pid = std.os.current_pid()
    let signal = std.os.send_signal(pid, Signal::Continue)
    let mut path_bytes: [u8; 1] = [u8(120)]
    let path: &[u8] = &path_bytes
    let opened = std.os.open_bytes(path, std.os.OpenMode.ReadOnly)
    match opened {
        Err(error) => return error,
        Ok(fd) => {
            let mut out: [u8; 144] = [u8(0); 144]
            let stat = std.os.fstat_raw(fd, &mut out)
            let position = std.os.seek(fd, 0, std.os.SeekOrigin.Start)
            let truncated = std.os.truncate(fd, 0)
            let mut dirbuf: [u8; 512] = [u8(0); 512]
            let entries = std.os.read_dir(fd, &mut dirbuf)
            let close_result = std.os.close(fd)
            return 0
        },
    }
}
"#;

#[test]
fn file_descriptor_api_is_linux_x86_64_gated() {
    golda::compile_source(FILE_API_SMOKE, TargetOs::LinuxX86_64).unwrap();
    for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64] {
        let error = golda::compile_source(FILE_API_SMOKE, target).err().expect("Linux-only file API must be gated");
        assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
    }
    for target in [TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        let error = golda::compile_source(FILE_API_SMOKE, target).err().expect("Linux-only file API is not yet implemented for these ABIs");
        assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
    }
}

const TIME_API_SMOKE: &str = r#"
fn main() -> int {
    let now = std.os.clock_gettime(Clock::Monotonic)
    let boot = std.os.clock_gettime(Clock::Boottime)
    let ready = std.os.poll_one(0, PollInterest::Readable, 0)
    let fds: [int; 1] = [0]
    let interests: [PollInterest; 1] = [PollInterest::Readable]
    let mut events: [int; 1] = [0]
    let fd_view: &[int] = &fds
    let interest_view: &[PollInterest] = &interests
    let event_view: &mut [int] = &mut events
    let many = std.os.poll_many(fd_view, interest_view, event_view, 0)
    return 0
}
"#;

#[test]
fn typed_clock_api_is_linux_x86_64_gated() {
    golda::compile_source(TIME_API_SMOKE, TargetOs::LinuxX86_64).unwrap();
    for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        let error = golda::compile_source(TIME_API_SMOKE, target).err().expect("Linux clock API must be gated");
        assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
    }
    assert!(golda::compile_source("fn main()->int { let t=std.os.clock_gettime(1)\nreturn 0 }", TargetOs::LinuxX86_64).is_err());
}

const NETWORK_IPC_API_SMOKE: &str = r#"
fn main() -> int {
    let opened = std.os.socket_open(SocketKind::Stream)
    match opened {
        Err(error) => return error,
        Ok(socket) => {
            let endpoint = new Ipv4Endpoint { address: u32(0x7f000001), port: u16(1) }
            let option = std.os.socket_option(socket, SocketOption::NoDelay, true)
            let connected = std.os.socket_connect_ipv4(socket, endpoint)
            let bound = std.os.socket_bind_ipv4(socket, endpoint)
            let listening = std.os.socket_listen(socket, 16)
            let accepted = std.os.socket_accept(socket)
            let pair = std.os.socket_pair()
            let event = std.os.eventfd_open(EventFdMode::Counter, u32(1))
            let process = std.os.current_pid()
            match std.os.pidfd_open(process) {
                Err(_) => {},
                Ok(handle) => {
                    let identity = std.os.pidfd_process_id(handle)
                    let signaled = std.os.pidfd_send_signal(handle, Signal::Continue)
                    let closed_handle = std.os.pidfd_close(handle)
                },
            }
            let closed = std.os.socket_close(socket)
        },
    }
    return 0
}
"#;

#[test]
fn typed_network_eventfd_and_pidfd_apis_are_linux_x86_64_gated() {
    golda::compile_source(NETWORK_IPC_API_SMOKE, TargetOs::LinuxX86_64).unwrap();
    for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        let error = golda::compile_source(NETWORK_IPC_API_SMOKE, target).err().expect("Linux socket API must be gated");
        assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
    }
    assert!(golda::compile_source("fn main()->int { let r=std.os.socket_open(1)\nreturn 0 }", TargetOs::LinuxX86_64).is_err());
}

const PROCESS_API_SMOKE: &str = r#"
fn main() -> int {
    let pid = std.os.current_pid()
    let signal = std.os.send_signal(pid, Signal::Continue)
    let path_bytes: [u8; 9] = [u8(47), u8(98), u8(105), u8(110), u8(47), u8(116), u8(114), u8(117), u8(101)]
    let path: &[u8] = &path_bytes
    let argv: [u8; 10] = [u8(47), u8(98), u8(105), u8(110), u8(47), u8(116), u8(114), u8(117), u8(101), u8(0)]
    let args: &[u8] = &argv
    let child = std.os.run(path, args, 0, 1, 2)
    return 0
}
"#;

#[test]
fn process_and_signal_api_is_linux_x86_64_gated() {
    golda::compile_source(PROCESS_API_SMOKE, TargetOs::LinuxX86_64).unwrap();
    for target in [TargetOs::WindowsX86_64, TargetOs::BareMetalX86_64, TargetOs::LinuxAarch64, TargetOs::LinuxRiscv64] {
        let error = golda::compile_source(PROCESS_API_SMOKE, target).err().expect("Linux process API must be gated");
        assert_eq!(error.code, "E0902", "{target:?}: {error:?}");
    }
    for bad in [
        "fn main()->int { let pid=std.os.current_pid()\nlet r=std.os.send_signal(pid,9)\nreturn 0 }",
        "fn main()->int { let r=std.os.send_signal(-1,Signal::Continue)\nreturn 0 }",
    ] {
        assert!(golda::compile_source(bad,TargetOs::LinuxX86_64).is_err(),"untyped process/signal argument accepted: {bad}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_file_api_preserves_byte_paths_short_io_eof_errors_and_cleanup() {
    use std::{
        os::{unix::{ffi::OsStringExt, fs::PermissionsExt}},
        path::PathBuf,
        process::Command,
        sync::atomic::{AtomicU64, Ordering},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut path_bytes = format!("/tmp/golda_std_os_fd_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)).into_bytes();
    path_bytes.push(0xff); // deliberately not valid UTF-8
    let path = PathBuf::from(std::ffi::OsString::from_vec(path_bytes.clone()));
    std::fs::write(&path, [65u8, 0, 255]).unwrap();

    let path_literal = path_bytes.iter().map(|byte| format!("u8({byte})")).collect::<Vec<_>>().join(",");
    let source = format!(r#"
fn exercise_read(path: &[u8]) -> int {{
    let fd = std.os.open_bytes(path, std.os.OpenMode.ReadOnly).unwrap_or(-1)
    assert(fd >= 0)
    let mut buffer: [u8; 2] = [u8(0); 2]
    assert(std.os.read_some(fd, &mut buffer, 0, 2).unwrap_or(-1) == 2)
    assert(buffer[0] == 65 and buffer[1] == 0)
    buffer[1] = u8(91)
    assert(std.os.read_some(fd, &mut buffer, 0, 2).unwrap_or(-1) == 1)
    assert(buffer[0] == 255 and buffer[1] == 91)
    assert(std.os.read_some(fd, &mut buffer, 0, 2).unwrap_or(-1) == 0)
    assert(std.os.read_some(fd, &mut buffer, 0, 0).unwrap_or(-1) == 0)
    let mut stat: [u8; 144] = [u8(0); 144]
    assert(std.os.fstat_raw(fd, &mut stat).unwrap_or(-1) == 144)
    assert(std.os.fstat_raw(fd, &mut buffer).is_err())
    assert(std.os.seek(fd, 0, std.os.SeekOrigin.Start).unwrap_or(-1) == 0)
    assert(std.os.close(fd).unwrap_or(-1) == 0)
    // write_all with no bytes performs no kernel I/O and cannot detect EBADF.
    let empty: [u8; 1] = [u8(0)]
    match std.os.write_all(fd, &empty, 0, 0) {{
        WriteAllResult::Complete(n) => assert(n == 0),
        WriteAllResult::Failed(_, _) => return 18,
    }}
    match std.os.read_some(fd, &mut buffer, 0, 0) {{
        Err(error) => assert(error == -9),
        Ok(_) => return 19,
    }}
    assert(std.os.close(-1).is_err())
    match std.os.read_some(-1, &mut buffer, 0, 0) {{
        Err(error) => assert(error == -9),
        Ok(_) => return 20,
    }}
    match std.os.read_some(0, &mut buffer, 2, 1) {{
        Err(error) => assert(error == -22),
        Ok(_) => return 21,
    }}
    return 0
}}
fn exercise_write(path: &[u8]) -> int {{
    let writer = std.os.open_bytes(path, std.os.OpenMode.CreateTruncate).unwrap_or(-1)
    assert(writer >= 0)
    let content: [u8; 4] = [u8(90), u8(0), u8(255), u8(91)]
    let data: &[u8] = &content
    assert(std.os.write_some(writer, data, 0, 0).unwrap_or(-1) == 0)
    match std.os.write_all(writer, data, 0, 4) {{
        WriteAllResult::Complete(n) => assert(n == 4),
        WriteAllResult::Failed(done, error) => return done + error,
    }}
    assert(std.os.truncate(writer, 2).unwrap_or(-1) == 0)
    assert(std.os.seek(writer, 0, std.os.SeekOrigin.End).unwrap_or(-1) == 2)
    assert(std.os.close(writer).unwrap_or(-1) == 0)
    return 0
}}
fn exercise_full() -> int {{
    let full_bytes: [u8; 9] = [u8(47), u8(100), u8(101), u8(118), u8(47), u8(102), u8(117), u8(108), u8(108)]
    let full: &[u8] = &full_bytes
    let fd = std.os.open_bytes(full, std.os.OpenMode.CreateOrOpenAtStart).unwrap_or(-1)
    assert(fd >= 0)
    let one: [u8; 1] = [u8(65)]
    let data: &[u8] = &one
    match std.os.write_some(fd, data, 0, 1) {{
        Err(error) => assert(error == -28),
        Ok(_) => return 30,
    }}
    assert(std.os.close(fd).unwrap_or(-1) == 0)
    return 0
}}
fn exercise_dir() -> int {{
    let dirpath_bytes: [u8; 4] = [u8(47), u8(116), u8(109), u8(112)]
    let dirpath: &[u8] = &dirpath_bytes
    let dirfd = std.os.open_dir_bytes(dirpath).unwrap_or(-1)
    assert(dirfd >= 0)
    let mut dirbuf: [u8; 512] = [u8(0); 512]
    assert(std.os.read_dir(dirfd, &mut dirbuf).unwrap_or(-1) > 0)
    assert(std.os.close(dirfd).unwrap_or(-1) == 0)
    return 0
}}
fn main() -> int {{
    let path_bytes: [u8; {path_len}] = [{path_literal}]
    let path: &[u8] = &path_bytes
    assert(exercise_read(path) == 0)
    assert(exercise_write(path) == 0)
    assert(exercise_full() == 0)
    assert(exercise_dir() == 0)
    return 0
}}
"#, path_len = path_bytes.len(), path_literal = path_literal);
    let artifact = golda::compile_source(&source, TargetOs::LinuxX86_64).unwrap();
    let exe = std::env::temp_dir().join(format!("golda_std_os_fd_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::write(&exe, artifact.bytes).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
    let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
    let _ = std::fs::remove_file(&exe);
    let _ = std::fs::remove_file(&path);
    assert_eq!(output.status.code(), Some(0), "stdout={:?} stderr={:?}", output.stdout, output.stderr);
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_process_api_separates_errno_exit_and_signal_and_reaps_children() {
    use std::{os::unix::fs::PermissionsExt, process::Command, sync::atomic::{AtomicU64, Ordering}};
    use golda::ast::OptTier;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let lit = |bytes: &[u8]| bytes.iter().map(|byte| format!("u8({byte})")).collect::<Vec<_>>().join(",");
    let true_path = b"/bin/true";
    let true_argv = b"/bin/true\0";
    let false_path = b"/bin/false";
    let false_argv = b"/bin/false\0";
    let sh_path = b"/bin/sh";
    let sh_argv = b"/bin/sh\0-c\0kill -TERM $$\0";
    let missing_path = b"/no/such/golda-process-stage5";
    let source = format!(r#"
fn main() -> int {{
    let pid = std.os.current_pid()
    assert(std.os.process_id_value(pid) > 0)
    match std.os.send_signal(pid, Signal::Continue) {{
        Err(error) => return error,
        Ok(status) => assert(status == 0),
    }}
    let invalid = new ProcessId {{ value: -1 }}
    match std.os.send_signal(invalid, Signal::Continue) {{
        Err(error) => assert(error == -22),
        Ok(_) => return 10,
    }}

    let true_path: [u8; {true_path_len}] = [{true_path}]
    let true_path: &[u8] = &true_path
    let true_argv: [u8; {true_argv_len}] = [{true_argv}]
    let true_argv: &[u8] = &true_argv
    match std.os.run(true_path, true_argv, 0, 1, 2) {{
        Err(error) => return error,
        Ok(status) => match status {{
            ProcessStatus::Exited(code) => assert(code == 0),
            ProcessStatus::Signaled(_) => return 11,
        }},
    }}

    let false_path: [u8; {false_path_len}] = [{false_path}]
    let false_path: &[u8] = &false_path
    let false_argv: [u8; {false_argv_len}] = [{false_argv}]
    let false_argv: &[u8] = &false_argv
    match std.os.run(false_path, false_argv, 0, 1, 2) {{
        Err(error) => return error,
        Ok(status) => match status {{
            ProcessStatus::Exited(code) => assert(code == 1),
            ProcessStatus::Signaled(_) => return 12,
        }},
    }}

    let sh_path: [u8; {sh_path_len}] = [{sh_path}]
    let sh_path: &[u8] = &sh_path
    let sh_argv: [u8; {sh_argv_len}] = [{sh_argv}]
    let sh_argv: &[u8] = &sh_argv
    match std.os.run(sh_path, sh_argv, 0, 1, 2) {{
        Err(error) => return error,
        Ok(status) => match status {{
            ProcessStatus::Exited(_) => return 13,
            ProcessStatus::Signaled(signal) => assert(signal == u7(15)),
        }},
    }}

    let missing_path: [u8; {missing_path_len}] = [{missing_path}]
    let missing_path: &[u8] = &missing_path
    match std.os.run(missing_path, true_argv, 0, 1, 2) {{
        Err(error) => assert(error == -2),
        Ok(_) => return 14,
    }}
    match std.os.run(true_path, true_argv, -1, 1, 2) {{
        Err(error) => assert(error == -9),
        Ok(_) => return 15,
    }}
    return 0
}}
"#,
        true_path_len = true_path.len(), true_path = lit(true_path), true_argv_len = true_argv.len(), true_argv = lit(true_argv),
        false_path_len = false_path.len(), false_path = lit(false_path), false_argv_len = false_argv.len(), false_argv = lit(false_argv),
        sh_path_len = sh_path.len(), sh_path = lit(sh_path), sh_argv_len = sh_argv.len(), sh_argv = lit(sh_argv),
        missing_path_len = missing_path.len(), missing_path = lit(missing_path));
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(&source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_process_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_clock_api_returns_valid_timespecs_and_monotonic_values_all_tiers() {
    use std::{os::unix::fs::PermissionsExt, process::Command, sync::atomic::{AtomicU64, Ordering}};
    use golda::ast::OptTier;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let source = r#"
fn main() -> int {
    @comptime_assert(std.os.CLOCK_MONOTONIC == 1)
    @comptime_assert(std.os.CLOCK_BOOTTIME == 7)
    let first = std.os.clock_gettime(Clock::Monotonic)
    match first {
        Err(error) => return error,
        Ok(a) => {
            assert(a.seconds >= 0)
            assert(a.nanoseconds >= 0 and a.nanoseconds < 1000000000)
            let second = std.os.clock_gettime(Clock::Monotonic)
            match second {
                Err(error) => return error,
                Ok(b) => {
                    assert(b.seconds > a.seconds or (b.seconds == a.seconds and b.nanoseconds >= a.nanoseconds))
                },
            }
        },
    }
    let boot = std.os.clock_gettime(Clock::Boottime)
    match boot {
        Err(error) => return error,
        Ok(value) => {
            assert(value.seconds >= 0)
            assert(value.nanoseconds >= 0 and value.nanoseconds < 1000000000)
        },
    }
    return 0
}
"#;
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_clock_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_poll_one_handles_timeout_readiness_invalid_fd_and_ranges_all_tiers() {
    use std::{io::Write, os::unix::fs::PermissionsExt, process::{Command, Stdio}, sync::atomic::{AtomicU64, Ordering}, thread, time::Duration};
    use golda::ast::OptTier;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let source = r#"
fn main() -> int {
    @comptime_assert(std.os.SYS_PPOLL == 271)
    let empty = std.os.poll_one(0, PollInterest::Readable, 0)
    match empty {
        Err(error) => return error,
        Ok(value) => assert(value.ready == 0 and value.events == 0),
    }
    let waited = std.os.poll_one(0, PollInterest::Readable, 2000)
    match waited {
        Err(error) => return error,
        Ok(value) => assert(value.ready == 1 and (value.events & std.os.POLLIN) != 0),
    }
    let combined = std.os.poll_one(0, PollInterest::ReadWrite, 0)
    match combined {
        Err(error) => return error,
        Ok(value) => assert(value.ready == 1 and (value.events & std.os.POLLIN) != 0),
    }
    let writable = std.os.poll_one(1, PollInterest::Writable, 0)
    match writable {
        Err(error) => return error,
        Ok(value) => assert(value.ready == 1 and (value.events & std.os.POLLOUT) != 0),
    }
    let invalid_fd = std.os.poll_one(2000000000, PollInterest::Readable, 0)
    match invalid_fd {
        Err(error) => return error,
        Ok(value) => assert(value.ready == 1 and (value.events & std.os.POLLNVAL) != 0),
    }
    let invalid_range = std.os.poll_one(-1, PollInterest::Readable, 0)
    match invalid_range {
        Err(error) => assert(error == -22),
        Ok(_) => return 10,
    }
    let invalid_timeout = std.os.poll_one(0, PollInterest::Readable, -2)
    match invalid_timeout {
        Err(error) => assert(error == -22),
        Ok(_) => return 11,
    }
    let invalid_timeout_high = std.os.poll_one(0, PollInterest::Readable, 2147483648)
    match invalid_timeout_high {
        Err(error) => assert(error == -22),
        Ok(_) => return 12,
    }
    assert(linux_host_poll_one(0, 3, 0) == -22)
    return 0
}
"#;
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_poll_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut child = crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();
        thread::sleep(Duration::from_millis(75));
        child.stdin.take().unwrap().write_all(b"ready").unwrap();
        let output = child.wait_with_output().unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_poll_many_marshals_bounded_typed_slices_and_publishes_only_on_success_all_tiers() {
    use std::{io::Write, os::unix::fs::PermissionsExt, process::{Command, Stdio}, sync::atomic::{AtomicU64, Ordering}, thread, time::Duration};
    use golda::ast::OptTier;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let source = r#"
fn main() -> int {
    let null_path_bytes: [u8; 9] = [u8(47), u8(100), u8(101), u8(118), u8(47), u8(110), u8(117), u8(108), u8(108)]
    let null_path: &[u8] = &null_path_bytes
    let null_result = std.os.open_bytes(null_path, OpenMode::ReadOnly)
    let mut null_fd = -1
    match null_result { Err(error) => return error, Ok(fd) => null_fd = fd }
    let fd_values: [int; 2] = [0, null_fd]
    let fds: &[int] = &fd_values
    let read_interests: [PollInterest; 2] = [PollInterest::Readable, PollInterest::Readable]
    let reads: &[PollInterest] = &read_interests
    let wait_interests: [PollInterest; 2] = [PollInterest::Readable, PollInterest::Priority]
    let waits: &[PollInterest] = &wait_interests
    let mut results: [int; 2] = [-1, -1]
    let output: &mut [int] = &mut results

    match std.os.poll_many(fds, reads, output, 0) {
        Err(error) => return error,
        Ok(ready) => assert(ready == 1),
    }
    assert(results[0] == 0)
    assert((results[1] & std.os.POLLIN) != 0)

    match std.os.poll_many(fds, waits, output, 2000) {
        Err(error) => return error,
        Ok(ready) => assert(ready == 1),
    }
    assert((results[0] & std.os.POLLIN) != 0)
    assert(results[1] == 0)

    match std.os.poll_many(fds, reads, output, 0) {
        Err(error) => return error,
        Ok(ready) => assert(ready == 2),
    }
    assert((results[0] & std.os.POLLIN) != 0 and (results[1] & std.os.POLLIN) != 0)

    let short_interests: [PollInterest; 1] = [PollInterest::Readable]
    let short: &[PollInterest] = &short_interests
    let before0 = results[0]
    let before1 = results[1]
    match std.os.poll_many(fds, short, output, 0) {
        Err(error) => assert(error == -22),
        Ok(_) => return 20,
    }
    assert(results[0] == before0 and results[1] == before1)

    let bad_fds: [int; 2] = [0, -1]
    let bad_view: &[int] = &bad_fds
    match std.os.poll_many(bad_view, reads, output, 0) {
        Err(error) => assert(error == -22),
        Ok(_) => return 21,
    }
    assert(results[0] == before0 and results[1] == before1)
    match std.os.close(null_fd) { Err(error) => return error, Ok(_) => {} }
    return 0
}
"#;
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_poll_many_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut child = crate::spawn::try_spawn_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()), std::path::Path::new(&(&exe))).unwrap();
        thread::sleep(Duration::from_millis(75));
        child.stdin.take().unwrap().write_all(b"ready").unwrap();
        let output = child.wait_with_output().unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_ipv4_tcp_socket_api_connects_sets_options_transfers_and_reports_eof_all_tiers() {
    use std::{io::{Read, Write}, net::{Shutdown, TcpListener}, os::unix::fs::PermissionsExt, process::Command, sync::atomic::{AtomicU64, Ordering}, thread};
    use golda::ast::OptTier;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"hello").unwrap();
            let mut request = [0u8; 5];
            stream.read_exact(&mut request).unwrap();
            assert_eq!(&request, b"world");
            stream.shutdown(Shutdown::Write).unwrap();
        });
        let source = format!(r#"
fn main() -> int {{
    let probe = linux_host_socket_open(1)
    if probe < 0 {{ print_int(probe)
return 90 }}
    let probe_close = std.os.close(probe)
    let opened = std.os.socket_open(SocketKind::Stream)
    match opened {{
        Err(error) => {{ print_int(error)
return 101 }},
        Ok(socket) => {{
            let endpoint = new Ipv4Endpoint {{ address: u32(0x7f000001), port: u16({port}) }}
            match std.os.socket_option(socket, SocketOption::ReuseAddress, true) {{
                Err(_) => return 102,
                Ok(_) => {{}}
            }}
            match std.os.socket_connect_ipv4(socket, endpoint) {{
                Err(_) => return 103,
                Ok(_) => {{}}
            }}
            match std.os.socket_option(socket, SocketOption::NoDelay, true) {{
                Err(_) => return 104,
                Ok(_) => {{}}
            }}
            let mut received: [u8; 16] = [u8(0); 16]
            match std.os.socket_recv(socket, &mut received, 0, 16) {{
                Err(error) => return error,
                Ok(value) => {{
                    assert(value.count == 5 and value.eof == 0)
                    assert(received[0] == u8(104) and received[4] == u8(111))
                }}
            }}
            let request: [u8; 5] = [u8(119), u8(111), u8(114), u8(108), u8(100)]
            let request: &[u8] = &request
            match std.os.socket_send(socket, request, 0, 5) {{
                Err(error) => return error,
                Ok(sent) => assert(sent == 5),
            }}
            match std.os.socket_recv(socket, &mut received, 0, 16) {{
                Err(error) => return error,
                Ok(value) => assert(value.count == 0 and value.eof == 1),
            }}
            match std.os.socket_close(socket) {{
                Err(error) => return error,
                Ok(_) => {{}}
            }}
        }}, 
    }}
    return 0
}}
"#);
        let artifact = golda::compile_source_with_options(&source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_socket_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
        server.join().unwrap();
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn socket_kind_and_slice_bounds_are_checked_before_io_all_tiers() {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    use golda::ast::OptTier;
    let source = r#"
fn main() -> int {
    match std.os.socket_open(SocketKind::Datagram) {
        Err(_) => return 1,
        Ok(socket) => {
            match std.os.socket_option(socket, SocketOption::NoDelay, true) {
                Err(error) => assert(error == -22),
                Ok(_) => return 2,
            }
            match std.os.socket_listen(socket, 1) { Err(error) => assert(error == -22), Ok(_) => return 6 }
            match std.os.socket_accept(socket) { Err(error) => assert(error == -22), Ok(_) => return 7 }
            match std.os.socket_close(socket) { Err(error) => return error, Ok(_) => {} }
        },
    }
    match std.os.socket_open(SocketKind::Stream) {
        Err(_) => return 3,
        Ok(socket) => {
            let data: [u8; 2] = [u8(1), u8(2)]
            let data: &[u8] = &data
            let mut output: [u8; 2] = [u8(0); 2]
            match std.os.socket_send(socket, data, 2, 1) {
                Err(error) => assert(error == -22),
                Ok(_) => return 4,
            }
            match std.os.socket_recv(socket, &mut output, 2, 1) {
                Err(error) => assert(error == -22),
                Ok(_) => return 5,
            }
            match std.os.socket_close(socket) { Err(error) => return error, Ok(_) => {} }
        },
    }
    match std.os.socket_pair() {
        Err(_) => return 8,
        Ok(pair) => {
            match std.os.socket_option(pair.first, SocketOption::ReuseAddress, true) {
                Err(error) => assert(error == -22),
                Ok(_) => return 9,
            }
            match std.os.socket_close(pair.first) { Err(error) => return error, Ok(_) => {} }
            match std.os.socket_close(pair.second) { Err(error) => return error, Ok(_) => {} }
        },
    }
    return 0
}
"#;
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_socket_bounds_{}_{}", std::process::id(), tier as u8));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_ipv4_bind_listen_accept_server_roundtrip_all_tiers() {
    use std::{io::{Read, Write}, net::TcpStream, os::unix::fs::PermissionsExt, process::Command, sync::atomic::{AtomicU64, Ordering}, thread, time::{Duration, Instant}};
    use golda::ast::OptTier;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = probe.local_addr().unwrap().port();
        drop(probe);
        let source = format!(r#"
fn main() -> int {{
    match std.os.socket_open(SocketKind::Stream) {{
        Err(_) => return 31,
        Ok(server) => {{
            match std.os.socket_option(server, SocketOption::ReuseAddress, true) {{ Err(_) => return 32, Ok(_) => {{}} }}
            let endpoint = new Ipv4Endpoint {{ address: u32(0x7f000001), port: u16({port}) }}
            match std.os.socket_bind_ipv4(server, endpoint) {{ Err(_) => return 33, Ok(_) => {{}} }}
            match std.os.socket_timeout(server, SocketTimeout::Receive, 15000) {{ Err(_) => return 30, Ok(_) => {{}} }}
            match std.os.socket_listen(server, 8) {{ Err(_) => return 34, Ok(_) => {{}} }}
            match std.os.socket_accept(server) {{
                Err(_) => return 35,
                Ok(accepted) => {{
            let mut request: [u8; 8] = [u8(0); 8]
            match std.os.socket_recv(accepted, &mut request, 0, 8) {{
                Err(_) => return 36,
                Ok(read) => {{ assert(read.count == 4 and read.eof == 0) }}
            }}
            assert(request[0] == u8(112) and request[3] == u8(103))
            let response: [u8; 4] = [u8(112), u8(111), u8(110), u8(103)]
            let response: &[u8] = &response
            match std.os.socket_send(accepted, response, 0, 4) {{ Err(_) => return 37, Ok(count) => assert(count == 4) }}
            match std.os.socket_close(accepted) {{ Err(_) => return 38, Ok(_) => {{}} }}
            match std.os.socket_close(server) {{ Err(_) => return 39, Ok(_) => {{}} }}
                }},
            }}
        }}, 
    }}
    return 0
}}
"#);
        let artifact = golda::compile_source_with_options(&source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_accept_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let client = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(4);
            let mut stream = loop {
                match TcpStream::connect(("127.0.0.1", port)) {
                    Ok(stream) => break stream,
                    Err(error) if Instant::now() < deadline => { let _ = error; thread::sleep(Duration::from_millis(10)); }
                    Err(error) => panic!("client connect retry timeout: {error}"),
                }
            };
            stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            stream.write_all(b"ping").unwrap();
            let mut response = [0u8; 4];
            stream.read_exact(&mut response).unwrap();
            assert_eq!(&response, b"pong");
        });
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
        let _ = std::fs::remove_file(&exe);
        client.join().unwrap();
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_unix_stream_socketpair_roundtrip_all_tiers() {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    use golda::ast::OptTier;
    let source = r#"
fn main() -> int {
    match std.os.socket_pair() {
        Err(_) => return 41,
        Ok(pair) => {
            let request: [u8; 4] = [u8(112), u8(105), u8(110), u8(103)]
            let request: &[u8] = &request
            match std.os.socket_send(pair.first, request, 0, 4) {
                Err(_) => return 42,
                Ok(count) => assert(count == 4),
            }
            let mut bytes: [u8; 8] = [u8(0); 8]
            // A zero-length request is not evidence of EOF, even on a stream.
            match std.os.socket_recv(pair.second, &mut bytes, 0, 0) {
                Err(_) => return 46,
                Ok(read) => assert(read.count == 0 and read.eof == 0),
            }
            match std.os.socket_recv(pair.second, &mut bytes, 0, 8) {
                Err(_) => return 43,
                Ok(read) => assert(read.count == 4 and read.eof == 0),
            }
            match std.os.socket_close(pair.first) { Err(_) => return 44, Ok(_) => {} }
            // Even after peer close, a zero-length read cannot establish EOF.
            match std.os.socket_recv(pair.second, &mut bytes, 0, 0) {
                Err(_) => return 47,
                Ok(read) => assert(read.count == 0 and read.eof == 0),
            }
            match std.os.socket_recv(pair.second, &mut bytes, 0, 8) {
                Err(_) => return 48,
                Ok(read) => assert(read.count == 0 and read.eof == 1),
            }
            assert(bytes[0] == u8(112) and bytes[3] == u8(103))
            match std.os.socket_close(pair.second) { Err(_) => return 45, Ok(_) => {} }
        },
    }
    return 0
}
"#;
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_socketpair_{}_{}", std::process::id(), tier as u8));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_connected_udp_preserves_empty_datagrams_as_non_eof_all_tiers() {
    use std::{net::UdpSocket, os::unix::fs::PermissionsExt, process::Command, sync::atomic::{AtomicU64, Ordering}, thread, time::Duration};
    use golda::ast::OptTier;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let server = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        server.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
        let port = server.local_addr().unwrap().port();
        let source = format!(r#"
fn main() -> int {{
    match std.os.socket_open(SocketKind::Datagram) {{
        Err(_) => return 51,
        Ok(socket) => {{
            let endpoint = new Ipv4Endpoint {{ address: u32(0x7f000001), port: u16({port}) }}
            match std.os.socket_connect_ipv4(socket, endpoint) {{ Err(_) => return 52, Ok(_) => {{}} }}
            let ping: [u8; 4] = [u8(112), u8(105), u8(110), u8(103)]
            let ping: &[u8] = &ping
            match std.os.socket_send(socket, ping, 0, 4) {{ Err(_) => return 53, Ok(n) => assert(n == 4) }}
            let mut bytes: [u8; 8] = [u8(0); 8]
            match std.os.socket_recv(socket, &mut bytes, 0, 8) {{
                Err(_) => return 54,
                Ok(value) => assert(value.count == 4 and value.eof == 0),
            }}
            assert(bytes[0] == u8(112) and bytes[3] == u8(103))
            match std.os.socket_send(socket, ping, 0, 0) {{ Err(_) => return 55, Ok(n) => assert(n == 0) }}
            match std.os.socket_recv(socket, &mut bytes, 0, 8) {{
                Err(_) => return 56,
                Ok(value) => assert(value.count == 0 and value.eof == 0),
            }}
            match std.os.socket_close(socket) {{ Err(_) => return 57, Ok(_) => {{}} }}
        }},
    }}
    return 0
}}
"#);
        let artifact = golda::compile_source_with_options(&source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_udp_{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let peer = thread::spawn(move || {
            let mut buffer = [0u8; 32];
            let (n, client) = server.recv_from(&mut buffer).unwrap();
            assert_eq!(&buffer[..n], b"ping");
            server.send_to(b"pong", client).unwrap();
            let (n, client) = server.recv_from(&mut buffer).unwrap();
            assert_eq!(n, 0);
            server.send_to(b"", client).unwrap();
        });
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
        let _ = std::fs::remove_file(&exe);
        peer.join().unwrap();
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_eventfd_counter_and_semaphore_use_typed_u64_transfers_all_tiers() {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    use golda::ast::OptTier;
    let source = r#"
fn main() -> int {
    assert(std.os.EFD_SEMAPHORE == 1 and std.os.EFD_NONBLOCK == 2048 and std.os.EFD_CLOEXEC == 524288)
    match std.os.eventfd_open(EventFdMode::Counter, u32(1)) {
        Err(_) => return 61,
        Ok(event) => {
            match std.os.eventfd_read(event) {
                Err(_) => return 62,
                Ok(value) => assert(value == u64(1)),
            }
            match std.os.eventfd_write(event, u64(9)) {
                Err(_) => return 63,
                Ok(_) => {},
            }
            match std.os.eventfd_read(event) {
                Err(_) => return 64,
                Ok(value) => assert(value == u64(9)),
            }
            match std.os.eventfd_write(event, u64(0)) {
                Err(error) => assert(error == -22),
                Ok(_) => return 65,
            }
            match std.os.eventfd_close(event) { Err(_) => return 66, Ok(_) => {} }
        },
    }
    match std.os.eventfd_open(EventFdMode::Semaphore, u32(2)) {
        Err(_) => return 67,
        Ok(event) => {
            match std.os.eventfd_read(event) {
                Err(_) => return 68,
                Ok(value) => assert(value == u64(1)),
            }
            match std.os.eventfd_read(event) {
                Err(_) => return 69,
                Ok(value) => assert(value == u64(1)),
            }
            match std.os.eventfd_close(event) { Err(_) => return 70, Ok(_) => {} }
        },
    }
    return 0
}
"#;
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_eventfd_{}_{}", std::process::id(), tier as u8));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_pidfd_tracks_self_process_and_sends_closed_signal_all_tiers() {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    use golda::ast::OptTier;
    let source = r#"
fn main() -> int {
    let self_id = std.os.current_pid()
    match std.os.pidfd_open(self_id) {
        Err(_) => return 71,
        Ok(handle) => {
            let same = std.os.pidfd_process_id(handle)
            assert(std.os.process_id_value(same) == std.os.process_id_value(self_id))
            match std.os.pidfd_send_signal(handle, Signal::Continue) {
                Err(_) => return 72,
                Ok(_) => {},
            }
            match std.os.pidfd_close(handle) { Err(_) => return 73, Ok(_) => {} }
        },
    }
    let invalid = new ProcessId { value: -1 }
    match std.os.pidfd_open(invalid) {
        Err(error) => assert(error == -22),
        Ok(_) => return 74,
    }
    let forged = new PidFd { value: -1, process: self_id }
    match std.os.pidfd_send_signal(forged, Signal::Continue) {
        Err(error) => assert(error == -22),
        Ok(_) => return 75,
    }
    return 0
}
"#;
    for tier in [OptTier::O0, OptTier::O1, OptTier::O2, OptTier::O3] {
        let artifact = golda::compile_source_with_options(source, TargetOs::LinuxX86_64, golda::cpu::CpuFeatures::baseline(), tier, None)
            .unwrap_or_else(|error| panic!("{tier:?}: {error:?}"));
        let exe = std::env::temp_dir().join(format!("golda_std_os_pidfd_{}_{}", std::process::id(), tier as u8));
        std::fs::write(&exe, artifact.bytes).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700)).unwrap();
        let output = crate::spawn::try_output_command(crate::spawn::executable_command(std::path::Path::new(&(&exe))), std::path::Path::new(&(&exe))).unwrap();
        let _ = std::fs::remove_file(&exe);
        assert_eq!(output.status.code(), Some(0), "{tier:?}: stdout={:?} stderr={:?}", output.stdout, output.stderr);
    }
}

#[path = "support/spawn.rs"]
mod spawn;
