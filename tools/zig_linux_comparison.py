#!/usr/bin/env python3
"""Generate a name-by-name audit of the Zig std.os.linux excerpt supplied in chat.

The excerpt has no version, so its names are a frozen manual transcription, not a
claim about any particular Zig release. The syscall inventory provides decisions;
explicit exceptions describe semantic rather than merely textual equivalence.
"""
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TYPES = '''AI BSDLY CLD CLOCK CLOSE_RANGE CRDLY CSIZE E EXECVEAT Elf_Symndx FFDLY FSCONFIG_CMD FSMOUNT FSOPEN FSPICK FUTEX2_FLAGS FUTEX2_FLAGS_REQUEUE FUTEX2_FLAGS_WAITV FUTEX2_SIZE FUTEX_COMMAND FUTEX_OP FUTEX_WAKE_OP FUTEX_WAKE_OP_CMD FUTEX_WAKE_OP_CMP F_OWNER Flock HWCAP IFA IFF IFLA IORING_MSG_RING_COMMAND IORING_OP IORING_REGISTER IORING_RESTRICTION IOSQE_BIT IOWQ_CATEGORIES IO_URING_SOCKET_OP ITIMER IoUring MAP MAP_TYPE MCL MLOCK MOUNT_ATTR MOVE_MOUNT MREMAP NLDLY NetlinkMessageType O P POSIX_FADV PR PROT RENAME SA SCHED SIG SO STATX STATX_ATTR SYS Sigaction Statx Sysinfo T TABDLY TCSA TFD TIMER TIMERFD_CLOCK TP_STATUS TcpRepairOption V VTDLY addrinfo blkcnt_t blksize_t cache_stat cache_stat_range cap_t cap_user_data_t cap_user_header_t cc_t clock_t clockid_t cmsghdr cpu_set_t dev_t dirent64 dl_phdr_info epoll_data epoll_event f_owner_ex fd_t file_handle fsid_t futex2_waitone futex_param4 gid_t ifinfomsg ifmap ifreq in6_pktinfo in_pktinfo in_port_t ino_t inotify_event io_cqring_offsets io_sqring_offsets io_uring_buf io_uring_buf_reg io_uring_buf_ring io_uring_cqe io_uring_file_index_range io_uring_files_update io_uring_getevents_arg io_uring_napi io_uring_notification_register io_uring_notification_slot io_uring_params io_uring_probe io_uring_probe_op io_uring_recvmsg_out io_uring_restriction io_uring_rsrc_register io_uring_rsrc_update io_uring_rsrc_update2 io_uring_sqe io_uring_sync_cancel_reg itimerspec k_sigaction kernel_fsid_t kernel_rwf kernel_timespec linger ltchars mmsghdr mode_t msghdr msghdr_const nfds_t nlink_t nlmsghdr off_t perf_event_attr perf_event_header perf_event_mmap_page pid_t pollfd prctl_mm_map riscv_hwprobe rlim_t rlimit rlimit_resource rtattr rtnl_link_ifmap rtnl_link_stats rtnl_link_stats64 rusage sa_family_t sched_attr sched_param serial_iso7816 serial_rs485 sgttyb siginfo_t signalfd_siginfo sigset_t sigval sockaddr socket_t socklen_t speed_t stack_t statx_timestamp tc_cflag_t tc_iflag_t tc_lflag_t tc_oflag_t tcflag_t tchars tcp_fastopen_client_fail tcp_repair_opt tcp_repair_window termio termios termios2 timerfd_clockid_t timespec timeval timezone tpacket3_hdr tpacket_bd_header_u tpacket_bd_ts tpacket_block_desc tpacket_hdr_v1 tpacket_hdr_variant1 tpacket_req3 tpacket_stats_v3 tpacket_versions uid_t utsname vfs_cap_data xdp_desc xdp_mmap_offsets xdp_options xdp_ring_offset xdp_statistics xdp_umem_reg'''.split()
NAMESPACES = '''AF AT AUDIT BPF CAP CLONE DT EFD EPOLL ETH F FALLOC IN IOCTL IP IPPROTO IPTOS IPV6 LINUX_REBOOT MADV MFD MNT MS MSF MSG NETLINK PACKET PERF PF POLL PTRACE RISCV_HWPROBE RLIM RWF S SCM SECCOMP SEEK SER SFD SHADOW_STACK SHUT SOCK SOL SS TCP UDP UDP_ENCAP UTIME W XDP fanotify syscalls tls'''.split()
VALUES = '''ARCH CPU_SETSIZE CSIGNAL FD_CLOEXEC FUTEX2_WAITONE_MAX F_OK HOST_NAME_MAX HUGETLB_FLAG_ENCODE_16GB HUGETLB_FLAG_ENCODE_16MB HUGETLB_FLAG_ENCODE_1GB HUGETLB_FLAG_ENCODE_1MB HUGETLB_FLAG_ENCODE_256MB HUGETLB_FLAG_ENCODE_2GB HUGETLB_FLAG_ENCODE_2MB HUGETLB_FLAG_ENCODE_32MB HUGETLB_FLAG_ENCODE_512KB HUGETLB_FLAG_ENCODE_512MB HUGETLB_FLAG_ENCODE_64KB HUGETLB_FLAG_ENCODE_8MB HUGETLB_FLAG_ENCODE_MASK HUGETLB_FLAG_ENCODE_SHIFT IFNAMESIZE IORING_ACCEPT_MULTISHOT IORING_ASYNC_CANCEL_ALL IORING_ASYNC_CANCEL_ANY IORING_ASYNC_CANCEL_FD IORING_ASYNC_CANCEL_FD_FIXED IORING_CQE_BUFFER_SHIFT IORING_CQE_F_32 IORING_CQE_F_BUFFER IORING_CQE_F_BUF_MORE IORING_CQE_F_MORE IORING_CQE_F_NOTIF IORING_CQE_F_SKIP IORING_CQE_F_SOCK_NONEMPTY IORING_CQ_EVENTFD_DISABLED IORING_ENTER_EXT_ARG IORING_ENTER_GETEVENTS IORING_ENTER_REGISTERED_RING IORING_ENTER_SQ_WAIT IORING_ENTER_SQ_WAKEUP IORING_FEAT_CQE_SKIP IORING_FEAT_CUR_PERSONALITY IORING_FEAT_EXT_ARG IORING_FEAT_FAST_POLL IORING_FEAT_LINKED_FILE IORING_FEAT_NATIVE_WORKERS IORING_FEAT_NODROP IORING_FEAT_POLL_32BITS IORING_FEAT_RSRC_TAGS IORING_FEAT_RW_CUR_POS IORING_FEAT_SINGLE_MMAP IORING_FEAT_SQPOLL_NONFIXED IORING_FEAT_SUBMIT_STABLE IORING_FILE_INDEX_ALLOC IORING_FSYNC_DATASYNC IORING_LINK_TIMEOUT_UPDATE IORING_MSG_RING_CQE_SKIP IORING_MSG_RING_FLAGS_PASS IORING_NOTIF_USAGE_ZC_COPIED IORING_OFF_CQ_RING IORING_OFF_SQES IORING_OFF_SQ_RING IORING_POLL_ADD_LEVEL IORING_POLL_ADD_MULTI IORING_POLL_UPDATE_EVENTS IORING_POLL_UPDATE_USER_DATA IORING_RECVSEND_BUNDLE IORING_RECVSEND_FIXED_BUF IORING_RECVSEND_POLL_FIRST IORING_RECV_MULTISHOT IORING_REGISTER_FILES_SKIP IORING_RSRC_REGISTER_SPARSE IORING_SEND_ZC_REPORT_USAGE IORING_SETUP_ATTACH_WQ IORING_SETUP_CLAMP IORING_SETUP_COOP_TASKRUN IORING_SETUP_CQE32 IORING_SETUP_CQSIZE IORING_SETUP_DEFER_TASKRUN IORING_SETUP_IOPOLL IORING_SETUP_NO_MMAP IORING_SETUP_NO_SQARRAY IORING_SETUP_REGISTERED_FD_ONLY IORING_SETUP_R_DISABLED IORING_SETUP_SINGLE_ISSUER IORING_SETUP_SQE128 IORING_SETUP_SQPOLL IORING_SETUP_SQ_AFF IORING_SETUP_SUBMIT_ALL IORING_SETUP_TASKRUN_FLAG IORING_SPLICE_F_FD_IN_FIXED IORING_SQ_CQ_OVERFLOW IORING_SQ_NEED_WAKEUP IORING_SQ_TASKRUN IORING_TIMEOUT_ABS IORING_TIMEOUT_BOOTTIME IORING_TIMEOUT_CLOCK_MASK IORING_TIMEOUT_ETIME_SUCCESS IORING_TIMEOUT_REALTIME IORING_TIMEOUT_UPDATE IORING_TIMEOUT_UPDATE_MASK IORING_URING_CMD_FIXED IOSQE_ASYNC IOSQE_BUFFER_SELECT IOSQE_CQE_SKIP_SUCCESS IOSQE_FIXED_FILE IOSQE_IO_DRAIN IOSQE_IO_HARDLINK IOSQE_IO_LINK IOV_MAX IO_URING_OP_SUPPORTED IPPORT_RESERVED MAX_ADDR_LEN MINSIGSTKSZ NAME_MAX NCC NCCS NLM_F_ACK NLM_F_ACK_TLVS NLM_F_APPEND NLM_F_ATOMIC NLM_F_CAPPED NLM_F_CREATE NLM_F_DUMP NLM_F_DUMP_FILTERED NLM_F_DUMP_INTR NLM_F_ECHO NLM_F_EXCL NLM_F_MATCH NLM_F_MULTI NLM_F_NONREC NLM_F_REPLACE NLM_F_REQUEST NLM_F_ROOT NSIG PATH_MAX R_OK SC SECBIT_KEEP_CAPS SECBIT_KEEP_CAPS_LOCKED SECBIT_NOROOT SECBIT_NOROOT_LOCKED SECBIT_NO_CAP_AMBIENT_RAISE SECBIT_NO_CAP_AMBIENT_RAISE_LOCKED SECBIT_NO_SETUID_FIXUP SECBIT_NO_SETUID_FIXUP_LOCKED SECUREBITS_DEFAULT SECURE_ALL_BITS SECURE_ALL_LOCKS SECURE_KEEP_CAPS SECURE_KEEP_CAPS_LOCKED SECURE_NOROOT SECURE_NOROOT_LOCKED SECURE_NO_CAP_AMBIENT_RAISE SECURE_NO_CAP_AMBIENT_RAISE_LOCKED SECURE_NO_SETUID_FIXUP SECURE_NO_SETUID_FIXUP_LOCKED SIGSTKSZ SIOCADDDLCI SIOCADDMULTI SIOCADDRT SIOCBONDCHANGEACTIVE SIOCBONDENSLAVE SIOCBONDINFOQUERY SIOCBONDRELEASE SIOCBONDSETHWADDR SIOCBONDSLAVEINFOQUERY SIOCBRADDBR SIOCBRADDIF SIOCBRDELBR SIOCBRDELIF SIOCDARP SIOCDELDLCI SIOCDELMULTI SIOCDELRT SIOCDEVPRIVATE SIOCDIFADDR SIOCDRARP SIOCETHTOOL SIOCGARP SIOCGHWTSTAMP SIOCGIFADDR SIOCGIFBR SIOCGIFBRDADDR SIOCGIFCONF SIOCGIFCOUNT SIOCGIFDSTADDR SIOCGIFENCAP SIOCGIFFLAGS SIOCGIFHWADDR SIOCGIFINDEX SIOCGIFMAP SIOCGIFMEM SIOCGIFMETRIC SIOCGIFMTU SIOCGIFNAME SIOCGIFNETMASK SIOCGIFPFLAGS SIOCGIFSLAVE SIOCGIFTXQLEN SIOCGIFVLAN SIOCGMIIPHY SIOCGMIIREG SIOCGRARP SIOCGSKNS SIOCGSTAMP SIOCGSTAMPNS SIOCGSTAMPNS_NEW SIOCGSTAMPNS_OLD SIOCGSTAMP_NEW SIOCGSTAMP_OLD SIOCINQ SIOCOUTQ SIOCOUTQNSD SIOCPROTOPRIVATE SIOCRTMSG SIOCSARP SIOCSHWTSTAMP SIOCSIFADDR SIOCSIFBR SIOCSIFBRDADDR SIOCSIFDSTADDR SIOCSIFENCAP SIOCSIFFLAGS SIOCSIFHWADDR SIOCSIFHWBROADCAST SIOCSIFLINK SIOCSIFMAP SIOCSIFMEM SIOCSIFMETRIC SIOCSIFMTU SIOCSIFNAME SIOCSIFNETMASK SIOCSIFPFLAGS SIOCSIFSLAVE SIOCSIFTXQLEN SIOCSIFVLAN SIOCSMIIREG SIOCSRARP SIOCWANDEV SOCK_IOC_TYPE SOMAXCONN STDERR_FILENO STDIN_FILENO STDOUT_FILENO TCPI_OPT_ECN TCPI_OPT_ECN_SEEN TCPI_OPT_SACK TCPI_OPT_SYN_DATA TCPI_OPT_TIMESTAMPS TCPI_OPT_WSCALE UMOUNT_NOFOLLOW VDSO VFS_CAP_FLAGS_EFFECTIVE VFS_CAP_FLAGS_MASK VFS_CAP_REVISION VFS_CAP_REVISION_1 VFS_CAP_REVISION_2 VFS_CAP_REVISION_MASK VFS_CAP_REVISION_SHIFT VFS_CAP_U32 VFS_CAP_U32_1 VFS_CAP_U32_2 W_OK XATTR_CAPS_SZ XATTR_CAPS_SZ_1 XATTR_CAPS_SZ_2 XSK_UNALIGNED_BUF_ADDR_MASK XSK_UNALIGNED_BUF_OFFSET_SHIFT X_OK cmsg_align cpu_count_t getauxval restore restore_rt socketcall syscall0 syscall1 syscall2 syscall3 syscall4 syscall5 syscall6 syscall7 syscall_arg_t syscall_fork syscall_lseek syscall_pipe time_t user_desc'''.split()
FUNCTIONS = '''CPU_COUNT accept accept4 access acct bind bpf brk cachestat capget capset chdir chmod chown chroot clock_getres clock_gettime clock_nanosleep clock_settime clone clone2 clone5 close close_range connect copy_file_range create dup dup2 dup3 epoll_create epoll_create1 epoll_ctl epoll_pwait epoll_wait errno eventfd execve execveat exit exit_group faccessat fadvise fallocate fanotify_init fanotify_mark fchdir fchmod fchmodat fchmodat2 fchown fchownat fcntl fdatasync fgetxattr flistxattr flock fork fremovexattr fsconfig fsetxattr fsmount fsopen fspick fsync ftruncate futex futex2_requeue futex2_wait futex2_waitv futex2_wake futex_3arg futex_4arg futimens getcpu getcwd getdents getdents64 getegid geteuid getgid getgroups getitimer getpeername getpgid getpid getppid getrandom getresgid getresuid getrlimit getrusage getsid getsockname getsockopt gettid gettimeofday getuid getxattr inotify_add_watch inotify_init1 inotify_rm_watch io_uring_enter io_uring_register io_uring_setup ioctl kill lchown lgetxattr link linkat listen listxattr llistxattr llseek lremovexattr lseek lsetxattr madvise map_shadow_stack memfd_create mincore mkdir mkdirat mknod mknodat mlock mlock2 mlockall mmap mount mount_setattr move_mount mprotect mremap mseal msync munlock munlockall munmap name_to_handle_at nanosleep open openat pause perf_event_open pidfd_getfd pidfd_open pidfd_send_signal pipe pipe2 pivot_root poll ppoll prctl pread preadv preadv2 prlimit process_vm_readv process_vm_writev ptrace pwrite pwritev pwritev2 read readlink readlinkat readv reboot recvfrom recvmmsg recvmsg removexattr rename renameat renameat2 rmdir sched_get_priority_max sched_get_priority_min sched_getaffinity sched_getattr sched_getparam sched_getscheduler sched_rr_get_interval sched_setaffinity sched_setattr sched_setparam sched_setscheduler sched_yield seccomp sendfile sendmmsg sendmsg sendto set_tid_address setegid seteuid setgid setgroups setitimer setns setpgid setregid setresgid setresuid setreuid setrlimit setsid setsockopt settimeofday setuid setxattr shutdown sigaction sigaddset sigaltstack sigdelset sigemptyset sigfillset sigismember signalfd sigprocmask sigrtmax sigrtmin socket socketpair statx symlink symlinkat sync syncfs sys_riscv_hwprobe sysinfo tcdrain tcgetattr tcgetpgrp tcsetattr tcsetpgrp tee tgkill timerfd_create timerfd_gettime timerfd_settime tkill umount umount2 uname unlink unlinkat unshare utimensat wait4 waitid waitpid write writev'''.split()

