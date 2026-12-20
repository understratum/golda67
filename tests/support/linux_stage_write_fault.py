"""Substitute ENOSYS for the first file write of a traced native program.

Used by publication tests instead of matching compiler-dependent machine code.
This skips one syscall; it does not demonstrate real signal or kernel behavior.
The report proves that a non-stdio write was intercepted. Arguments after the
executable are forwarded verbatim, and the child's stdout/stderr are inherited.
"""
import ctypes
import errno
import json
import os
import signal
import sys


class Registers(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulonglong) for name in (
        'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi '
        'orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]


libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.restype = ctypes.c_long


def ptrace(request, pid, data=0):
    result = libc.ptrace(request, pid, None, data)
    if result == -1:
        raise OSError(ctypes.get_errno(), 'ptrace')
    return result


report, executable, *arguments = sys.argv[1:]
pid = os.fork()
if pid == 0:
    ptrace(0, 0)
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable, *arguments])

active = False
entering = True
number = -1
inject = False
injected = 0
try:
    _, status = os.waitpid(pid, 0)
    if not os.WIFSTOPPED(status):
        raise RuntimeError('missing initial tracing stop')
    ptrace(0x4200, pid, 0x1 | 0x100000)  # TRACESYSGOOD | EXITKILL
    ptrace(24, pid)
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        stopped = os.WSTOPSIG(status)
        if stopped == (signal.SIGTRAP | 0x80):
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))
            if entering:
                number = regs.orig_rax
                inject = active and number == 1 and regs.rdi > 2 and injected == 0
                if inject:
                    injected += 1
                    regs.orig_rax = 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))
            else:
                if number == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
                if inject:
                    regs.rax = (-errno.ENOSYS) & 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if stopped == signal.SIGTRAP else stopped)
    code = os.waitstatus_to_exitcode(status)
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'injected': injected, 'exit': code}, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
