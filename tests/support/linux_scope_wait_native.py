"""Native test of an internal x86-64 wait helper; not a futex API test.

The helper bytes come directly from the compiler's host-runtime emitter.
Each invocation runs in a separate Python process so child ownership is local.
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
mem = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
mem.write(code)
addr = ctypes.addressof(ctypes.c_char.from_buffer(mem))
wait_exact = ctypes.CFUNCTYPE(ctypes.c_longlong, ctypes.c_longlong)(addr)

for invalid in (0, -1, -2, 2147483648, 4294967296, -(1 << 63)):
    assert wait_exact(invalid) == -errno.EINVAL, invalid

# Observe the unrelated child exited, but leave it waitable. The ordering is
# deterministic: a sleep in the target would not prove which exit came first.
unrelated = os.fork()
if unrelated == 0:
    os._exit(4)
observed = os.waitid(os.P_PID, unrelated, os.WEXITED | os.WNOWAIT)
assert observed.si_pid == unrelated and observed.si_status == 4
target = os.fork()
if target == 0:
    os._exit(7)
status = wait_exact(target)
assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 7, status
pid, other_status = os.waitpid(unrelated, 0)
assert pid == unrelated and os.WEXITSTATUS(other_status) == 4
assert wait_exact(target) == -errno.ECHILD

# Propagate the raw signal termination status.
target = os.fork()
if target == 0:
    os.kill(os.getpid(), signal.SIGKILL)
    os._exit(99)
status = wait_exact(target)
assert os.WIFSIGNALED(status) and os.WTERMSIG(status) == signal.SIGKILL, status

# A real signal interrupts the blocking syscall (siginterrupt disables
# SA_RESTART). The helper retries EINTR and still reaps the exact child.
seen = []
signal.signal(signal.SIGALRM, lambda sig, frame: seen.append(sig))
signal.siginterrupt(signal.SIGALRM, True)
target = os.fork()
if target == 0:
    time.sleep(0.3)
    os._exit(0)
signal.setitimer(signal.ITIMER_REAL, 0.05)
try:
    status = wait_exact(target)
finally:
    signal.setitimer(signal.ITIMER_REAL, 0)
assert seen == [signal.SIGALRM], seen
assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