catalog = (ROOT/'src/std_catalog.rs').read_text()
constants = set(re.findall(r'"([A-Z][A-Z0-9_]*)"', catalog.split('pub const STD_OS_CONSTS: &[&str] = &[',1)[1].split('];',1)[0]))
osblock = catalog.split('name: "os",',1)[1].split('exported_consts:',1)[0]
os_fns = set(re.findall(r'"([a-z][a-z0-9_]*)"', osblock.split('exported_fns:',1)[1]))
inventory = {}
for line in (ROOT/'docs/LINUX_SYSCALL_INVENTORY.md').read_text().splitlines():
    if line.startswith('| `'):
        cols = [s.strip().replace('`','') for s in line.strip('|').split('|')]
        if len(cols) >= 8 and cols[4] in 'WHIPDX': inventory[cols[0]] = (cols[4], cols[5])

# These are narrower, task-oriented facades, never ABI/signature-equivalence claims.
ALIASES = {
'dup':'dup_cloexec','dup3':'dup3_cloexec','pipe':'pipe','pipe2':'pipe','pread':'pread','pwrite':'pwrite','readv':'readv2','writev':'writev2','fsync':'fsync','fdatasync':'fdatasync',
'accept':'socket_accept','accept4':'socket_accept','bind':'socket_bind_ipv4/socket_bind_ipv6','connect':'socket_connect_ipv4/socket_connect_ipv6','listen':'socket_listen','socket':'socket_open/socket_open_ipv6','socketpair':'socket_pair','getsockname':'socket_local_ipv4/socket_local_ipv6','getpeername':'socket_peer_ipv4/socket_peer_ipv6','setsockopt':'socket_option/socket_extra_option/socket_timeout','getsockopt':'socket_error','shutdown':'socket_shutdown','sendto':'socket_send_to_ipv4/socket_send_to_ipv6','recvfrom':'socket_recv_from_ipv4/socket_recv_from_ipv6',
'open':'open_bytes','openat':'open_bytes','create':'create_new_bytes','read':'read_some','write':'write_some/write_all','lseek':'seek','ftruncate':'truncate','mkdir':'mkdir_bytes','unlink':'unlink_bytes','rmdir':'remove_dir_bytes','rename':'rename_new_bytes','renameat':'rename_new_bytes','renameat2':'rename_new_bytes','getdents':'read_dir','getdents64':'read_dir',
'eventfd':'eventfd_open/eventfd_open_nonblocking','memfd_create':'memfd_open','inotify_init1':'inotify_open','inotify_add_watch':'inotify_add','inotify_rm_watch':'inotify_remove','fgetxattr':'xattr_get','fsetxattr':'xattr_set','flistxattr':'xattr_list','fremovexattr':'xattr_remove','kill':'send_signal','getpid':'current_pid','pidfd_open':'pidfd_open','pidfd_send_signal':'pidfd_send_signal','poll':'poll_one/poll_many','ppoll':'poll_one/poll_many','clock_gettime':'clock_gettime','nanosleep':'sleep_ms',
'epoll_create1':'epoll_open','epoll_ctl':'epoll_add/epoll_modify/epoll_remove','epoll_wait':'epoll_wait','epoll_pwait':'epoll_pwait','timerfd_create':'timerfd_open/timerfd_open_nonblocking','timerfd_settime':'timerfd_settime','timerfd_gettime':'timerfd_gettime','getrandom':'getrandom','getcpu':'getcpu','sysinfo':'sysinfo','capget':'capget','sched_getscheduler':'sched_getscheduler','sched_getparam':'sched_getparam','sched_get_priority_min':'sched_get_priority_min','sched_get_priority_max':'sched_get_priority_max','sched_rr_get_interval':'sched_rr_get_interval','sched_getattr':'sched_getattr',
'sigprocmask':'sigprocmask','tgkill':'tgkill','signalfd':'signalfd','waitid':'waitid','sched_yield':'sched_yield','sched_setaffinity':'sched_setaffinity','sched_setscheduler':'sched_setscheduler','sched_setparam':'sched_setparam','sched_setattr':'sched_setattr',
'getuid':'getuid','geteuid':'geteuid','getgid':'getgid','getegid':'getegid','getppid':'getppid','gettid':'gettid','getpgid':'getpgid','getsid':'getsid','getresuid':'getresuid','getresgid':'getresgid','getgroups':'getgroups/getgroups_count','getrlimit':'getrlimit','getrusage':'getrusage',
'mmap':'std.mem.map_pages','mprotect':'std.mem.protect_pages','munmap':'std.mem.unmap_pages','madvise':'std.mem.advise_pages','msync':'std.mem.msync','mincore':'std.mem.mincore','mlock':'std.mem.mlock','munlock':'std.mem.munlock','execve':'run','wait4':'run','waitpid':'run','fork':'run','exit_group':'exit intrinsic',
'setpgid':'setpgid','setsid':'setsid','setrlimit':'setrlimit','pidfd_getfd':'pidfd_getfd','execveat':'run_at','utimensat':'utimensat','futimens':'utimensat','futex2_waitv':'std.mem.futex_waitv',
}
# syscall UAPI names often differ from Zig wrappers, do not infer equivalence from spelling.
SYSCALL_ALIAS = {'create':'CREAT','fadvise':'FADVISE64','pread':'PREAD64','pwrite':'PWRITE64','prlimit':'PRLIMIT64','signalfd':'SIGNALFD4','sigaction':'RT_SIGACTION','sigprocmask':'RT_SIGPROCMASK','getdents':'GETDENTS','inotify_init1':'INOTIFY_INIT1','futex_3arg':'FUTEX','futex_4arg':'FUTEX','futex2_waitv':'FUTEX_WAITV','exit_group':'EXIT_GROUP'}
TYPED = {'MAP':'MAP_* и std.mem.map_pages', 'SYS':'SYS_*', 'O':'OpenMode','CLOCK':'Clock','SIG':'Signal','pid_t':'ProcessId','timespec':'Timespec','sched_attr':'SchedAttr (sched_getattr)','Sysinfo':'SysInfo','cap_user_data_t':'Capabilities (capget)','sched_param':'sched_getparam priority (int)','pollfd':'PollInterest/PollResult','sockaddr':'Ipv4Endpoint/Ipv6Endpoint','inotify_event':'InotifyEvent','epoll_event':'EpollEvent','itimerspec':'TimerValue','STATX':'lstat_raw/fstat_raw','PROT':'std.mem.PageAccess'}

