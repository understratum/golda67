"""Inject one EINTR into each selected process-context syscall of a traced child.

Test-only: the failed calls are skipped and return -EINTR; this checks the
declared retry policy (getcwd and uname are read-only queries and both
retry), not kernel side effects or signal delivery. With `--count-only`
nothing is injected: the report only counts the syscalls that actually
reached the kernel, which proves that locally rejected buffers never issue
one. The caller supplies report and program paths; stdin/stdout/stderr are
inherited. No production dependency.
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


args = sys.argv[1:]
count_only = '--count-only' in args
args = [a for a in args if a != '--count-only']
report, executable = args
pid = os.fork()
if pid == 0:
    ptrace(0, 0)  # TRACEME
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

# Golda's standalone executable has no libc startup. Start recording only
# after successful execve; ignore the tracing setup's Python syscalls.
counts = {'getcwd': 0, 'uname': 0}
injected = {name: 0 for name in counts}
by_number = {79: 'getcwd', 63: 'uname'}
active, entering, syscall, inject = False, True, -1, False
observed = {'getcwd': [], 'uname': []}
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
                if name is not None:
                    observed[name].append([regs.rdi, regs.rsi])
                    counts[name] += 1
                    if not count_only and injected[name] == 0:
                        inject = True
                        injected[name] += 1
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
    # Syscall ABI register checks: getcwd(buf, capacity) and uname(buf) —
    # both take the caller buffer in rdi and the capacity in rsi. The local
    # policy keeps capacity in [2, PATH_MAX] for getcwd and >= 390 for
    # uname, so those bounds are what the kernel observes.
    assert all(r[0] > 0 for r in observed['getcwd'])
    assert all(2 <= r[1] <= 4096 for r in observed['getcwd'])
    assert all(r[0] > 0 for r in observed['uname'])
    assert all(r[1] >= 390 for r in observed['uname'])
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'calls': counts, 'injected': injected, 'exit': code}, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
