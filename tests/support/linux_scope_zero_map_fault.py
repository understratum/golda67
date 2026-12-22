"""Inject a synthetic address-zero mmap and its cleanup results.

Both syscalls are skipped: this tests emitted control flow only, not whether the
host permits mapping address zero or whether a real unmap has occurred. Every
tracee is isolated; no source-level futex capability is enabled by this test.
"""
import ctypes
import errno
import mmap
import os
import signal
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
MASK = (1 << 64) - 1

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
    mem = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    mem.write(code)
    buffers.append(mem)
    address = ctypes.addressof(ctypes.c_char.from_buffer(mem))
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(address)

new = helper(sys.argv[1], 1)
create = helper(sys.argv[2], 3)
execute = helper(sys.argv[3], 4)
# Trivial valid callback pointer; the synthetic allocation never succeeds.
worker = helper('31c0c3', 2)
callback = ctypes.cast(worker, ctypes.c_void_p).value

for kind in ('new', 'create', 'execute'):
    for cleanup in (0, -errno.EINTR, -errno.EINVAL, 1):
        pid = os.fork()
        if pid == 0:
            try:
                status = ctypes.c_longlong(123)
                ptrace(0, 0)
                os.kill(os.getpid(), signal.SIGSTOP)
                if kind == 'new':
                    ret = new(7)
                    ok = ret == -errno.ENOMEM
                elif kind == 'create':
                    ret = create(7, ctypes.addressof(status), 1)
                    ok = ret == 0 and status.value == -errno.ENOMEM
                else:
                    ret = execute(7, 1, callback, ctypes.addressof(status))
                    ok = ret == -errno.ENOMEM and status.value == 123
                os._exit(0 if cleanup == 0 and ok else 2)
            except BaseException:
                os._exit(3)
        observed = []
        try:
            _, status = os.waitpid(pid, 0)
            assert os.WIFSTOPPED(status)
            ptrace(0x4200, pid, 0x1 | 0x100000)  # TRACESYSGOOD, EXITKILL
            ptrace(24, pid)
            entering, injected = True, None
            while True:
                _, status = os.waitpid(pid, 0)
                if os.WIFEXITED(status) or os.WIFSIGNALED(status):
                    break
                sig = os.WSTOPSIG(status)
                if sig == (signal.SIGTRAP | 0x80):
                    regs = Registers()
                    ptrace(12, pid, ctypes.byref(regs))
                    if entering:
                        if regs.orig_rax == 9:
                            assert not observed and (regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8, regs.r9) == (0, 4096, 3, 0x21, MASK, 0)
                            observed.append('mmap-zero')
                            injected = 0
                        elif regs.orig_rax == 11:
                            assert observed == ['mmap-zero'] and (regs.rdi, regs.rsi) == (0, 4096)
                            observed.append('munmap-zero')
                            injected = cleanup
                        elif regs.orig_rax == 231:
                            observed.append(('exit', regs.rdi))
                        if injected is not None:
                            regs.orig_rax = MASK  # skip syscall and its side effects
                            ptrace(13, pid, ctypes.byref(regs))
                    elif injected is not None:
                        regs.rax = injected & MASK
                        ptrace(13, pid, ctypes.byref(regs))
                        injected = None
                    entering = not entering
                    ptrace(24, pid)
                else:
                    ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
            expected = 0 if cleanup == 0 else 104
            assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == expected, (kind, cleanup, status, observed)
            assert observed == ['mmap-zero', 'munmap-zero', ('exit', expected)], (kind, cleanup, observed)
        finally:
            try:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
            except (ProcessLookupError, ChildProcessError):
                pass
