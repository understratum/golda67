#!/usr/bin/env python3
"""Render the stage-1 syscall inventory from Golda's pinned SYS_* catalog.

This is an inventory of *known* code paths, not an automated syscall scanner or
proof that an unlisted path cannot exist.  Keep PATHS and their evidence current
when adding an operation. Run with --check in CI/review to detect stale output.
"""
from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'runtime/std_os_linux.gld'
OUTPUT = ROOT / 'docs/LINUX_SYSCALL_INVENTORY.md'
sys.path.insert(0, str(ROOT / 'tools'))
from linux_syscall_decisions import DETAILS, decisions
# Keep the pattern strict: silently skipping a changed source format is unsafe.
PATTERN = re.compile(r'^const __STD_OS_SYS_(\w+): int = if @target_os\(\) == "linux" \{ if @target_arch\(\) == "x86_64" \{ (-?\d+) \} else \{ (-?\d+) \} \} else \{ -1 \}$', re.M)

# Names below mean the particular operation's path, not unrestricted syscall
# equivalence. x86 = Linux x86-64 only, pages = all Linux ABIs, boot = backend
# behavior only; some rows have several paths with different gates.
# Evidence keys resolve in the header. Separate decisions still belong to stage 10.
PATHS = {
 'READ': ('W', 'std.os.read_some/memfd_read/inotify_read; std.fs.host_read; eventfd_read; process pipe', 'x86', 'F,P,N,I8'),
 'WRITE': ('W', 'std.os.write_some/write_all/memfd_write; std.fs.host_write; eventfd_write; print; process pipe', 'x86 + backend print', 'F,P,N,B,I8'),
 'CLOSE': ('W', 'std.os.close/socket_close/eventfd_close/pidfd_close/memfd_close/inotify_close; host_close; process cleanup', 'x86', 'F,P,N,I8'),
 'OPENAT': ('W', 'std.os.open_bytes/open_dir_bytes/create_new_bytes; std.fs.host_open/open_dir/create_new; file probes', 'x86', 'F,D,X'),
 'LSEEK': ('W', 'std.os.seek/memfd_seek; std.fs.host_seek; file_size', 'x86', 'F,X'),
 'FTRUNCATE': ('W', 'std.os.truncate/memfd_set_len; std.fs.host_truncate', 'x86', 'F'),
 'FSTAT': ('W', 'std.os.fstat_raw; std.fs.host_fstat', 'x86', 'F,M'),
 'NEWFSTATAT': ('W', 'std.os.stat_bytes/lstat_bytes (typed Statx from struct stat); std.os.lstat_raw and std.fs.host_lstat keep their own rows', 'x86', 'M,T14'),
 'STAT': ('W', 'std.os.stat_bytes (typed Statx from newfstatat(AT_FDCWD); follows the final symlink)', 'x86', 'T14'),
 'LSTAT': ('W', 'std.os.lstat_bytes (typed Statx via AT_SYMLINK_NOFOLLOW; raw lstat_raw unchanged)', 'x86', 'T14'),
 'STATX': ('W', 'std.os.statx (typed StatxFlags/StatxMask closed sets, wholly zeroed staging, copy-out only on success)', 'x86', 'T14'),
 'ACCESS': ('W', 'std.os.access_bytes (raw mode closed to F_OK/R_OK/W_OK/X_OK, real-uid kernel semantics)', 'x86', 'T14'),
 'FACCESSAT': ('W', 'std.os.faccessat_bytes (typed DirFd, mode closed, flags closed to AT_EACCESS/AT_SYMLINK_NOFOLLOW/AT_EMPTY_PATH)', 'x86', 'T14'),
 'FACCESSAT2': ('W', 'std.os.faccessat2_bytes (same closed mode/flags as faccessat; kernel evaluates the flag word)', 'x86', 'T14'),
 'STATFS': ('W', 'std.os.statfs_bytes (typed Statfs, zeroed staging, frsize>0 published-field validation)', 'x86', 'T14'),
 'FSTATFS': ('W', 'std.os.fstatfs (typed Statfs from a borrowed descriptor, fd range-checked)', 'x86', 'T14'),
 'FCHMOD': ('W', 'std.os.fchmod (raw mode closed to 0..=0o7777, borrowed descriptor)', 'x86', 'T14'),
 'FCHMODAT': ('W', 'std.os.fchmodat_bytes (path-based mode change over typed DirFd; flags closed to AT_SYMLINK_NOFOLLOW)', 'x86', 'T14'),
 'FCHOWN': ('W', 'std.os.fchown (-1 keeps uid/gid, otherwise 0..0xFFFFFFFF; EPERM/ESRCH surface)', 'x86', 'T14'),
 'FCHOWNAT': ('W', 'std.os.fchownat_bytes (path ownership over typed DirFd; flags closed to AT_SYMLINK_NOFOLLOW/AT_EMPTY_PATH)', 'x86', 'T14'),
 'LCHOWN': ('W', 'std.os.lchown_bytes (ownership change without following the final symlink)', 'x86', 'T14'),
 'MKDIRAT': ('W', 'std.os.mkdirat_bytes (dirfd variant of mkdir_bytes; mode closed to 0..=0o7777)', 'x86', 'T14'),
 'TRUNCATE': ('W', 'std.os.truncate_bytes (path-based length change; length>=0 locally; FD truncate unchanged)', 'x86', 'T14'),
 'GETDENTS64': ('W', 'std.os.read_dir; std.fs.host_read_dir', 'x86', 'F,D'),
 'MKDIR': ('W', 'std.os.mkdir_bytes; std.fs.host_mkdir', 'x86', 'D,F'),
 'UNLINKAT': ('W', 'std.os.unlink_bytes/remove_dir_bytes; std.fs.host_remove', 'x86', 'D,F'),
 'READLINKAT': ('W', 'std.os.readlink_bytes/readlinkat_bytes; bounded output, no NUL, Fd-branch dirfd check, empty path -ENOENT', 'x86', 'L'),
 'GETCWD': ('W', 'std.os.getcwd_bytes (capacity2..4096, NUL-terminated path, EINTR retry)', 'x86', 'C'),
 'UNAME': ('W', 'std.os.uname_bytes + typed UtsField helpers (fixed390-byte record, EINTR retry)', 'x86', 'C'),
 'SYMLINKAT': ('W', 'std.os.symlink_bytes/symlinkat_bytes; typed DirFd, byte paths', 'x86', 'L'),
 'LINKAT': ('W', 'std.os.link_bytes/linkat_bytes; typed DirFd and LinkFollow, raw flags closed to {0, AT_SYMLINK_FOLLOW}', 'x86', 'L'),
 'RENAME': ('H', 'std.fs.host_rename', 'x86', 'D'),
 'RENAMEAT2': ('W', 'std.os.rename_new_bytes; std.fs.host_rename_new (RENAME_NOREPLACE)', 'x86', 'D,F'),
 'CHMOD': ('H', 'std.fs.host_chmod', 'x86', 'P'),
 'MMAP': ('W', 'std.mem.map_pages; owned buffers; scheduler shared mapping', 'pages + x86 others', 'G,A,S'),
 'MPROTECT': ('W', 'std.mem.protect_pages', 'pages', 'G'),
 'MADVISE': ('W', 'std.mem.advise_pages (Normal/Random/Sequential only)', 'x86', 'G'),
 'MUNMAP': ('W', 'std.mem.unmap_pages; owned buffer cleanup', 'pages + x86 buffers', 'G,A'),
 'GETPID': ('W', 'std.os.current_pid; getpid intrinsic', 'x86', 'P,X'),
 'KILL': ('W', 'std.os.send_signal (closed signal set)', 'x86', 'P'),
 'FORK': ('H', 'std.os.run; scheduler fork', 'x86', 'P,S'),
 'EXECVE': ('H', 'std.os.run (empty environment)', 'x86', 'P'),
 'WAIT4': ('H', 'std.os.run; scheduler wait', 'x86', 'P,S'),
 'FALLOCATE': ('W', 'std.os.fallocate (FallocateFlags keep_size/punch_hole/collapse_range/zero_range/insert_range closed to kernel bits; punch requires keep_size; kinds>1 -> -EINVAL)', 'x86', 'T10'),
 'FADVISE64': ('W', 'std.os.fadvise64 (Fadvise Normal/Random/Sequential/WillNeed/DontNeed/NoReuse closed to 0..5; length 0 = to EOF)', 'x86', 'T10'),
 'SYNC_FILE_RANGE': ('W', 'std.os.sync_file_range (SyncFileRangeFlags wait_before/write/wait_after closed to 1/2/4; empty mask -> -EINVAL)', 'x86', 'T10'),
 'SENDFILE': ('W', 'std.os.sendfile (private input offset; input position untouched, seekable output position advances, short count = Ok(n))', 'x86', 'T10'),
 'COPY_FILE_RANGE': ('W', 'std.os.copy_file_range (both offsets private, flags=0, short count = Ok(n))', 'x86', 'T10'),
 'SYNCFS': ('W', 'std.os.syncfs (borrowed FD, full-fs barrier status)', 'x86', 'T10'),
 'FLOCK': ('W', 'std.os.flock (FlockMode shared/exclusive/unlock exactly one + nonblocking; LOCK_NB=4)', 'x86', 'T10'),
 'CLOCK_GETRES': ('W', 'std.os.clock_getres (closed Clock set Realtime/Monotonic/Boottime; EINTR retried)', 'x86', 'T10'),
 'CLOCK_NANOSLEEP': ('W', 'std.os.clock_nanosleep (relative only, ns>=0; EINTR surfaced without retry)', 'x86', 'T10'),
 'EPOLL_PWAIT2': ('W', 'std.os.epoll_pwait2 (Epoll handle, typed packed mask, timeout_ns -1=inf, blocked signals; ENOSYS surfaced, no fallback)', 'x86', 'T10'),
 'PREADV': ('W', 'std.os.preadv (two bounded slices, file offset by value so fd position is unchanged; EINTR retried)', 'x86', 'T13'),
 'PREADV2': ('W', 'std.os.preadv2 (preadv + RwFlags dsync/sync/nowait closed to 2/4/8; EINTR retried)', 'x86', 'T13'),
 'PWRITEV': ('W', 'std.os.pwritev (two bounded slices, file offset by value so fd position is unchanged; short write = Ok(n))', 'x86', 'T13'),
 'PWRITEV2': ('W', 'std.os.pwritev2 (pwritev + RwFlags closed subset dsync/sync/nowait)', 'x86', 'T13'),
 'SPLICE': ('W', 'std.os.splice (SpliceOff Advance/At explicit input offset; output advances, input never does with At; SpliceFlags 1/2/4; no EINTR restart)', 'x86', 'T13'),
 'TEE': ('W', 'std.os.tee (pipe-to-pipe copy without consuming the source; TeeFlags 2/4; no EINTR restart)', 'x86', 'T13'),
 'VMSPLICE': ('W', 'std.os.vmsplice (single bounded readable slice into a pipe; VmspliceFlags 2/8; no EINTR restart)', 'x86', 'T13'),
 'MSYNC': ('W', 'std.mem.msync (MsSync Sync/Async/Invalidate closed to 4/1/2; page-aligned range inside the logical mapping, else local -EINVAL)', 'x86', 'T13'),
 'MINCORE': ('W', 'std.mem.mincore (bounded residency vector, copy-out only on success, EINTR retried)', 'x86', 'T13'),
 'MLOCK': ('W', 'std.mem.mlock (page-aligned range inside mapping; EPERM/ENOMEM surface as-is, no retry)', 'x86', 'T13'),
 'MUNLOCK': ('W', 'std.mem.munlock (page-aligned range inside mapping; EPERM/ENOMEM surface as-is, no retry)', 'x86', 'T13'),
 'GETXATTR': ('W', 'std.os.xattr_path_get (user.* name revalidated, private NUL-terminated path copy, bounded output <=65536, size-0 query, EINTR retried)', 'x86', 'T16'),
 'LGETXATTR': ('W', 'std.os.xattr_lpath_get (link itself; same bounds and EINTR policy as xattr_path_get)', 'x86', 'T16'),
 'SETXATTR': ('W', 'std.os.xattr_path_set (XattrSetMode Upsert/Create/Replace closed to 0/1/2; mutation never retried)', 'x86', 'T16'),
 'LSETXATTR': ('W', 'std.os.xattr_lpath_set (link itself; closed mode flags; never retried)', 'x86', 'T16'),
 'LISTXATTR': ('W', 'std.os.xattr_path_list (bounded output <=65536, size-0 query, EINTR retried)', 'x86', 'T16'),
 'LLISTXATTR': ('W', 'std.os.xattr_lpath_list (link itself; bounded output, size-0 query, EINTR retried)', 'x86', 'T16'),
 'REMOVEXATTR': ('W', 'std.os.xattr_path_remove (user.* name; mutation never retried)', 'x86', 'T16'),
 'LREMOVEXATTR': ('W', 'std.os.xattr_lpath_remove (link itself; never retried)', 'x86', 'T16'),
 'SENDMSG': ('W', 'std.os.socket_sendmsg (two iovecs on private msghdr, msg_name=NULL, SendMsgFlags closed subset with NOSIGNAL bit, short count = Ok(n), EINTR retried)', 'x86', 'T16'),
 'RECVMSG': ('W', 'std.os.socket_recvmsg (two iovecs on private msghdr, RecvMsgFlags closed subset, no ancillary data, short count = Ok(n), EINTR retried)', 'x86', 'T16'),
 'SENDMMSG': ('W', 'std.os.socket_sendmmsg (two messages with one iovec each on private mmsghdrs, closed flags, short batch = Ok(n))', 'x86', 'T16'),
 'RECVMMSG': ('W', 'std.os.socket_recvmmsg (two messages, one iovec each, MmsgRead lengths shape-checked, no ancillary data and no timeout; without DONTWAIT it waits for both messages)', 'x86', 'T16'),
 'MEMBARRIER': ('W', 'std.os.membarrier (MembarrierCmd closed enum 0..10, flags pinned to 0, Query returns the mask verbatim)', 'x86', 'T16'),
 'MLOCK2': ('W', 'std.mem.mlock2 (onfault bool forwards MLOCK_ONFAULT; page-aligned range inside the logical mapping; kernel errors surface as-is)', 'x86', 'T16'),
 'NANOSLEEP': ('W', 'std.os.nanosleep (relative timeout ns>=0; ns==0 returns Ok(0) without a syscall; EINTR surfaced without retry, distinct from clock_nanosleep)', 'x86', 'T16'),
 'MEMFD_CREATE': ('W', 'std.os.memfd_open (fixed CLOEXEC and ALLOW_SEALING)', 'x86', 'I8'),
 'FSETXATTR': ('W', 'std.os.xattr_set (user namespace, closed flags)', 'x86', 'I8'),
 'FGETXATTR': ('W', 'std.os.xattr_get (user namespace, bounded buffer)', 'x86', 'I8'),
 'FLISTXATTR': ('W', 'std.os.xattr_list (bounded buffer)', 'x86', 'I8'),
 'FREMOVEXATTR': ('W', 'std.os.xattr_remove (user namespace)', 'x86', 'I8'),
 'INOTIFY_INIT1': ('W', 'std.os.inotify_open (nonblocking and CLOEXEC)', 'x86', 'I8'),
 'INOTIFY_ADD_WATCH': ('W', 'std.os.inotify_add (bounded path and event masks)', 'x86', 'I8'),
 'INOTIFY_RM_WATCH': ('W', 'std.os.inotify_remove', 'x86', 'I8'),
 'EPOLL_CREATE1': ('W', 'std.os.epoll_open (epoll handle, CLOEXEC)', 'x86', 'I8'),
 'EPOLL_CTL': ('W', 'std.os.epoll_add/epoll_modify/epoll_remove (typed interest)', 'x86', 'I8'),
 'EPOLL_WAIT': ('W', 'std.os.epoll_wait (private packed event buffer)', 'x86', 'I8'),
 'EPOLL_PWAIT': ('W', 'std.os.epoll_pwait (typed signal mask)', 'x86', 'I8'),
 'TIMERFD_CREATE': ('W', 'std.os.timerfd_open/timerfd_open_nonblocking (closed clock set)', 'x86', 'I8'),
 'TIMERFD_SETTIME': ('W', 'std.os.timerfd_settime (relative/absolute, non-negative ns)', 'x86', 'I8'),
 'TIMERFD_GETTIME': ('W', 'std.os.timerfd_gettime (checked TimerValue)', 'x86', 'I8'),
 'GETRANDOM': ('W', 'std.os.getrandom (typed GetrandomFlags, partial-result contract)', 'x86', 'I9'),
 'GETUID': ('W', 'std.os.getuid (closed identity query, plain non-negative int)', 'x86', 'I10'),
 'GETEUID': ('W', 'std.os.geteuid (closed effective-identity query, plain non-negative int)', 'x86', 'I10'),
 'GETGID': ('W', 'std.os.getgid (closed group query, plain non-negative int)', 'x86', 'I10'),
 'GETEGID': ('W', 'std.os.getegid (closed effective-group query, plain non-negative int)', 'x86', 'I10'),
 'GETPPID': ('W', 'std.os.getppid (plain int; parent pid in caller PID namespace, 0 only if parent outside the namespace; same-namespace orphan gets reaper pid, normally 1)', 'x86', 'I10'),
 'GETTID': ('W', 'std.os.gettid (calling thread id; numeric id proves no ownership or liveness)', 'x86', 'I10'),
 'GETPGRP': ('W', 'std.os.getpgrp (caller process group as plain int)', 'x86', 'I10'),
 'GETPGID': ('W', 'std.os.getpgid (Result; pid outside 0..=INT_MAX rejected locally, no syscall; raw helper enforces the same window; kernel ESRCH surfaced)', 'x86', 'I10'),
 'GETSID': ('W', 'std.os.getsid (Result; pid outside 0..=INT_MAX rejected locally, no syscall; raw helper enforces the same window; kernel ESRCH surfaced)', 'x86', 'I10'),
 'GETRESUID': ('W', 'std.os.getresuid (Result of ResIds triplet from a private 12-byte buffer)', 'x86', 'I10'),
 'GETRESGID': ('W', 'std.os.getresgid (Result of ResIds triplet from a private 12-byte buffer)', 'x86', 'I10'),
 'GETGROUPS': ('W', 'std.os.getgroups fill plus getgroups_count query (slot-vs-capacity checked)', 'x86', 'I10'),
 'GETRLIMIT': ('W', 'std.os.getrlimit (Result of Rlimit via prlimit64 read; the setter lives in the separate SETRLIMIT row)', 'x86', 'I10'),
 'PRLIMIT64': ('W', 'std.os.getrlimit read half: pid0, new_limit hard-wired NULL, 16-byte record', 'x86', 'I10'),
 'GETRUSAGE': ('W', 'std.os.getrusage (Result of Rusage; RUSAGE_SELF only, 144-byte kernel record)', 'x86', 'I10'),

 'UTIME': ('W', 'std.os.utime (whole-second private utimbuf, path <=4095 without interior NUL, EINTR restart)', 'x86', 'T14'),
 'UTIMES': ('W', 'std.os.utimes (private timeval[2]; usec outside [0,999999] rejected by the kernel, EINTR restart)', 'x86', 'T14'),
 'FUTIMESAT': ('W', 'std.os.futimesat (dirfd closed to -100 or [0,INT_MAX], private timeval[2], EINTR restart)', 'x86', 'T14'),
 'UTIMENSAT': ('W', 'std.os.utimensat (flags closed to {0, AT_SYMLINK_NOFOLLOW, AT_EMPTY_PATH, both}; nsec words pass through unvalidated, including UTIME_NOW/UTIME_OMIT sentinels; packed timespec[2] record)', 'x86', 'T14'),
 'OPENAT2': ('W', 'std.os.openat2 (flags closed to 0/0x41/0x241, perm <=0777, resolve closed to BENEATH|NO_MAGICLINKS|NO_SYMLINKS|NO_XDEV|IN_ROOT=0x2F; private open_how record)', 'x86', 'T14'),
 'SETPGID': ('W', 'std.os.setpgid (both words closed to [0,INT_MAX] before the syscall; EPERM/ESRCH surface unchanged)', 'x86', 'T14'),
 'SETSID': ('W', 'std.os.setsid (returns the new session id; EPERM when the caller already leads a process group)', 'x86', 'T14'),
 'SETPRIORITY': ('W', 'std.os.setpriority (same closed PriorityWhich set as getpriority; who window checked; kernel range enforcement)', 'x86', 'T14'),
 'SETRLIMIT': ('W', 'std.os.setrlimit (same closed RlimitKind mapping as getrlimit; kernel enforces soft<=hard; EPERM surfaces as-is)', 'x86', 'T14'),
 'READAHEAD': ('W', 'std.os.readahead (fd/offset/count closed to non-negative words; no position move and no byte transfer; EINTR surfaces as-is)', 'x86', 'T14'),
 'PIDFD_GETFD': ('W', 'std.os.pidfd_getfd (pidfd and target closed to [0,INT_MAX], flags hard-wired 0; EPERM surfaces without creating a descriptor)', 'x86', 'T14'),
 'FUTEX': ('W', 'std.mem.futex_wake (mapped-slot u32 owner pins the address; count <0 or >INT_MAX -> -EINVAL; wake 0 = 0)', 'x86', 'T14'),
 'FUTEX_WAITV': ('W', 'std.mem.futex_waitv (single entry, private FUTEX_32 waiter; val must pack u32, offset %4 and off+4<=capacity else -EINVAL; count <0 or >INT_MAX -> -EINVAL; val mismatch -> -EAGAIN; timeout -> -ETIMEDOUT)', 'x86', 'T14'),
 'EXECVEAT': ('H', 'std.os.run_at (dirfd-relative synchronous runner over execveat with AT_EMPTY_PATH fallback; closed stdin/stdout/stderr words, empty environment, same status decoding as run)', 'x86', 'T14'),

 'FCNTL': ('W', 'std.os.dup_cloexec, memfd_seals/memfd_add_seal, socket_nonblocking/eventfd_nonblocking; process runner validates/duplicates descriptors', 'x86', 'P,N,I8,FD'),
 'DUP': ('H', 'std.os.dup_cloexec uses fcntl F_DUPFD_CLOEXEC, not dup', 'x86', 'FD'),
 'DUP3': ('W', 'std.os.dup3_cloexec (fixed O_CLOEXEC)', 'x86', 'FD'),
 'PIPE': ('H', 'std.os.pipe uses pipe2 (fixed CLOEXEC)', 'x86', 'FD'),
 'PIPE2': ('W', 'std.os.pipe (CLOEXEC, optional NONBLOCK); process runner', 'x86', 'FD,P'),
 'PREAD64': ('W', 'std.os.pread, checked byte slice', 'x86', 'FD'),
 'PWRITE64': ('W', 'std.os.pwrite, checked byte slice', 'x86', 'FD'),
 'READV': ('W', 'std.os.readv2, exactly two checked byte slices', 'x86', 'FD'),
 'WRITEV': ('W', 'std.os.writev2, exactly two checked byte slices', 'x86', 'FD'),
 'FSYNC': ('W', 'std.os.fsync', 'x86', 'FD'),
 'FDATASYNC': ('W', 'std.os.fdatasync', 'x86', 'FD'),
 'DUP2': ('I', 'process runner stdio setup', 'x86', 'P'),
 'CLOSE_RANGE': ('I', 'process runner sets CLOEXEC', 'x86', 'P'),
 'EXIT_GROUP': ('H', 'exit intrinsic and backend termination; process runner failure', 'all backend', 'P,B'),
 'CLOCK_GETTIME': ('W', 'std.os.clock_gettime (realtime/monotonic/boottime); std.time.host_clock_read; clock_ns', 'x86 facade; other backend paths separate', 'T,B'),
 'PPOLL': ('W', 'std.os.sleep_ms/poll_one/poll_many; scheduler io_poll', 'x86', 'T,S'),
 'SOCKET': ('W', 'std.os.socket_open/socket_open_ipv6 (IPv4/IPv6 stream/datagram)', 'x86', 'N'),
 'CONNECT': ('W', 'std.os.socket_connect_ipv4/socket_connect_ipv6/socket_disconnect', 'x86', 'N'),
 'BIND': ('W', 'std.os.socket_bind_ipv4/socket_bind_ipv6', 'x86', 'N'),
 'LISTEN': ('W', 'std.os.socket_listen', 'x86', 'N'),
 'ACCEPT4': ('W', 'std.os.socket_accept (CLOEXEC)', 'x86', 'N'),
 'SOCKETPAIR': ('W', 'std.os.socket_pair (Unix stream)', 'x86', 'N'),
 'SETSOCKOPT': ('W', 'std.os.socket_option/socket_extra_option/socket_timeout/socket_ip_option/socket_multicast_ipv4/socket_multicast_ipv6/socket_multicast_interface_ipv4/socket_multicast_interface_ipv6', 'x86', 'N'),
 'GETSOCKOPT': ('W', 'std.os.socket_error (SO_ERROR)', 'x86', 'N'),
 'GETSOCKNAME': ('W', 'std.os.socket_local_ipv4/socket_local_ipv6', 'x86', 'N'),
 'GETPEERNAME': ('W', 'std.os.socket_peer_ipv4/socket_peer_ipv6', 'x86', 'N'),
 'SENDTO': ('W', 'std.os.socket_send/socket_send_all/socket_send_to_ipv4/socket_send_to_ipv6 (MSG_NOSIGNAL)', 'x86', 'N'),
 'SHUTDOWN': ('W', 'std.os.socket_shutdown (closed direction)', 'x86', 'N'),
 'RECVFROM': ('W', 'std.os.socket_recv/socket_recv_from_ipv4/socket_recv_from_ipv6', 'x86', 'N'),
 'EVENTFD2': ('W', 'std.os.eventfd_open/open_nonblocking (counter/semaphore)', 'x86', 'N'),
 'PIDFD_OPEN': ('W', 'std.os.pidfd_open (kernel-dependent)', 'x86', 'N'),
 'PIDFD_SEND_SIGNAL': ('W', 'std.os.pidfd_send_signal', 'x86', 'N'),
 'SCHED_GETAFFINITY': ('I', 'scheduler worker count', 'x86', 'S'),
 'GETCPU': ('W', 'std.os.getcpu (CpuLocation, tcache=NULL, EINTR retry)', 'x86', 'Q'),
 'SYSINFO': ('W', 'std.os.sysinfo (fixed 112-byte record, private staging, EINTR retry)', 'x86', 'Q'),
 'TIMES': ('W', 'std.os.times (ProcessTimes ticks, errno-range decode, EINTR retry)', 'x86', 'Q'),
 'GETPRIORITY': ('W', 'std.os.getpriority (PriorityWhich closed set, nice = 20 - raw, EINTR retry)', 'x86', 'Q'),
 'IOPRIO_GET': ('W', 'std.os.ioprio_get (IoPrioWhich/IoPrioClass closed sets, packed decode, EINTR retry)', 'x86', 'Q'),
 'SCHED_GETSCHEDULER': ('W', 'std.os.sched_getscheduler (SchedPolicy closed set, reset_on_fork int 0/1, EINTR retry)', 'x86', 'Q'),
 'SCHED_GETPARAM': ('W', 'std.os.sched_getparam (4-byte priority record, private staging, EINTR retry)', 'x86', 'Q'),
 'SCHED_GET_PRIORITY_MAX': ('W', 'std.os.sched_get_priority_max (SchedPolicy closed set, EINTR retry)', 'x86', 'Q'),
 'SCHED_GET_PRIORITY_MIN': ('W', 'std.os.sched_get_priority_min (SchedPolicy closed set, EINTR retry)', 'x86', 'Q'),
 'SCHED_RR_GET_INTERVAL': ('W', 'std.os.sched_rr_get_interval (validated Timespec, EINTR retry)', 'x86', 'Q'),
 'SCHED_GETATTR': ('W', 'std.os.sched_getattr (56-byte request flags=0; sign-extended i32 nice; returned SCHED_FLAG_ALL flags accepted, unknown bits -EIO; reported size 48..56; EINTR retry)', 'x86', 'Q'),
 'CAPGET': ('W', 'std.os.capget (version 3, 64 capabilities, EINTR retry)', 'x86', 'Q'),
 'RT_SIGPROCMASK': ('W', 'std.os.sigprocmask (SigHow closed set, private 8-byte oset staging, no EINTR restart)', 'x86', 'T15'),
 'RT_SIGPENDING': ('W', 'std.os.sigpending (private 8-byte pending decode, no EINTR path)', 'x86', 'T15'),
 'RT_SIGSUSPEND': ('W', 'std.os.sigsuspend (temporary mask swap, -EINTR published as Ok(0), never restarted)', 'x86', 'T15'),
 'RT_SIGTIMEDWAIT': ('W', 'std.os.sigtimedwait (consume Ok(n)/expiry Ok(0)/interrupt Err(-4), local Timespec domain)', 'x86', 'T15'),
 'RT_SIGQUEUEINFO': ('W', 'std.os.sigqueue (SI_QUEUE private siginfo with caller pid/uid identity, no restart)', 'x86', 'T15'),
 'RT_TGSIGQUEUEINFO': ('W', 'std.os.tgsigqueue (thread-directed SI_QUEUE, tgid/tid 1..INT_MAX, no restart)', 'x86', 'T15'),
 'TGKILL': ('W', 'std.os.tgkill (thread-directed send, tgid/tid 1..INT_MAX, EPERM surfaces, no restart)', 'x86', 'T15'),
 'SIGNALFD4': ('W', 'std.os.signalfd (SFD_CLOEXEC always, closed SFD_NONBLOCK choice, private mask staging)', 'x86', 'T15'),
 'PSELECT6': ('W', 'std.os.pselect (64 descriptors, closed interest, atomic mask swap, local 416-byte staging)', 'x86', 'T15'),
 'WAITID': ('W', 'std.os.waitid (closed WaitTarget/WaitFlags, private 128-byte infop decode, ECHILD surfaces)', 'x86', 'T15'),
 'SCHED_YIELD': ('W', 'std.os.sched_yield (kernel returns 0; no EINTR path)', 'x86', 'T15'),
 'SCHED_SETPARAM': ('W', 'std.os.sched_setparam (priority 0..99 local domain, per-policy kernel rule surfaces)', 'x86', 'T15'),
 'SCHED_SETSCHEDULER': ('W', 'std.os.sched_setscheduler (SchedPolicy closed set, EPERM surfaces, no restart)', 'x86', 'T15'),
 'SCHED_SETAFFINITY': ('W', 'std.os.sched_setaffinity (bounded CPU list, EINVAL/ESRCH surface, no restart)', 'x86', 'T15'),
 'SCHED_SETATTR': ('W', 'std.os.sched_setattr (versioned SchedAttr, size/flags validated, private staging)', 'x86', 'T15'),
}

