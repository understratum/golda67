"""Skip one fork syscall under ptrace and return -EAGAIN.

Verifies the internal registered-fork helper leaves its slot empty on failure.
This is injected failure, not evidence of a naturally exhausted process limit.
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

code = bytes.fromhex(sys.argv[1])
mem = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
mem.write(code)
fn = ctypes.CFUNCTYPE(ctypes.c_longlong, ctypes.c_void_p)(ctypes.addressof(ctypes.c_char.from_buffer(mem)))
pid = os.fork()
if pid == 0:
    try:
        slot = ctypes.c_longlong(0)
        ptrace(0, 0)
        os.kill(os.getpid(), signal.SIGSTOP)
        result = fn(ctypes.byref(slot))
        os._exit(0 if result == -errno.EAGAIN and slot.value == 0 else 3)
    except BaseException:
        os._exit(4)

entering, inject, count = True, False, 0
try:
    _, status = os.waitpid(pid, 0)
    assert os.WIFSTOPPED(status)
    ptrace(0x4200, pid, 0x1 | 0x100000)  # TRACESYSGOOD | EXITKILL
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
                inject = regs.orig_rax == 57 and count == 0
                if inject:
                    count += 1
                    regs.orig_rax = (1 << 64) - 1
                    ptrace(13, pid, ctypes.byref(regs))
            elif inject:
                regs.rax = (1 << 64) - errno.EAGAIN
                ptrace(13, pid, ctypes.byref(regs))
                inject = False
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
    assert count == 1, count
    assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
except BaseException:
    try:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
    raise
