"""Inject one EINTR into each selected syscall of a traced x86-64 child.

Test-only: the failed calls are skipped and return -EINTR; this checks retry
policy, not kernel side effects or signal delivery. The caller supplies report
and program paths; stdin/stdout/stderr are inherited. No production dependency.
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


report, executable = sys.argv[1:]
pid = os.fork()
if pid == 0:
    ptrace(0, 0)  # TRACEME
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

# Golda's standalone executable has no libc startup. Start recording only
# after successful execve; ignore the tracing setup's Python syscalls.
counts = {'read': 0, 'write': 0, 'close': 0, 'ppoll': 0}
injected = {name: 0 for name in counts}
by_number = {0: 'read', 1: 'write', 3: 'close', 271: 'ppoll'}
# epoll/timerfd syscalls are tracked separately so the base report keys stay
# byte-identical for existing assertions; each extra is injected at most once.
extra_by_number = {232: 'epoll_wait', 233: 'epoll_ctl', 281: 'epoll_pwait',
                   283: 'timerfd_create', 286: 'timerfd_settime',
                   287: 'timerfd_gettime', 291: 'epoll_create1'}
extra_counts = {name: 0 for name in extra_by_number.values()}
extra_injected = {name: 0 for name in extra_counts}
active, entering, syscall, inject = False, True, -1, False
try:
    _, status = os.waitpid(pid, 0)
    if not os.WIFSTOPPED(status):
        raise RuntimeError('child failed to enter tracing stop')
    ptrace(0x4200, pid, 0x1 | 0x100000)  # TRACESYSGOOD | EXITKILL
    ptrace(24, pid)  # SYSCALL
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        stopped = os.WSTOPSIG(status)
        if stopped == signal.SIGTRAP | 0x80:
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))  # GETREGS
            if entering:
                syscall = regs.orig_rax
                inject = False
                name = by_number.get(syscall) if active else None
                extra = extra_by_number.get(syscall) if active else None
                if name is not None:
                    counts[name] += 1
                    if injected[name] == 0:
                        inject = True
                        injected[name] += 1
                        regs.orig_rax = 0xffffffffffffffff
                        ptrace(13, pid, ctypes.byref(regs))  # SETREGS
                elif extra is not None:
                    extra_counts[extra] += 1
                    if extra_injected[extra] == 0:
                        inject = True
                        extra_injected[extra] += 1
                        regs.orig_rax = 0xffffffffffffffff
                        ptrace(13, pid, ctypes.byref(regs))  # SETREGS
            else:
                if syscall == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
                if inject:
                    regs.rax = (-errno.EINTR) & 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if stopped == signal.SIGTRAP else stopped)
    code = os.waitstatus_to_exitcode(status)
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'calls': counts, 'injected': injected,
                   'extra_calls': extra_counts, 'extra_injected': extra_injected,
                   'exit': code}, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