# Restricted families are explicitly out of the current facade. These are
# present-state decisions, not a permanent ban; review before adding a typed API.
DEFERRED = {
    'BPF': 'Нет общего API: verifier, privileges и typed memory policy',
    'PTRACE': 'Нет общего API: управление и память другого процесса',
    'IOCTL': 'Нет общего API: device-specific layout и request encoding',
    'IO_URING_SETUP': 'Нет общего API: shared rings и ownership',
    'IO_URING_ENTER': 'Нет общего API: shared rings и ownership',
    'IO_URING_REGISTER': 'Нет общего API: registered resources и ownership',
    'MOUNT': 'Нет общего API: privileges, namespaces и platform policy',
    'UMOUNT2': 'Нет общего API: privileges, namespaces и platform policy',
    'PIVOT_ROOT': 'Нет общего API: privileges и process-wide state',
    'UNSHARE': 'Нет общего API: namespaces и process-wide state',
    'SETNS': 'Нет общего API: namespaces и process-wide state',
    'PERF_EVENT_OPEN': 'Нет общего API: perf-specific ABI и permissions',
    'INIT_MODULE': 'Нет общего API: управление модулями ядра',
    'FINIT_MODULE': 'Нет общего API: управление модулями ядра',
    'DELETE_MODULE': 'Нет общего API: управление модулями ядра',
    '_SYSCTL': 'x86 таблица помечает sys_ni_syscall; typed API нет',
}