# Operation-specific boundaries; links lead to each actual facade definition.
LIMITS = {
'accept':'только IPv4/IPv6 stream, CLOEXEC, адрес peer не возвращается', 'accept4':'только IPv4/IPv6 stream, фиксированный CLOEXEC; flags не принимаются',
'open':'только три OpenMode, байтовый путь до 4095 без NUL', 'openat':'только AT_FDCWD и закрытый набор OpenMode; нет произвольного dirfd', 'create':'O_EXCL/O_NOFOLLOW, mode 0600; не общий creat',
'read':'короткое чтение возвращается вызывающему; slice/offset/count проверяются', 'write':'slice/offset/count проверяются; короткая запись допустима; возможен SIGPIPE',
'lseek':'только три SeekOrigin и проверяемый FD', 'ftruncate':'проверяемый неотрицательный размер и FD', 'getdents':'getdents64, сырые байты, не старый ABI getdents', 'getdents64':'getdents64, сырые байты; разбор записей отдельно',
'rename':'только renameat2 RENAME_NOREPLACE, без перезаписи', 'renameat':'только renameat2 RENAME_NOREPLACE, без dirfd', 'renameat2':'только RENAME_NOREPLACE, без произвольных flags/dirfd',
'fork':'синхронный run; собственный код в дочернем процессе не возвращается', 'execve':'синхронный run; нет произвольного envp', 'wait4':'синхронный run ожидает только запущенного им ребёнка', 'waitpid':'синхронный run ожидает только запущенного им ребёнка',
'exit_group':'встроенный exit; отдельный syscall wrapper не предоставляется',
'dup':'fcntl F_DUPFD_CLOEXEC, не raw dup; общая open-file description', 'dup3':'только O_CLOEXEC; успех заменяет destination и делает его старые копии недействительными',
'pipe':'pipe2 с CLOEXEC; descriptor ends явно закрываются', 'pipe2':'pipe2 с CLOEXEC, только необязательный NONBLOCK',
'pread':'один проверенный slice, file offset не изменяет позицию FD', 'pwrite':'один проверенный slice; O_APPEND может игнорировать offset', 'readv':'только два checked slice, один readv syscall', 'writev':'только два checked slice, один writev syscall; SIGPIPE',
'fsync':'ошибки включая EINTR возвращаются без retry', 'fdatasync':'ошибки включая EINTR возвращаются без retry',
'eventfd':'закрытые режимы counter/semaphore; фиксированный CLOEXEC', 'memfd_create':'фиксированные CLOEXEC и ALLOW_SEALING; имя ограничено',
'inotify_init1':'фиксированный CLOEXEC и NONBLOCK', 'inotify_add_watch':'закрытый набор масок и байтовый путь', 'inotify_rm_watch':'проверка source FD; копии watch могут устареть',
'epoll_create1':'закрытый CLOEXEC-флаг; копируемый handle, явный close',
'epoll_ctl':'закрытые операции ADD/DEL/MOD и типизированный EpollInterest; пустая маска -EINVAL',
'epoll_wait':'приватный packed-буфер 12 байт на событие; finite timeout не перезапускается на EINTR',
'epoll_pwait':'как epoll_wait плюс закрытый набор Signal до 64 элементов',
'timerfd_create':'закрытые clock Monotonic/Realtime/Boottime; только CLOEXEC (+NONBLOCK)',
'timerfd_settime':'ns >= 0, relative/absolute, interval; без old_value, без EINTR-ретрая',
'timerfd_gettime':'проверенный TimerValue; EOVERFLOW-гард; EINTR повторяется',
'getrandom':'закрытый GetrandomFlags (GRND_NONBLOCK/GRND_RANDOM/GRND_INSECURE; INSECURE — Linux 5.6+, до инициализации CSPRNG, не для секретов, на ядрах без флага — возможен EINVAL; GRND_RANDOM не действует с Linux 5.6), буфер вызывающего заполняется на месте, Ok(n) контракт частичного результата (в т.ч. короткие чтения), EINTR без рестарта, локальные отказы до syscall не трогают буфер',
'getcpu':'CpuLocation (cpu,node) из двух u32 ядра; tcache всегда NULL (без пользовательского кэша); staging предзаполняется sentinel-ом и проверяется перезапись, EINTR перезапускается как идемпотентный запрос',
'sysinfo':'SysInfo из фиксированной 112-байтной struct sysinfo полной машинной ширины без 32-битных масок; loads — fixed point с масштабом 65536, поля памяти — в единицах mem_unit байт; padding после mem_unit не публикуется; приватный пере-обнуляемый staging, EINTR перезапускается',
'capget':'только _LINUX_CAPABILITY_VERSION_3: effective/permitted/inheritable по двум 32-битным словам (capabilities 0..63); bounding set не экспонируется; pid строго 0..INT_MAX без усечения, EINTR перезапускается',
'sched_getscheduler':'SchedPolicy закрытый enum; SCHED_RESET_ON_FORK возвращается отдельным int-полем reset_on_fork (0/1); неизвестный код политики ядра — -EIO; EINTR перезапускается',
'sched_getparam':'возвращает int — sched_priority из 4-байтной записи; ядро не инициализирует остальные поля struct sched_param, поэтому они не экспонируются',
'sched_get_priority_min':'закрытый SchedPolicy enum; статическая минимальная приоритетность политики',
'sched_get_priority_max':'закрытый SchedPolicy enum; статическая максимальная приоритетность политики',
'sched_rr_get_interval':'валидированный Timespec (nanoseconds строго 0..1e9; нулевой квант — -EIO); приватный staging, EINTR перезапускается',
'sched_getattr':'SchedAttr по запросу 56-байтной формы (flags в запросе 0); nice — знаковый i32, priority — отдельный u32; возвращённые флаги в пределах SCHED_FLAG_ALL проходят, биты вне маски — -EIO; reported size 48..56 (48 — до-util ядра, utils тогда 0); runtime/deadline/period в ns, util_min/util_max в ppm 0..1024; неизвестная политика ядра — -EIO',
'getuid':'закрытый неотрицательный идентификатор; числовой uid не доказывает владение или живучесть процесса',
'geteuid':'закрытый effective-идентификатор; числовой id не доказывает владение или живучесть',
'getgid':'закрытый gid; числовой id не доказывает членство в группе у другого процесса',
'getegid':'закрытый effective-gid; числовой id не доказывает членство или живучесть',
'getppid':'pid предка в своём PID-namespace; 0 только если предок вне видимого namespace; осиротевший в том же namespace получает pid reapера (обычно 1), не 0; числовой pid не доказывает живучесть предка',
'gettid':'нить вызывающего; равен pid только для главной нити; числовой tid не доказывает владение или живучесть нити',
'getpgid':'любой pid вне0..=INT_MAX (отрицательный или > INT_MAX) отклоняется локально (-EINVAL) без syscall — ядро молча усекает pid_t вне окна с обеих сторон (2^32 и -2^32 ->0 = self, -2^32+live_pid -> живой pid, -1 -> ядро ESRCH, не EINVAL); raw-хелпер применяет то же окно; ESRCH ядра выводится как Err; идентификаторы перераспределяются',
'getsid':'pid=0 адресует вызывающего; любой pid вне0..=INT_MAX отклоняется локально (тот же guard, что у getpgid, включая raw-хелпер), ESRCH выводится как Err; атомарности с getpgid нет',
'getresuid':'приватный буфер ровно12 байт под три id, Result вместо паники; подменённый результат не декодируется',
'getresgid':'приватный буфер ровно12 байт под три id, Result вместо паники; подменённый результат не декодируется',
'getgroups':'слоты= len/4 без умножения (защита от переполнения), слишком маленький буфер — Err(-22); count-запрос getgroups_count не атомарен с fill',
'getrlimit':'только чтение: prlimit64(pid0, new=NULL),16-байтовая запись, RlimitKind закрыт; сеттеров и setrlimit нет',
'getrusage':'RUSAGE_SELF only (RUSAGE_CHILDREN не предоставляется — зависит от порядка reap), запись ровно144 байта под раскладку ядра, Result вместо нулей',
'fgetxattr':'только имена user.* и буферы до 65536 байт', 'fsetxattr':'только имена user.* и закрытый XattrSetMode', 'fremovexattr':'только имена user.*', 'flistxattr':'буфер до 65536 байт; возвращает видимые namespaces',
'getsockopt':'доступен только SO_ERROR, чтение сбрасывает ошибку', 'setsockopt':'только закрытые наборы опций и таймауты',
'poll':'не более 64 FD, закрытые типы интересов', 'ppoll':'не более 64 FD, нет sigmask; timeout в миллисекундах',
'clock_gettime':'только realtime/monotonic/boottime; Timespec Golda', 'clock_nanosleep':'std.os.clock_nanosleep: только относительный ns, без absolute/remain; EINTR без повтора', 'nanosleep':'только sleep_ms, без точности наносекунд и remain',
'mmap':'только анонимные private pages, линейный owner; нет адреса или fd', 'mprotect':'закрытые PageAccess и операция на всём owner', 'munmap':'потребляет линейный owner; ошибка возвращает его обратно', 'madvise':'только Normal/Random/Sequential и весь owner',
'msync':'std.mem.msync: только MsSync Sync/Async/Invalidate (биты 4/1/2), страницно-выровненный диапазон внутри логических байтов owner; локальный -EINVAL до syscall; EINTR без повтора',
'mincore':'std.mem.mincore: вектор резидентности ограничен 4096 слотами (16 MiB) и обязан равняться len/4096; copy-out только при успехе; EINTR повторяется до публикации',
'mlock':'std.mem.mlock: только линейный owner и страницно-выровненный диапазон внутри логических байтов; EPERM/ENOMEM выводятся как есть, без повтора',
'munlock':'std.mem.munlock: только линейный owner и страницно-выровненный диапазон внутри логических байтов; EPERM/ENOMEM выводятся как есть, без повтора',
'kill':'только положительный ProcessId и закрытый Signal', 'getpid':'номинальный ProcessId', 'pidfd_open':'flags фиксированы; явное закрытие', 'pidfd_send_signal':'закрытый Signal; нет произвольного siginfo',
'setpgid':'оба слова закрыты в [0, INT_MAX] до syscall; EPERM/ESRCH выводятся как есть; атомарности с setsid нет',
'setsid':'возвращает новый session id; EPERM когда вызывающий уже возглавляет группу; атомарности с setpgid нет',
'setrlimit':'закрытый RlimitKind (16 вариантов) — тот же маппинг, что у getrlimit; ядро проверяет soft<=hard; EPERM выводится как есть; только текущий процесс',
'pidfd_getfd':'pidfd и target закрыты в [0, INT_MAX], flags зафиксированы 0; EPERM (ptrace access) выводится без создания дескриптора',
'execveat':'std.os.run_at: синхронный dirfd-раннер с AT_EMPTY_PATH-фолбэком, пустое окружение, закрытые stdin/stdout/stderr (слово >=2^21 -> -9); отсутствующий путь -> -2; произвольный envp не экспонируется',
'utimensat':'std.os.utimensat: флаги закрыты в {0, AT_SYMLINK_NOFOLLOW, AT_EMPTY_PATH, оба}; nsec-слова проходят как есть (в т.ч. UTIME_NOW/UTIME_OMIT); packed timespec[2] запись',
'futimens':'std.os.utimensat через dirfd + путь (AT_EMPTY_PATH для дескриптора); отдельного fd-фасада нет',
'futex2_waitv':'std.mem.futex_waitv: одна запись, private FUTEX_32; val упаковывается в u32, offset кратен 4 и off+4 <= capacity; count вне [0, INT_MAX] -> -22; несовпадение значения -11; таймаут -110',
'sigprocmask':'закрытый SigHow (BLOCK/UNBLOCK/SETMASK); предыдущая маска из приватного staging; без EINTR-перезапуска',
'tgkill':'tgid/tid 1..INT_MAX без усечения; EPERM/ESRCH ядра проходят без retry',
'signalfd':'только SFD_CLOEXEC и опциональный SFD_NONBLOCK; маска приватная; дескриптор отдаёт siginfo-записи',
'waitid':'закрытые WaitTarget/WaitFlags; infop — приватный 128-байтовый staging; без owned-child',
'sched_yield':'без EINTR-пути; ядро возвращает 0',
'sched_setaffinity':'список CPU ограничен 64 элементами; EINVAL/ESRCH ядра без retry',
'sched_setscheduler':'закрытый SchedPolicy; EPERM непривилегированного Fifo/RR проходит как есть',
'sched_setparam':'priority 0..99 локально; per-policy правило ядра (ненулевой priority вне FIFO/RR) проходит как есть',
'sched_setattr':'версионированный SchedAttr (size 48/56); приватный staging; флаги вне SCHED_FLAG_ALL — -EIO',
}
runtime = (ROOT/'runtime/std_os_linux.gld').read_text().splitlines()
function_lines = {m.group(1): i for i,line in enumerate(runtime,1) if (m := re.search(r'fn __std_os_([a-z0-9_]+)\(',line))}

