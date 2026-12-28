"""Trace internal futex helpers and inject one EINTR per operation.

This checks syscall ABI/opcodes and no-retry behavior by skipping the kernel
calls. It complements, rather than replaces, real concurrent/signal tests.
"""
import ctypes
import errno
import mmap
import os
import signal
import sys

# Each isolated test owns its children regardless of inherited SIGCHLD.
signal.signal(signal.SIGCHLD, signal.SIG_DFL)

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

buffers = []
def helper(text, argc):
    code = bytes.fromhex(text)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    addr = ctypes.addressof(ctypes.c_char.from_buffer(buf))
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(addr)

new, wait, wake, free = [helper(code, argc) for code, argc in zip(sys.argv[1:], [1, 2, 2, 1])]
word = new(123)
assert word > 0
pid = os.fork()
if pid == 0:
    try:
        ptrace(0, 0)
        os.kill(os.getpid(), signal.SIGSTOP)
        a = wait(word, 7)
        b = wake(word, 1)
        c = free(word)
        os._exit(0 if (a, b, c) == (-errno.EINTR, -errno.EINTR, 0) else 2)
    except BaseException:
        os._exit(3)

entering, inject, observed = True, False, []
try:
    _, status = os.waitpid(pid, 0)
    assert os.WIFSTOPPED(status)
    ptrace(0x4200, pid, 0x1 | 0x100000)
    ptrace(24, pid)
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        sig = os.WSTOPSIG(status)
        if sig == signal.SIGTRAP | 0x80:
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))
            if entering:
                inject = regs.orig_rax == 202 and regs.rdi == word
                if inject:
                    # Shared FUTEX_WAIT=0, FUTEX_WAKE=1; never PRIVATE.
                    observed.append((regs.rsi, regs.rdx, regs.r10))
                    regs.orig_rax = (1 << 64) - 1
                    ptrace(13, pid, ctypes.byref(regs))
            elif inject:
                regs.rax = (1 << 64) - errno.EINTR
                ptrace(13, pid, ctypes.byref(regs))
                inject = False
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
    assert observed == [(0, 7, 0), (1, 1, 0)], observed
    assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
except BaseException:
    try:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
    raise
finally:
    assert free(word) == 0
