"""Real clone-time pidfd and exact waitid experiments, not a public API.

The private helpers do not establish callback confinement, fd ownership,
SIGCHLD policy stability, progress, or optimizer preservation. This fixture
runs each clone from a single-threaded disposable process.
"""
import ctypes
import errno
import fcntl
import mmap
import os
import signal
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
# Bound native waits without scheduler sleeps or periodic polling.
signal.alarm(10)
# An independently issued raw clone+waitid probes kernel and sandbox policy.
# A recognized unsupported result is a skip, not positive evidence. If the
# probe succeeds, the helper must succeed too; implementation errors cannot
# be hidden as a capability skip.
libc = ctypes.CDLL(None, use_errno=True)
libc.syscall.restype = ctypes.c_long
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

clone, join = helper(sys.argv[1], 2), helper(sys.argv[2], 2)
slots = (ctypes.c_longlong * 2)(0, -1)
pid_addr, fd_addr = ctypes.addressof(slots), ctypes.addressof(slots) + 8

for a, b in [(0, fd_addr), (pid_addr, 0), (pid_addr + 1, fd_addr),
             (pid_addr, fd_addr + 1), (pid_addr, pid_addr)]:
    assert clone(a, b) == -errno.EINVAL and list(slots) == [0, -1]
slots[0] = 12
assert clone(pid_addr, fd_addr) == -errno.EINVAL and list(slots) == [12, -1]
slots[0], slots[1] = 0, 0
assert clone(pid_addr, fd_addr) == -errno.EINVAL and list(slots) == [0, 0]
slots[1] = -1
for fd, pid in [(-1, 1), (1 << 31, 1), (0, 0), (0, -1), (0, 1 << 31)]:
    assert join(fd, pid) == -errno.EINVAL

for mode in ('success', 'abnormal', 'signal', 'reaped', 'wrong_pid', 'sigignore'):
    slots[0], slots[1] = 0, -1
    if mode == 'sigignore':
        signal.signal(signal.SIGCHLD, signal.SIG_IGN)
    pid = clone(pid_addr, fd_addr)
    if pid == 0:
        # Child holds only its fork snapshot of the PID table. No source code,
        # other threads or Python cleanup run after exit_group.
        if list(slots) != [0, -1]:
            os._exit(99)
        if mode == 'signal':
            os.kill(os.getpid(), signal.SIGTERM)
            os._exit(98)
        os._exit(42 if mode == 'abnormal' else 0)
    assert pid > 0 and slots[0] == pid and slots[1] >= 0, (mode, pid, list(slots))
    fd = slots[1]
    try:
        assert fcntl.fcntl(fd, fcntl.F_GETFD) & fcntl.FD_CLOEXEC
        if mode == 'reaped':
            actual, status = os.waitpid(pid, 0)
            assert actual == pid and os.WIFEXITED(status)
            assert join(fd, pid) == -errno.ECHILD
        elif mode == 'sigignore':
            # Linux auto-reaps; an identity handle does not override SIGCHLD
            # policy and must not convert ECHILD into a successful join.
            assert join(fd, pid) == -errno.ECHILD
        elif mode == 'wrong_pid':
            assert join(fd, pid + 1) == -errno.EIO
            assert join(fd, pid) == -errno.ECHILD
        elif mode in ('abnormal', 'signal'):
            assert join(fd, pid) == -errno.EIO
            assert join(fd, pid) == -errno.ECHILD
        else:
            assert join(fd, pid) == 0
            assert join(fd, pid) == -errno.ECHILD
    finally:
        os.close(fd)
        if mode == 'sigignore':
            signal.signal(signal.SIGCHLD, signal.SIG_DFL)
        try:
            reaped, _ = os.waitpid(pid, os.WNOHANG)
            if reaped == 0:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
        except (ChildProcessError, ProcessLookupError):
            pass