def facade_link(a):
    parts=[]
    for f in a.split('/'):
        if f in function_lines:
            parts.append(f'[{f}](../runtime/std_os_linux.gld#L{function_lines[f]})')
    return ', '.join(parts) or '[исходник](../src/std_catalog.rs)'

out = []
def add(s=''): out.append(s)
def row(name,status,detail,link):
    add(f'| `{name}` | {status} | {detail.replace("|", "/")} | {link} |')

add('# Сопоставление Zig `std.os.linux` и Golda — Linux x86-64')
add('')
add('Источник перечня — фрагмент, присланный пользователем в обсуждении; версия Zig и заголовков в нём не указана. Имена вручную перенесены в генератор [`tools/zig_linux_comparison.py`](../tools/zig_linux_comparison.py); это снимок именно перечня, а не полный каталог Zig или подтверждение версии. Подсчёт совместимости по строкам некорректен.')
add('')
add('Статусы: **частично** — ограниченный аналог/семейство, не идентичный ABI; **нет** — в проверенном публичном каталоге `std.os` нет указанной поверхности (другие модули могли не проверяться); **только внутреннее использование** — инвентаризация нашла runtime-путь, не публичный аналог; **сознательно не предоставляется** — зафиксированное текущее решение, а не утверждение о вечном запрете. Имена одинаковых констант помечены **частично**, поскольку их значения с версией Zig из фрагмента независимо не сверены. Статус «есть аналог» требует проверки семантики, ABI и ошибок и здесь не выставляется автоматически.')
add('')
add('Проверены регистрация и константы [`src/std_catalog.rs`](../src/std_catalog.rs), фасад [`runtime/std_os_linux.gld`](../runtime/std_os_linux.gld), [контракты](LINUX_WRAPPER_CONTRACTS.md) и [инвентаризация syscall](LINUX_SYSCALL_INVENTORY.md). Последняя отражает только Linux UAPI 6.1.174; более новые имена не считаются невозможными на Linux. В перечне Zig встречаются структуры, функции и глобальные значения; совпадение имени не доказывает одинаковое поведение. `std.mem` указан явно, когда аналог расположен вне `std.os`.')
add('')
add('## Функции')
add('| Zig | Статус | Аналог или ограничение | Код / основание |')
add('|---|---|---|---|')
for n in FUNCTIONS:
    key=SYSCALL_ALIAS.get(n,n.upper()); inv=inventory.get(key)
    if n in ALIASES:
        a=ALIASES[n]; status='частично'; desc=f'`{a}`; '+LIMITS.get(n, 'закрытые типы и проверяемые аргументы; не raw ABI Zig')
        link=facade_link(a)+'; [контракт](LINUX_WRAPPER_CONTRACTS.md)' if 'std.mem' not in a else '[std.mem](../src/std_catalog.rs); [mapping](LINUX_PAGE_MAPPING_DESIGN.md)'
    elif n in os_fns:
        status='частично';desc=f'`std.os.{n}`; нужна отдельная проверка совпадения семантики';link=facade_link(n)+'; [контракт](LINUX_WRAPPER_CONTRACTS.md)'
    elif inv:
        code,text=inv
        if n == 'clock_getres': text='Нет clock_getres; clock_gettime поддерживает realtime/monotonic/boottime'
        status={'W':'частично','H':'частично','I':'только внутреннее использование','P':'нет','D':'сознательно не предоставляется','X':'нет'}[code]
        desc=f'{key}: {text}; классификация инвентаря {code}, не Zig-совместимость'
        link='[инвентарь и основание](LINUX_SYSCALL_INVENTORY.md)'
    else:
        status='нет';desc='Публичный аналог под этим именем не найден в каталоге std.os; семантические аналоги вне каталога не исключены';link='[экспорт](../src/std_catalog.rs); [инвентарь](LINUX_SYSCALL_INVENTORY.md)'
    row(n,status,desc,link)
