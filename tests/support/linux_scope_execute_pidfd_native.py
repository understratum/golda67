"""Native test of the private, unexposed pidfd complete-scope composition.

The callback and output pointer are trusted by this harness; this does not
establish that the compiler can safely provide either one to user programs.
Unlike the waitpid composition, an abnormal worker exit retains its pair and
must fail-stop the process (103) instead of returning the ambiguity, and
every successful run must leave the descriptor table unchanged (all
clone-time pidfds closed exactly once).
"""
import ctypes
import errno
import mmap
import os
import signal
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
# Bound native waits without scheduler sleeps or periodic polling.
signal.alarm(20)
# Independent raw probe: a recognized unsupported kernel/sandbox result is
# a skip (77), never positive evidence.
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
def address(text):
    code = bytes.fromhex(text)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    return ctypes.addressof(ctypes.c_char.from_buffer(buf))

execute = ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * 4))(address(sys.argv[1]))
worker = address('f0ff0731c0c3')  # lock inc dword [rdi]; return 0
abnormal = address('b801000000c3') # return 1; worker exits abnormally
result = ctypes.c_longlong(-999)
output = ctypes.addressof(result)

def fdcount():
    return len(os.listdir('/proc/self/fd'))

def call(initial, count, callback=worker):
    result.value = -999
    status = execute(initial, count, callback, output)
    return status, result.value

assert call(0xffffffff, 0) == (0, 0xffffffff)
assert call(7, 4) == (0, 11)
assert call(0, 16) == (0, 16)
assert call(0x100000000, 1) == (-errno.EINVAL, -999)
assert call(-1, 1) == (-errno.EINVAL, -999)
assert call(0, -1) == (-errno.EINVAL, -999)
assert call(0, 65) == (-errno.EINVAL, -999)
assert call(0, 1, 0) == (-errno.EINVAL, -999)
assert execute(0, 1, worker, 0) == -errno.EINVAL
assert execute(0, 1, worker, output + 1) == (-errno.EINVAL)

# Descriptor accounting: successful runs close every clone-time pidfd they
# created; no descriptor may leak from the composition.
before = fdcount()
assert call(0, 4) == (0, 4)
assert fdcount() == before, (before, fdcount())
assert call(3, 64) == (0, 67)
assert fdcount() == before, (before, fdcount())

# An abnormal worker exit consumes an ambiguous waitid result: the pair is
# retained and the composition must fail-stop (103), never return a value.
pid = os.fork()
if pid == 0:
    status = execute(0, 2, abnormal, output)
    os._exit(2)  # must not return
_, status = os.waitpid(pid, 0)
assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 103, status

# Exact joins must not consume an unrelated, already-exited child.
other = os.fork()
if other == 0:
    os._exit(37)
assert call(0, 2) == (0, 2)
found, status = os.waitpid(other, 0)
assert found == other and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 37
assert fdcount() == before, (before, fdcount())

old = signal.signal(signal.SIGCHLD, signal.SIG_IGN)
try:
    assert call(0, 2) == (-errno.EINVAL, -999)
finally:
    signal.signal(signal.SIGCHLD, old)

# fd-number edge: with descriptor 0 closed, clone may hand out fd 0 and the
# close pass must release it again without touching unrelated descriptors.
os.close(0)
try:
    fresh = fdcount()
    assert call(0, 3) == (0, 3)
    assert fdcount() == fresh, (fresh, fdcount())
finally:
    devnull = os.open('/dev/null', os.O_RDONLY)
    assert devnull == 0, devnull
