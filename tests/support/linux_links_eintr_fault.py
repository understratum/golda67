"""Inject one EINTR into each selected link syscall of a traced x86-64 child.

Test-only: the failed calls are skipped and return -EINTR; this checks the
declared retry policy (readlinkat retries, symlinkat/linkat do not), not
kernel side effects or signal delivery. With `--count-only` nothing is
injected: the report only counts the link syscalls that actually reached
the kernel, which proves that locally rejected arguments never issue one.
The caller supplies report and program paths; stdin/stdout/stderr are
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
counts = {'readlinkat': 0, 'symlinkat': 0, 'linkat': 0}
injected = {name: 0 for name in counts}
by_number = {267: 'readlinkat', 266: 'symlinkat', 265: 'linkat'}
active, entering, syscall, inject = False, True, -1, False
observed = {'readlinkat': [], 'symlinkat': [], 'linkat': []}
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
                    observed[name].append([regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8])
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
    # Syscall ABI register checks: readlinkat(dirfd=-100, ...),
    # symlinkat(..., newdirfd=-100, ...),
    # linkat(olddirfd=-100, oldpath, newdirfd=-100, newpath, flags).
    at_fdcwd = 0xffffffffffffff9c
    assert all(r[0] == at_fdcwd for r in observed['readlinkat'])
    assert all(r[3] > 0 for r in observed['readlinkat'])  # bufsiz in r10
    assert all(r[1] == at_fdcwd for r in observed['symlinkat'])
    assert all(r[0] == at_fdcwd and r[2] == at_fdcwd for r in observed['linkat'])
    # flags arrive in r8 at the kernel: only 0 (NoFollow) and 1024 (Follow)
    # are part of the closed set; anything else never reaches this point.
    assert all(r[4] in (0, 1024) for r in observed['linkat'])
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'calls': counts, 'injected': injected, 'exit': code}, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
