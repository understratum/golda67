"""Temporary B0 test instrumentation, NOT a Golda runtime dependency.
Trace a direct child; inject errno at selected mmap/munmap syscall boundaries.
Never changes a production binary or its allocator. Retire this harness at R10.
Args: report.json mmap_period munmap_fail_count address_limit executable args...
A period of N refuses every Nth mmap; zero disables that fault. The address
limit (bytes, zero disables) is real RLIMIT_AS, not an injected failure.
"""
import ctypes
import errno
import json
import os
import resource
import signal
import sys

class Registers(ctypes.Structure):
    _fields_ = [(n, ctypes.c_ulonglong) for n in (
        'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi '
        'orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]

libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.restype = ctypes.c_long

def ptrace(request, pid, data=0):
    result = libc.ptrace(request, pid, None, data)
    if result == -1:
        raise OSError(ctypes.get_errno(), 'ptrace')
    return result

report, period, unmap_count, address_limit, *command = sys.argv[1:]
period, unmap_count, address_limit = map(int, (period, unmap_count, address_limit))
pid = os.fork()
if pid == 0:
    ptrace(0, 0)  # PTRACE_TRACEME
    os.kill(os.getpid(), signal.SIGSTOP)
    if address_limit:
        resource.setrlimit(resource.RLIMIT_AS, (address_limit, address_limit))
    os.execv(command[0], command)

stats = dict(mmap=0, mmap_failed=0, munmap=0, munmap_failed=0, injected=0)
try:
    _, status = os.waitpid(pid, 0)
    assert os.WIFSTOPPED(status)
    ptrace(0x4200, pid, 0x1 | 0x100000)  # TRACESYSGOOD | EXITKILL
    print('pid', pid, flush=True)
    entering, syscall, injected = True, None, False
    ptrace(24, pid)  # PTRACE_SYSCALL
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
                injected = False
                if syscall == 9:
                    stats['mmap'] += 1
                    injected = bool(period and stats['mmap'] % period == 0)
                if syscall == 11:
                    stats['munmap'] += 1
                    injected = stats['munmap'] <= unmap_count
                if injected:
                    regs.orig_rax = 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))
            else:
                if injected:
                    regs.rax = (-errno.ENOMEM if syscall == 9 else -errno.EINVAL) & 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))  # SETREGS
                    stats['injected'] += 1
                if syscall in (9, 11) and ctypes.c_longlong(regs.rax).value < 0:
                    stats['mmap_failed' if syscall == 9 else 'munmap_failed'] += 1
            entering = not entering
            ptrace(24, pid)
        else:
            # exec's plain SIGTRAP is not an entry/exit syscall stop.
            ptrace(24, pid, 0 if stopped == signal.SIGTRAP else stopped)
    code = os.waitstatus_to_exitcode(status)
    stats['exit'] = code
    with open(report, 'w') as output:
        json.dump(stats, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