HEADER = '''# Linux syscall inventory — этап 1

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
**N** `tests/std_os_linux_tests.rs`; **FD** `tests/linux_fd_io_tests.rs`; **I8** `tests/linux_specialized_stage8_tests.rs`, `tests/linux_inotify_stage8_tests.rs`, `tests/linux_xattr_stage8_tests.rs`, `tests/linux_epoll_timerfd_tests.rs`; **I9** `tests/linux_getrandom_tests.rs`; **I10** `tests/linux_identity_tests.rs`; **T10** `tests/linux_alloc_time_stage10_tests.rs`; **T13** `tests/linux_vector_io_stage13_tests.rs`; **T16** `tests/linux_xattr_msg_tests.rs`; **T14** `tests/linux_paths_meta_tests.rs`, `tests/linux_process_time_stage14_tests.rs`; **T15** `tests/linux_signal_wait_sched_tests.rs`; **Q** `tests/linux_sysinfo_sched_tests.rs`; **T** `tests/clock_runtime_tests.rs`,`tests/std_os_linux_tests.rs`; **G** `tests/page_mapping_runtime_tests.rs`;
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
'''


def catalog() -> list[tuple[str, int, int]]:
    text = SOURCE.read_text(encoding='utf-8')
    rows = [(name, int(x86), int(generic)) for name, x86, generic in PATTERN.findall(text)]
    declared = re.findall(r'^const __STD_OS_SYS_(\w+):', text, re.M)
    if len(rows) != len(declared) or len(set(declared)) != len(declared):
        raise ValueError('unparsed or duplicate SYS_* declaration')
    if (len(rows), sum(x >= 0 for _, x, _ in rows), sum(g >= 0 for _, _, g in rows)) != (362, 362, 299):
        raise ValueError('catalog counts changed: review baseline and inventory before updating')
    if (set(PATHS) | set(DEFERRED)) - {name for name, _, _ in rows}:
        raise ValueError('inventory references absent SYS_*')
    plans = decisions()
    categories = [set(PATHS), set(DEFERRED), set(plans)]
    for i, first in enumerate(categories):
        if any(first & other for other in categories[i + 1:]):
            raise ValueError('duplicate classification')
    declared = {name for name, _, _ in rows}
    if set.union(*categories) != declared:
        raise ValueError('unclassified or unknown syscall: ' + repr(sorted(declared ^ set.union(*categories))))
    if set(DETAILS) - set(plans):
        raise ValueError('details must refer to a planned or excluded syscall')
    return sorted(rows)