# FD 0 is a valid pidfd when stdin is closed. Exercise in a disposable
# process without altering the fixture's own stdio or using sleep polling.
probe = os.fork()
if probe == 0:
    try:
        try:
            os.close(0)
        except OSError as exc:
            if exc.errno != errno.EBADF:
                raise
        values = (ctypes.c_longlong * 2)(0, -1)
        child = clone(ctypes.addressof(values), ctypes.addressof(values) + 8)
        if child == 0:
            os._exit(0)
        if child <= 0 or values[0] != child or values[1] != 0:
            os._exit(2)
        result = join(0, child)
        os.close(0)
        os._exit(0 if result == 0 else 3)
    except BaseException:
        os._exit(4)
_, status = os.waitpid(probe, 0)
assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status

# Without CLONE_FILES the clone-time descriptor is installed in the parent's
# table, not retroactively in the child's table. Communicate its number through
# a pre-existing pipe and let the real child check it, without time-based waits.
reader, writer = os.pipe()
values = (ctypes.c_longlong * 2)(0, -1)
child = clone(ctypes.addressof(values), ctypes.addressof(values) + 8)
if child == 0:
    try:
        os.close(writer)
        data = os.read(reader, 32)
        os.close(reader)
        number = int(data.decode('ascii'))
        try:
            fcntl.fcntl(number, fcntl.F_GETFD)
        except OSError as exc:
            os._exit(0 if exc.errno == errno.EBADF else 3)
        os._exit(4)
    except BaseException:
        os._exit(5)
assert child > 0 and values[0] == child and values[1] >= 0
os.close(reader)
try:
    data = str(values[1]).encode('ascii')
    assert os.write(writer, data) == len(data)
    os.close(writer)
    writer = -1
    assert join(values[1], child) == 0
finally:
    if writer >= 0:
        os.close(writer)
    os.close(values[1])
    try:
        reaped, _ = os.waitpid(child, os.WNOHANG)
        if reaped == 0:
            os.kill(child, signal.SIGKILL)
            os.waitpid(child, 0)
    except (ChildProcessError, ProcessLookupError):
        pass

# A private table join never treats an error as evidence of termination. It
# continues to later children, preserves every descriptor for caller cleanup,
# and clears only a verified zero-status PID. Guard both table boundaries.
join_all = helper(sys.argv[3], 2)
assert join_all(0, 0) == 0
assert join_all(0, 1) == -errno.EINVAL
assert join_all(0, -1) == -errno.EINVAL
assert join_all(0, 65) == -errno.EINVAL
guarded = (ctypes.c_longlong * 130)(*([0x12345678] + [0, -1] * 64 + [0x23456789]))
base = ctypes.addressof(guarded) + 8
assert join_all(base + 1, 1) == -errno.EINVAL
assert join_all(base, 64) == 0
children = []
def table_child(index, exit_code):
    pair = (ctypes.c_longlong * 2)(0, -1)
    pid = clone(ctypes.addressof(pair), ctypes.addressof(pair) + 8)
    if pid == 0:
        os._exit(exit_code)
    assert pid > 0 and pair[0] == pid and pair[1] >= 0
    guarded[1 + 2 * index], guarded[2 + 2 * index] = pid, pair[1]
    children.append((pid, pair[1]))
    return pid
try:
    lost = table_child(0, 0)
    assert os.waitpid(lost, 0)[0] == lost
    table_child(31, 7)
    table_child(63, 0)
    assert join_all(base, 64) == -errno.ECHILD
    assert guarded[1] == lost and guarded[63] == children[1][0]
    assert guarded[127] == 0
    assert guarded[0] == 0x12345678 and guarded[129] == 0x23456789
    for index, (pid, fd) in zip((0, 31, 63), children):
        assert guarded[2 + 2 * index] == fd
        assert fcntl.fcntl(fd, fcntl.F_GETFD) & fcntl.FD_CLOEXEC
        try:
            os.waitpid(pid, os.WNOHANG)
            raise AssertionError('table child was not reaped')
        except ChildProcessError:
            pass
    # Retained errors are not safe to retry as if still live: abnormal exit
    # was already consumed. Clear manually only in this isolated fixture.
    guarded[1] = guarded[63] = 0
    guarded[1 + 2 * 4] = -9
    guarded[2 + 2 * 4] = -1
    assert join_all(base, 64) == -errno.EINVAL
    assert guarded[1 + 2 * 4] == -9 and guarded[2 + 2 * 4] == -1
