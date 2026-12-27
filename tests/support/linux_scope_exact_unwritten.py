"""Substitute an exact wait4 PID without writing status, then really reap.

The first wait4 is skipped by ptrace, so it does not prove any real kernel
can return an unwritten status. The real child is held by a pipe until the
helper rejects the substituted result, then it exits and is reaped exactly.
"""
import ctypes
import errno
import mmap
import os
import signal
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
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

code = bytes.fromhex(sys.argv[1])
buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
buf.write(code)
wait_exact = ctypes.CFUNCTYPE(ctypes.c_longlong, ctypes.c_longlong)(
    ctypes.addressof(ctypes.c_char.from_buffer(buf)))
pid = os.fork()
if pid == 0:
    try:
        read_gate, write_gate = os.pipe()
        worker = os.fork()
        if worker == 0:
            os.close(write_gate)
            signal.signal(signal.SIGALRM, signal.SIG_DFL)
            signal.alarm(8)
            permitted = os.read(read_gate, 1)
            os._exit(0 if permitted == b'R' else 9)
        os.close(read_gate)
        ptrace(0, 0)
        os.kill(os.getpid(), signal.SIGSTOP)
        if wait_exact(worker) != -errno.EIO:
            os._exit(2)
        os.write(write_gate, b'R')
        os.close(write_gate)
        os._exit(0 if wait_exact(worker) == 0 else 3)
    except BaseException:
        os._exit(4)

try:
    _, status = os.waitpid(pid, 0)
    assert os.WIFSTOPPED(status)
    ptrace(0x4200, pid, 0x1 | 0x100000)
    ptrace(24, pid)
    entering, inject = True, False
    observed = []
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        sig = os.WSTOPSIG(status)
        if sig == (signal.SIGTRAP | 0x80):
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))
            if entering and regs.orig_rax == 61:
                assert 0 < regs.rdi <= 0x7fffffff and regs.rsi != 0
                assert regs.rdx == 0 and regs.r10 == 0
                observed.append(regs.rdi)
                if len(observed) == 1:
                    inject = True
                    regs.orig_rax = (1 << 64) - 1
                    ptrace(13, pid, ctypes.byref(regs))
            elif not entering and inject:
                regs.rax = observed[0]  # no status write
                ptrace(13, pid, ctypes.byref(regs))
                inject = False
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
    assert len(observed) == 2 and observed[0] == observed[1], observed
    assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
finally:
    try:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