def render() -> str:
    lines = [HEADER.rstrip()]
    golda = {name: (x, g) for name, x, g in catalog()}
    baseline = json.loads((ROOT / 'docs/LINUX_UAPI_6_1_174_SYSCALLS.json').read_text())
    arches = ('x86_64', 'aarch64', 'riscv64')
    names = sorted(set(golda).union(*(baseline[a] for a in arches)))
    for name in names:
        if name in PATHS:
            state, path, gate, evidence = PATHS[name]
        elif name in DEFERRED:
            state, path, gate, evidence = 'D', DEFERRED[name], '—', 'policy'
        elif name in decisions():
            state, path = decisions()[name]
            if name in DETAILS:
                path += '; ' + DETAILS[name]
            gate, evidence = '—', 'design'
        else:
            # Only entries exclusive to a currently experimental ABI may land here.
            if name in golda or name in baseline['x86_64']:
                raise ValueError(f'unclassified x86 syscall {name}')
            state, path, gate, evidence = 'X', 'Экспериментальный ABI: отдельное решение при поддержке RISC-V64', '—', 'UAPI'
        if name in baseline['x86_64_ni']:
            path += '; x86 UAPI table: sys_ni_syscall'
        values = []
        for idx, arch in enumerate(arches):
            number = baseline[arch].get(name, -1)
            golda_number = golda.get(name, (-1, -1))[0 if idx == 0 else 1]
            display = str(number) if number >= 0 else '—'
            if number != golda_number:
                display += '†'
            values.append(display)
        lines.append(f'| `{name}` | {values[0]} | {values[1]} | {values[2]} | {state} | {path} | {gate} | {evidence} |')
    lines.append('')
    return '\n'.join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--check', action='store_true')
    args = parser.parse_args()
    result = render()
    if args.check:
        if not OUTPUT.exists() or OUTPUT.read_text(encoding='utf-8') != result:
            print(f'{OUTPUT.relative_to(ROOT)} is stale; regenerate it', file=sys.stderr)
            return 1
    else:
        OUTPUT.write_text(result, encoding='utf-8')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
