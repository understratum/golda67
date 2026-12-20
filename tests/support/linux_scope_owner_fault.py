"""Inject mmap/munmap failures in internal scoped-word ownership helpers.

The traced child owns its mapping. Skipped syscalls do not perform kernel
side effects; the final munmap is real and verifies retry after failure.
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
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(
        ctypes.addressof(ctypes.c_char.from_buffer(buf)))

new, create, drop, load, join_drop = [helper(code, argc) for code, argc in zip(sys.argv[1:], [1, 3, 3, 1, 5])]
word = new(0x12345678)
assert word > 0 and word % 4096 == 0
pid = os.fork()
if pid == 0:
    try:
        status = ctypes.c_longlong(99)
        ptrace(0, 0)
        os.kill(os.getpid(), signal.SIGSTOP)
        result = create(5, ctypes.addressof(status), 1)
        if result != 0 or status.value != -errno.ENOMEM:
            os._exit(2)
        result = join_drop(word, 0, 0, ctypes.addressof(status), 1)
        if result != word or status.value != -errno.EINTR or load(word) != 0x12345678:
            os._exit(3)
        result = drop(word, ctypes.addressof(status), 1)
        os._exit(0 if result == 0 and status.value == 0 else 4)
    except BaseException:
        os._exit(5)

entering, injected, observed = True, None, []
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
                if regs.orig_rax == 9 and not observed:
                    assert (regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8, regs.r9) == (0, 4096, 3, 0x21, (1 << 64) - 1, 0)
                    observed.append('mmap')
                    injected = errno.ENOMEM
                elif regs.orig_rax == 11 and observed == ['mmap']:
                    assert (regs.rdi, regs.rsi) == (word, 4096)
                    observed.append('munmap')
                    injected = errno.EINTR
                elif regs.orig_rax == 11 and observed == ['mmap', 'munmap']:
                    assert (regs.rdi, regs.rsi) == (word, 4096)
                    observed.append('munmap-retry')
                if injected is not None:
                    regs.orig_rax = (1 << 64) - 1
                    ptrace(13, pid, ctypes.byref(regs))
            elif injected is not None:
                regs.rax = (1 << 64) - injected
                ptrace(13, pid, ctypes.byref(regs))
                injected = None
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
    assert observed == ['mmap', 'munmap', 'munmap-retry'], observed
    assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
finally:
    try:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
    # Parent inherited the shared mapping separately from the traced child.
    assert libc.munmap(ctypes.c_void_p(word), ctypes.c_size_t(4096)) == 0
