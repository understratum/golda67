"""Inject failure at a chosen registered fork of a private worker group.

Earlier forks, startup abort, exact join and cleanup are real. One fork is
skipped and returns injected EAGAIN; this is not an exhaustion test.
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
def code_address(text):
    code = bytes.fromhex(text)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    return ctypes.addressof(ctypes.c_char.from_buffer(buf))
def helper(text, argc):
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(code_address(text))

new, free, load, start, join_drop = [helper(code, argc) for code, argc in
    zip(sys.argv[1:6], [1, 1, 1, 4, 5])]
fail_index = int(sys.argv[6])
joined = len(sys.argv) > 7 and sys.argv[7] == 'joined'
assert 0 <= fail_index < 4
worker = code_address('f0ff0731c0c3')  # lock inc dword [rdi]; return 0
owner = new(0)
assert owner > 0
pid = os.fork()
if pid == 0:
    try:
        slots = (ctypes.c_longlong * 4)()
        status = ctypes.c_longlong(99)
        ptrace(0, 0)
        os.kill(os.getpid(), signal.SIGSTOP)
        result = start(ctypes.addressof(slots), 4, worker, owner)
        entries = list(slots)
        if joined:
            valid_slots = entries == [0, 0, 0, 0]
        else:
            valid_slots = (all(p > 0 for p in entries[:fail_index]) and
                           entries[fail_index:] == [0] * (4 - fail_index))
        if result != -errno.EAGAIN or not valid_slots:
            os._exit(2)
        result = join_drop(owner, ctypes.addressof(slots), 4, ctypes.addressof(status), 1)
        os._exit(0 if result == 0 and status.value == 0 and list(slots) == [0, 0, 0, 0] else 3)
    except BaseException:
        os._exit(4)

entering, inject, forks = True, False, 0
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
                if regs.orig_rax == 57:
                    forks += 1
                    if forks == fail_index + 1:
                        inject = True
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
    assert forks == fail_index + 1, forks
    assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
    # Earlier children must not execute user work on partial start.
    assert load(owner) == 0
finally:
    try:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
    assert free(owner) == 0
