"""Count-only ptrace pass over a traced x86-64 identity/resource child.

Test-only; nothing here runs against production. No syscall result is ever
forged and no child memory is poked: the tracer only records which of the
identity/resource syscalls actually reached the kernel, together with the
ABI registers observed at entry. This is the evidence that a locally
rejected argument (negative pid, out-of-range kind/resource/who, wrong
buffer length, oversized slot count) issues *no* syscall, and it is kept
strictly separate from the real-kernel runs of the same facades.

The caller supplies report and program paths; stdin/stdout/stderr are
inherited. No production dependency.
"""
import ctypes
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


if len(sys.argv) != 3:
    raise SystemExit('usage: linux_identity_count_fault.py REPORT EXECUTABLE')
report, executable = sys.argv[1], sys.argv[2]

pid = os.fork()
if pid == 0:
    ptrace(0, 0)  # TRACEME
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

# Golda's standalone executable has no libc startup. Start recording only
# after successful execve; ignore the tracing setup's Python syscalls.
BY_NUMBER = {
    98: 'getrusage',
    102: 'getuid',
    104: 'getgid',
    107: 'geteuid',
    108: 'getegid',
    110: 'getppid',
    111: 'getpgrp',
    115: 'getgroups',
    118: 'getresuid',
    120: 'getresgid',
    121: 'getpgid',
    124: 'getsid',
    186: 'gettid',
    302: 'prlimit64',
}
counts = {name: 0 for name in sorted(set(BY_NUMBER.values()))}
observed = {name: [] for name in counts}
active, entering, syscall = False, True, -1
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
                name = BY_NUMBER.get(syscall) if active else None
                if name is not None:
                    observed[name].append(
                        [regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8])
                    counts[name] += 1
            else:
                if syscall == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if stopped == signal.SIGTRAP else stopped)
    code = os.waitstatus_to_exitcode(status)
    # ABI register checks for every observed call. The count-only program
    # only issues: getuid (no arguments), a valid getresuid fill (three
    # consecutive 4-byte pointers) and a getgroups count query (slots == 0,
    # non-null buffer — valid for any ambient supplementary set). Locally
    # rejected arguments, including every pid above INT_MAX, never appear
    # here — that is exactly what the counts prove.
    # getresuid: the helper reuses rdi/rsi/rdx as the three consecutive
    # 4-byte destination pointers (real, effective, saved) at entry.
    assert all(r[1] == r[0] + 4 and r[2] == r[0] + 8 for r in observed['getresuid']), observed
    assert all(r[1] > 0 for r in observed['getgroups']), observed
    assert all(r[0] == 0 for r in observed['getgroups']), observed
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'calls': counts, 'exit': code}, output, sort_keys=True)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
