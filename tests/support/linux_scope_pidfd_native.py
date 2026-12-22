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