add('')
add('## Типы')
add('| Zig | Статус | Аналог или ограничение | Код / основание |')
add('|---|---|---|---|')
for n in TYPES:
    if n in TYPED: row(n,'частично',f'`{TYPED[n]}` решает часть задачи; не заявляется совместимость представления ABI','[экспорт](../src/std_catalog.rs); [контракты](LINUX_WRAPPER_CONTRACTS.md)')
    else: row(n,'нет','Публичный тип с таким именем не экспортируется из std.os; эквивалент вне каталога не установлен','[экспорт](../src/std_catalog.rs)')
add('')
add('## Namespaces')
add('| Zig | Статус | Аналог или ограничение | Код / основание |')
add('|---|---|---|---|')
for n in NAMESPACES:
    prefix = 'SYS' if n == 'syscalls' else n
    found=sorted(x for x in constants if x.startswith(prefix+'_')) if prefix.isupper() else []
    if found: row(n,'частично',f'{len(found)} экспортируемых имён с префиксом `{prefix}_`; плоские константы, не namespace Zig; состав/значения полностью не сверены','[список](../src/std_catalog.rs); [значения](../runtime/std_os_linux.gld)')
    else: row(n,'нет','Такой namespace не экспортируется std.os; отдельные похожие возможности не исключены','[экспорт](../src/std_catalog.rs)')
