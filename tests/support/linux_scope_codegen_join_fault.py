"""Inject a join or partial-start error into a private emitted run fixture.

Join: an unresolved PID must fail-stop instead of returning to owner cleanup.
Start: each real preceding worker is joined without running its callback;
the fixture checks the injected status, unchanged word and successful drop.
Double: a partial start plus failed join must take the fail-stop path.
Map/unmap exercise the private complete-scope emitter fixture.
"""
import ctypes
import errno
import os
import signal
import sys
import time

class Registers(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulonglong) for name in (
        'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi '
        'orig_rax rip cs eflags rsp ss fs_base gs ds es fs gs').split()]

libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.restype = ctypes.c_long

def ptrace(request, pid, data=0):
    result = libc.ptrace(request, pid, None, data)
    if result == -1:
        raise OSError(ctypes.get_errno(), 'ptrace')
    return result

mode = sys.argv[2] if len(sys.argv) > 2 else "join"
fail_index = int(sys.argv[3]) if mode in ("start", "double") else 0
assert mode in ("join", "start", "double", "map", "unmap") and 0 <= fail_index < 4
assert mode != "double" or fail_index > 0

pid = os.fork()
if pid == 0:
    ptrace(0, 0)
    os.kill(os.getpid(), signal.SIGSTOP)
    deadline = time.monotonic() + 3
    while True:
        try:
            os.execv(sys.argv[1], [sys.argv[1]])
        except OSError as exc:
            if exc.errno != errno.ETXTBSY or time.monotonic() >= deadline:
                raise
            time.sleep(0.005)

try:
    _, status = os.waitpid(pid, 0)
    assert os.WIFSTOPPED(status)
    ptrace(0x4200, pid, 0x1 | 0x100000)
    ptrace(24, pid)
    entering, inject, waits, forks, maps, unmaps = True, False, 0, 0, 0, 0
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        sig = os.WSTOPSIG(status)
        if sig == (signal.SIGTRAP | 0x80):
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))
            if entering:
                if regs.orig_rax == 9 and regs.rdi == 0 and regs.rsi == 4096 and regs.r10 == 0x21:
                    maps += 1
                    if mode == "map" and maps == 1:
                        inject = errno.ENOMEM
                elif regs.orig_rax == 11 and regs.rsi == 4096:
                    unmaps += 1
                    if mode == "unmap" and unmaps == 1:
                        inject = errno.EINTR
                elif regs.orig_rax == 61:
                    assert 0 < regs.rdi <= 0x7fffffff
                    waits += 1
                    if mode in ("join", "double") and waits == 1:
                        inject = errno.ECHILD
                elif regs.orig_rax == 57:
                    forks += 1
                    if mode in ("start", "double") and forks == fail_index + 1:
                        inject = errno.EAGAIN
                if inject:
                    regs.orig_rax = (1 << 64) - 1
                    ptrace(13, pid, ctypes.byref(regs))
            elif inject:
                regs.rax = (1 << 64) - inject
                ptrace(13, pid, ctypes.byref(regs))
                inject = False
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
    if mode == "join":
        assert waits >= 4, waits  # SIGCHLD may interrupt an exact wait and require a retry
        assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 103, status
    elif mode in ("start", "double"):
        assert forks == fail_index + 1, forks
        assert waits >= fail_index, waits
        expected = 103 if mode == "double" else 0
        assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == expected, status
    elif mode == "map":
        assert maps == 1 and forks == 0 and unmaps == 0, (maps, forks, unmaps)
        assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
    else:
        assert maps == 1 and forks == 4 and waits >= 4 and unmaps == 1
        assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 104, status
finally:
    try:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