finally:
    for pid, fd in children:
        os.close(fd)
        try:
            reaped, _ = os.waitpid(pid, os.WNOHANG)
            if reaped == 0:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
        except (ChildProcessError, ProcessLookupError):
            pass

# fd 0 is a live pidfd for the table as well as for the exact wait helper.
probe = os.fork()
if probe == 0:
    try:
        try:
            os.close(0)
        except OSError as exc:
            if exc.errno != errno.EBADF:
                raise
        pair = (ctypes.c_longlong * 2)(0, -1)
        pid = clone(ctypes.addressof(pair), ctypes.addressof(pair) + 8)
        if pid == 0:
            os._exit(0)
        if pid <= 0 or list(pair) != [pid, 0]:
            os._exit(2)
        result = join_all(ctypes.addressof(pair), 1)
        good = result == 0 and list(pair) == [0, 0] and fcntl.fcntl(0, fcntl.F_GETFD) >= 0
        os.close(0)
        os._exit(0 if good else 3)
    except BaseException:
        os._exit(4)
_, status = os.waitpid(probe, 0)
assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status

# EIO from an abnormal exit must survive an otherwise successful later join.
guarded[1 + 2 * 4] = 0
children = []
try:
    abnormal = table_child(2, 7)
    normal = table_child(3, 0)
    assert join_all(base, 64) == -errno.EIO
    assert guarded[5] == abnormal and guarded[7] == 0
    for _, fd in children:
        assert fcntl.fcntl(fd, fcntl.F_GETFD) >= 0
finally:
    for pid, fd in children:
        os.close(fd)
        try:
            reaped, _ = os.waitpid(pid, os.WNOHANG)
            if reaped == 0:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
        except (ChildProcessError, ProcessLookupError):
            pass

# A later clone inherits pidfds that already existed in the parent's table.
# They are separate descriptor-table entries, but still refer to the same
# kernel objects. CLOEXEC is not confinement prior to exec.
reader, writer = os.pipe()
first_pair = (ctypes.c_longlong * 2)(0, -1)
first = clone(ctypes.addressof(first_pair), ctypes.addressof(first_pair) + 8)
if first == 0:
    os.close(writer)
    os.read(reader, 1)
    os._exit(0)
assert first > 0 and first_pair[0] == first and first_pair[1] >= 0
second_pair = (ctypes.c_longlong * 2)(0, -1)
second = clone(ctypes.addressof(second_pair), ctypes.addressof(second_pair) + 8)
if second == 0:
    try:
        os.close(reader)
        os.close(writer)
        flags = fcntl.fcntl(first_pair[1], fcntl.F_GETFD)
        os._exit(0 if flags & fcntl.FD_CLOEXEC else 2)
    except BaseException:
        os._exit(3)
assert second > 0 and second_pair[0] == second and second_pair[1] >= 0
os.close(reader)
try:
    assert join(second_pair[1], second) == 0
    assert os.write(writer, b'x') == 1
    os.close(writer)
    writer = -1
    assert join(first_pair[1], first) == 0
finally:
    if writer >= 0:
        os.close(writer)
    for pid, fd in ((first, first_pair[1]), (second, second_pair[1])):
        os.close(fd)
        try:
            reaped, _ = os.waitpid(pid, os.WNOHANG)
            if reaped == 0:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
        except (ChildProcessError, ProcessLookupError):
            pass
