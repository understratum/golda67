"""Test-only x86-64 ptrace: exercise clock and ppoll failure paths.

Skip selected syscalls to inject errno; synthesize one negative realtime
record after a successful call. This does not model signal delivery or real
kernel failure side effects. The ppoll timeout bytes are independently checked.
"""
import ctypes
import errno
import json
import os
import signal
import sys

class Registers(ctypes.Structure):
    _fields_ = [(n, ctypes.c_ulonglong) for n in (
        'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi '
        'orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]

libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.restype = ctypes.c_long

def trace(request, pid, addr=None, data=0):
    ctypes.set_errno(0)
    result = libc.ptrace(request, pid, addr, data)
    if result == -1 and ctypes.get_errno():
        raise OSError(ctypes.get_errno(), 'ptrace')
    return result

report, executable = sys.argv[1:]
pid = os.fork()
if pid == 0:
    trace(0, 0)
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

counts = {'clock_gettime': 0, 'ppoll': 0}
injected = {'clock_gettime': 0, 'ppoll': 0}
active, entering, syscall, inject, pointer = False, True, -1, 0, 0
try:
    _, status = os.waitpid(pid, 0)
    assert os.WIFSTOPPED(status)
    trace(0x4200, pid, None, 0x1 | 0x100000)
    trace(24, pid)
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        stopped = os.WSTOPSIG(status)
        if stopped == (signal.SIGTRAP | 0x80):
            regs = Registers()
            trace(12, pid, None, ctypes.byref(regs))
            if entering:
                syscall, inject = regs.orig_rax, 0
                if active and syscall == 228:
                    counts['clock_gettime'] += 1
                    assert regs.rdi == (1 if counts['clock_gettime'] == 5 else 0)
                    pointer = regs.rsi
                    if counts['clock_gettime'] in (1, 6):
                        inject = errno.EINTR if counts['clock_gettime'] == 1 else errno.EIO
                        injected['clock_gettime'] += 1
                elif active and syscall == 271:
                    counts['ppoll'] += 1
                    assert regs.rsi == (1 if counts['ppoll'] == 4 else 0) and regs.r10 == 0
                    sec = trace(2, pid, ctypes.c_void_p(regs.rdx))
                    ns = trace(2, pid, ctypes.c_void_p(regs.rdx + 8))
                    assert (sec, ns) == [(0, 0), (1, 234000000), (2147483, 647000000), (0, 10000000)][counts['ppoll'] - 1], (sec, ns)
                    if counts['ppoll'] > 1:
                        inject = errno.EINTR
                        injected['ppoll'] += 1
                if inject:
                    regs.orig_rax = 0xffffffffffffffff
                    trace(13, pid, None, ctypes.byref(regs))
            else:
                if syscall == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
                if active and syscall == 228 and counts['clock_gettime'] in (3, 4, 5) and not inject:
                    assert ctypes.c_longlong(regs.rax).value == 0
                    seconds = 0 if counts['clock_gettime'] == 4 else 0xffffffffffffffff
                    nanos = 1000000000 if counts['clock_gettime'] == 4 else 500000000
                    trace(5, pid, ctypes.c_void_p(pointer), ctypes.c_void_p(seconds))
                    trace(5, pid, ctypes.c_void_p(pointer + 8), ctypes.c_void_p(nanos))
                if inject:
                    regs.rax = (-inject) & 0xffffffffffffffff
                    trace(13, pid, None, ctypes.byref(regs))
            entering = not entering
            trace(24, pid)
        else:
            trace(24, pid, None, 0 if stopped == signal.SIGTRAP else stopped)
    code = os.waitstatus_to_exitcode(status)
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'calls': counts, 'injected': injected, 'exit': code}, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