add('')
add('## Глобальные переменные')
add('| Zig | Статус | Аналог или ограничение | Код / основание |')
add('|---|---|---|---|')
row('elf_aux_maybe','нет','Публичный эквивалент глобального указателя auxv не обнаружен','[экспорт](../src/std_catalog.rs)')
add('')
add('## Значения, функции-указатели и прочие имена из раздела Values')
add('| Zig | Статус | Аналог или ограничение | Код / основание |')
add('|---|---|---|---|')
for n in VALUES:
    if re.fullmatch(r'syscall[0-7]',n): row(n,'сознательно не предоставляется','Общий raw syscall executor обходит контракты памяти и владения','[правила](LINUX_SAFE_WRAPPER_RULES.md); [каталог](../src/std_catalog.rs)')
    elif n in constants: row(n,'частично',f'`std.os.{n}` экспортируется; численное равенство конкретной версии Zig не сверено','[экспорт](../src/std_catalog.rs); [значение](../runtime/std_os_linux.gld)')
    else: row(n,'нет','Имя не найдено в экспортируемых константах std.os; другой тип/аналог не проверен','[экспорт](../src/std_catalog.rs)')
add('')
add('## Повторение и границы проверки')
add('Запуск: `python3 tools/zig_linux_comparison.py`; проверка неизменности: `python3 tools/zig_linux_comparison.py --check`. Генератор проверяет дубликаты транскрипции и имена задействованных фасадов. Он не читает документацию Zig и не доказывает полноту ручной транскрипции, значения констант или runtime-поведение. Для завершения строгой сверки нужен версионированный машинно извлекаемый снимок Zig и отдельные проверки ABI/семантики для каждой пары.')

for group in [TYPES,NAMESPACES,VALUES,FUNCTIONS]:
    if len(group)!=len(set(group)): raise SystemExit('duplicate name in transcribed section')
for n, a in ALIASES.items():
    if n not in FUNCTIONS: raise SystemExit('unused alias '+n)
    for f in a.split('/'):
        if not f.startswith('std.mem.') and f != 'exit intrinsic' and f not in os_fns: raise SystemExit('unknown facade '+f)
result='\n'.join(out)+'\n'
path=ROOT/'docs/ZIG_LINUX_COMPARISON.md'
import sys
if '--check' in sys.argv:
    if not path.exists() or path.read_text()!=result: raise SystemExit('comparison out of date')
else:
    path.write_text(result)
    print('functions',len(FUNCTIONS),'types',len(TYPES),'namespaces',len(NAMESPACES),'values',len(VALUES),'total',1+sum(map(len,[FUNCTIONS,TYPES,NAMESPACES,VALUES])))
