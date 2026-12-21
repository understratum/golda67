"""Exercise internal exact-child cleanup on Linux x86-64.

This helper assumes an exclusive caller-owned PID array. These tests do not
prove the Golda compiler can create or maintain that ownership.
"""
import ctypes
import errno
import mmap
import os
import signal
import sys
import time

# Each isolated test owns its children regardless of inherited SIGCHLD.
signal.signal(signal.SIGCHLD, signal.SIG_DFL)

code = bytes.fromhex(sys.argv[1])
buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
buf.write(code)
addr = ctypes.addressof(ctypes.c_char.from_buffer(buf))
join = ctypes.CFUNCTYPE(ctypes.c_longlong, ctypes.c_void_p, ctypes.c_longlong)(addr)
fork_code = bytes.fromhex(sys.argv[2])
fork_buf = mmap.mmap(-1, len(fork_code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
fork_buf.write(fork_code)
fork_addr = ctypes.addressof(ctypes.c_char.from_buffer(fork_buf))
registered_fork = ctypes.CFUNCTYPE(ctypes.c_longlong, ctypes.c_void_p)(fork_addr)
signal_code = bytes.fromhex(sys.argv[3])
signal_buf = mmap.mmap(-1, len(signal_code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
signal_buf.write(signal_code)
signal_addr = ctypes.addressof(ctypes.c_char.from_buffer(signal_buf))
sigchld_safe = ctypes.CFUNCTYPE(ctypes.c_longlong)(signal_addr)

# The helper observes, but does not modify, the signal disposition. A scope
# still needs to prevent changes and competing waiters after this check.
try:
    signal.signal(signal.SIGCHLD, signal.SIG_DFL)
    assert sigchld_safe() == 0
    signal.signal(signal.SIGCHLD, signal.SIG_IGN)
    assert sigchld_safe() == -errno.EINVAL
    signal.signal(signal.SIGCHLD, lambda sig, frame: None)
    assert sigchld_safe() == -errno.EINVAL
finally:
    signal.signal(signal.SIGCHLD, signal.SIG_DFL)

# Explicitly check SA_NOCLDWAIT with SIG_DFL via libc's x86-64 sigaction
# layout. This exercises a real kernel disposition, not an injected return.
class SigSet(ctypes.Structure):
    _fields_ = [('bits', ctypes.c_ulong * 16)]
class SigAction(ctypes.Structure):
    _fields_ = [('handler', ctypes.c_void_p), ('mask', SigSet),
                ('flags', ctypes.c_int), ('restorer', ctypes.c_void_p)]
libc = ctypes.CDLL(None, use_errno=True)
old_action = SigAction()
assert libc.sigaction(signal.SIGCHLD, None, ctypes.byref(old_action)) == 0
try:
    altered = SigAction.from_buffer_copy(old_action)
    altered.handler = None
    altered.flags |= 2  # SA_NOCLDWAIT
    assert libc.sigaction(signal.SIGCHLD, ctypes.byref(altered), None) == 0
    assert sigchld_safe() == -errno.EINVAL
finally:
    assert libc.sigaction(signal.SIGCHLD, ctypes.byref(old_action), None) == 0

def spawn(code=0, delay=0):
    pid = os.fork()
    if pid == 0:
        if delay:
            time.sleep(delay)
        os._exit(code)
    return pid

def entries(*items):
    return (ctypes.c_longlong * len(items))(*items)

assert join(None, 0) == 0
assert join(None, 1) == -errno.EINVAL
assert join(None, -1) == -errno.EINVAL
assert join(None, 65) == -errno.EINVAL
# The full 64-slot table must stay within its exact bounds. Sentinel qwords
# on both sides catch incorrect scale, off-by-one writes, or scanning slot 64.
# Only three real children are needed: the boundary case is table length, not
# a requirement that the host can concurrently fork 64 processes.
guarded = entries(0x12345678, *([0] * 64), 0x23456789)
base = ctypes.addressof(guarded) + ctypes.sizeof(ctypes.c_longlong)
assert join(base, 64) == 0
assert guarded[0] == 0x12345678 and guarded[65] == 0x23456789
first, middle, last = spawn(), spawn(7), spawn()
guarded[1], guarded[32], guarded[64] = first, middle, last
guarded[2] = -9  # first error wins, but later children still must be reaped
assert join(base, 64) == -errno.EINVAL
assert guarded[0] == 0x12345678 and guarded[65] == 0x23456789
assert guarded[1] == 0 and guarded[2] == -9 and guarded[32] == 0 and guarded[64] == 0
for child in (first, middle, last):
    try:
        os.waitpid(child, os.WNOHANG)
        raise AssertionError('exact child was not reaped')
    except ChildProcessError:
        pass
x = entries(0)
assert join(ctypes.addressof(x) + 1, 1) == -errno.EINVAL
assert registered_fork(None) == -errno.EINVAL
assert registered_fork(ctypes.addressof(x) + 1) == -errno.EINVAL
occupied = entries(123)
assert registered_fork(occupied) == -errno.EINVAL and occupied[0] == 123

# The parent records every successful fork in its slot; the child observes
# the original empty slot in its private copy and follows its own path.
slots = entries(0, 0)
for i in range(2):
    pid = registered_fork(ctypes.addressof(slots) + i * ctypes.sizeof(ctypes.c_longlong))
    if pid == 0:
        os._exit(0 if slots[i] == 0 else 8)
    assert pid > 0 and slots[i] == pid
assert join(slots, len(slots)) == 0 and list(slots) == [0, 0]

# A ptrace-stop is a wait4 event but not a terminated child. The entry must
# remain live until the traced child is continued and actually exits.
libc.ptrace.restype = ctypes.c_long
traced = os.fork()
if traced == 0:
    if libc.ptrace(0, 0, None, None) != 0:  # PTRACE_TRACEME
        os._exit(11)
    os.kill(os.getpid(), signal.SIGSTOP)
    os._exit(0)
arr = entries(traced)
try:
    assert join(arr, len(arr)) == -errno.EIO and arr[0] == traced
    assert libc.ptrace(7, traced, None, None) == 0  # PTRACE_CONT
    assert join(arr, len(arr)) == 0 and arr[0] == 0
except BaseException:
    try:
        os.kill(traced, signal.SIGKILL)
        os.waitpid(traced, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
    raise

# Exact PID ownership: an unrelated child exits first but is not reaped.
other = spawn(9)
a, b = spawn(0, 0.05), spawn(0)
arr = entries(a, b, 0)
assert join(arr, len(arr)) == 0 and list(arr) == [0, 0, 0]
pid, status = os.waitpid(other, 0)
assert pid == other and os.WEXITSTATUS(status) == 9

# A bad entry does not stop cleanup of valid children on either side of it;
# the bad entry is retained and the first error is reported.
a, b = spawn(), spawn()
arr = entries(a, -5, b)
assert join(arr, len(arr)) == -errno.EINVAL and list(arr) == [0, -5, 0]

# ECHILD leaves the unresolved entry intact while later children are reaped.
a = spawn()
os.waitpid(a, 0)
b = spawn()
arr = entries(a, b)
assert join(arr, len(arr)) == -errno.ECHILD and list(arr) == [a, 0]

# A nonzero child status is reported, but that child was reaped and cleared.
a, b = spawn(7), spawn(0)
arr = entries(a, b)
assert join(arr, len(arr)) == -errno.EIO and list(arr) == [0, 0]
a = os.fork()
if a == 0:
    os.kill(os.getpid(), signal.SIGKILL)
    os._exit(99)
arr = entries(a)
assert join(arr, len(arr)) == -errno.EIO and arr[0] == 0

# A real signal interrupts wait4; retries still join the intended child.
signal.signal(signal.SIGALRM, lambda sig, frame: None)
signal.siginterrupt(signal.SIGALRM, True)
a = spawn(0, 0.3)
arr = entries(a)
signal.setitimer(signal.ITIMER_REAL, 0.05)
try:
    assert join(arr, len(arr)) == 0 and arr[0] == 0
finally:
    signal.setitimer(signal.ITIMER_REAL, 0)
