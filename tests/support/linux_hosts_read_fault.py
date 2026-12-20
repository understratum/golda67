"""Inject /etc/hosts read/close outcomes in an x86-64 Golda child.

Test-only ptrace substitution skips the targeted syscall; it does not model
actual kernel side effects or prove signal delivery. Outbound connect is blocked.
"""
import ctypes
import errno
import json
import os
import signal
import sys

class Regs(ctypes.Structure):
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

report, executable = sys.argv[1:]
pid = os.fork()
if pid == 0:
    ptrace(0, 0)
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

active = False
entering = True
number = -1
fake = None
read_count = close_count = blocked_connect = 0
fd = None
try:
    _, status = os.waitpid(pid, 0)
    if not os.WIFSTOPPED(status):
        raise RuntimeError('missing tracing stop')
    ptrace(0x4200, pid, 0x1 | 0x100000)
    ptrace(24, pid)
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        stopped = os.WSTOPSIG(status)
        if stopped == (signal.SIGTRAP | 0x80):
            regs = Regs()
            ptrace(12, pid, ctypes.byref(regs))
            if entering:
                number = regs.orig_rax
                fake = None
                if active and number == 0 and fd is not None and regs.rdi == fd and regs.rdx == 16385:
                    read_count += 1
                    fake = 16385 if read_count == 1 else -errno.EIO
                elif active and number == 3 and fd is not None and regs.rdi == fd:
                    close_count += 1
                    if close_count == 3:
                        fake = -errno.EINTR
                elif active and number == 42:
                    blocked_connect += 1
                    fake = -errno.ENETUNREACH
                if fake is not None:
                    regs.orig_rax = 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))
            else:
                if number == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
                elif active and number == 257:
                    result = ctypes.c_longlong(regs.rax).value
                    if result >= 0:
                        fd = result
                if fake is not None:
                    regs.rax = fake & 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))
                if number == 3 and fd is not None and regs.rdi == fd:
                    fd = None
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if stopped == signal.SIGTRAP else stopped)
    code = os.waitstatus_to_exitcode(status)
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'reads': read_count, 'closes': close_count, 'connects': blocked_connect, 'exit': code}, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
