"""Native contract test for the private descriptor-cleanup helper.

argv: close_pidfds hex, clone_pidfd_registered hex, wait_pidfd_all hex.
Runs in a single-threaded disposable process with SIGCHLD=DFL. A recognized
unsupported kernel/sandbox probe skips (77); otherwise every assertion below
is real evidence about the helper, not about a public API.
"""
import ctypes
import errno
import fcntl
import mmap
import os
import signal
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
signal.alarm(10)
libc = ctypes.CDLL(None, use_errno=True)
libc.syscall.restype = ctypes.c_long
# Independent raw probe of clone(CLONE_PIDFD|SIGCHLD) + waitid(P_PIDFD).
probe_fd = ctypes.c_int(-1)
probe_pid = libc.syscall(56, 0x1011, 0, ctypes.byref(probe_fd), 0, 0)
if probe_pid == 0:
    os._exit(0)
if probe_pid < 0:
    error = ctypes.get_errno()
    if error in (errno.ENOSYS, errno.EINVAL, errno.EPERM):
        print(f'SKIP clone CLONE_PIDFD unavailable errno={error}', flush=True)
        sys.exit(77)
    raise OSError(error, 'clone pidfd probe')
try:
    info = os.waitid(getattr(os, 'P_PIDFD', 3), probe_fd.value, os.WEXITED)
    assert info.si_pid == probe_pid and info.si_code == os.CLD_EXITED and info.si_status == 0
except OSError as exc:
    os.waitpid(probe_pid, 0)
    if exc.errno in (errno.ENOSYS, errno.EINVAL, errno.EPERM):
        print(f'SKIP waitid P_PIDFD unavailable errno={exc.errno}', flush=True)
        sys.exit(77)
    raise
finally:
    os.close(probe_fd.value)

buffers = []
def helper(text, argc):
    code = bytes.fromhex(text)
    memory = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    memory.write(code)
    buffers.append(memory)
    address = ctypes.addressof(ctypes.c_char.from_buffer(memory))
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(address)

close_all, clone, join_all = (helper(sys.argv[1], 2), helper(sys.argv[2], 2),
                              helper(sys.argv[3], 2))
PAIR = 16

def fresh(count):
    buf = (ctypes.c_longlong * (2 * count))()
    for i in range(count):
        buf[2 * i], buf[2 * i + 1] = 0, -1
    return buf

def open_fds(buf, count):
    return [buf[2 * i + 1] for i in range(count) if buf[2 * i + 1] >= 0]

def is_open(fd):
    try:
        fcntl.fcntl(fd, fcntl.F_GETFD)
        return True
    except OSError:
        return False

def fdcount():
    return len(os.listdir('/proc/self/fd'))

# Argument validation happens before any close can run; count zero is a
# no-op that needs no table at all.
assert close_all(0, 0) == 0
for args in [(0, 65), (0, 1), (1, 1)]:  # out-of-range count, null table, misaligned table
    assert close_all(*args) == -errno.EINVAL
buf = fresh(1)
assert close_all(ctypes.addressof(buf) + 1, 1) == -errno.EINVAL

# Success: after exact joins every descriptor is closed exactly once and the
# table returns to its initial zero/-1 state.
before = fdcount()
buf = fresh(2)
pid0 = clone(ctypes.addressof(buf), ctypes.addressof(buf) + 8)
if pid0 == 0:
    os._exit(0)
pid1 = clone(ctypes.addressof(buf) + PAIR, ctypes.addressof(buf) + PAIR + 8)
if pid1 == 0:
    os._exit(0)
assert pid0 > 0 and pid1 > 0
fds = open_fds(buf, 2)
assert len(fds) == 2 and all(is_open(fd) for fd in fds), fds
assert join_all(ctypes.addressof(buf), 2) == 0
assert [buf[0], buf[2]] == [0, 0]
assert close_all(ctypes.addressof(buf), 2) == 0
assert list(buf) == [0, -1, 0, -1], list(buf)
assert not any(is_open(fd) for fd in fds), fds
assert fdcount() == before, (before, fdcount())
# Closing again is a no-op, not a double close.
assert close_all(ctypes.addressof(buf), 2) == 0
assert fdcount() == before

# A forged nonzero PID blocks the entire pass: the whole table is validated
# first, so a valid open descriptor in an earlier slot is NOT closed.
buf = fresh(2)
pid = clone(ctypes.addressof(buf), ctypes.addressof(buf) + 8)
if pid == 0:
    os._exit(0)
assert join_all(ctypes.addressof(buf), 2) == 0  # pair1 PID 0 is a no-op
good_fd = buf[1]
assert is_open(good_fd)
buf[2] = 7  # forge a nonzero PID in the second pair
assert close_all(ctypes.addressof(buf), 2) == -errno.EINVAL
assert buf[2] == 7 and buf[3] == -1, list(buf)
assert is_open(good_fd), 'forged record must not trigger a partial cleanup'
# good_fd is intentionally still open: the forged record blocked the pass.
assert fdcount() == before + 1, (before, fdcount())
# The unforgeable range checks: no out-of-range descriptor number is ever
# passed to close.
buf[2] = 0
buf[3] = -5
assert close_all(ctypes.addressof(buf), 2) == -errno.EINVAL
assert buf[3] == -5, list(buf)
buf[3] = 1 << 33
assert close_all(ctypes.addressof(buf), 2) == -errno.EINVAL
assert buf[3] == 1 << 33, list(buf)
buf[3] = good_fd  # restore a real, still-open descriptor into pair1
buf[1] = -1       # single owner: pair0 no longer records the same descriptor
assert close_all(ctypes.addressof(buf), 2) == 0
assert not is_open(good_fd)
assert list(buf) == [0, -1, 0, -1], list(buf)
assert fdcount() == before, (before, fdcount())

# A descriptor closed behind the helper's back: close reports EBADF and the
# stale slot is retained (its state is unknown; retrying could close an
# unrelated reused number).
buf = fresh(1)
pid = clone(ctypes.addressof(buf), ctypes.addressof(buf) + 8)
if pid == 0:
    os._exit(0)
assert join_all(ctypes.addressof(buf), 1) == 0
stale = buf[1]
os.close(stale)
assert not is_open(stale)
assert close_all(ctypes.addressof(buf), 1) == -errno.EBADF
assert buf[1] == stale, list(buf)
assert fdcount() == before, (before, fdcount())

# Unknown lifecycle is never a cleanup permit: a live (unjoined) child's
# pair must be rejected without closing its descriptor.
buf = fresh(1)
pid = clone(ctypes.addressof(buf), ctypes.addressof(buf) + 8)
if pid == 0:
    os._exit(0)
assert buf[0] == pid and buf[1] >= 0
assert close_all(ctypes.addressof(buf), 1) == -errno.EINVAL
assert buf[0] == pid and is_open(buf[1]), list(buf)
assert join_all(ctypes.addressof(buf), 1) == 0
assert close_all(ctypes.addressof(buf), 1) == 0
assert list(buf) == [0, -1], list(buf)
assert fdcount() == before, (before, fdcount())
