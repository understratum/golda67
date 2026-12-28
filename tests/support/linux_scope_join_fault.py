"""Inject a failed or nonterminal exact wait4 before a real join retry.

Injected results are synthetic, not actual kernel wait events; the worker,
retry and unmap are real. The fixture supplies exclusive PID ownership.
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

mode = sys.argv[1]
assert mode in ('echild', 'zero_pid', 'wrong_pid', 'stopped', 'continued', 'exact_unwritten', 'eintr_then_unwritten')
expected_error = -errno.ECHILD if mode == 'echild' else -errno.EIO
new, load, fork, join_drop = [helper(code, argc) for code, argc in
    zip(sys.argv[2:], [1, 1, 1, 5])]
pid = os.fork()
if pid == 0:
    try:
        owner = new(314)
        slot = ctypes.c_longlong(0)
        status = ctypes.c_longlong(0)
        read_gate, write_gate = os.pipe()
        worker = fork(ctypes.addressof(slot))
        if worker == 0:
            os.close(write_gate)
            signal.signal(signal.SIGALRM, signal.SIG_DFL)
            signal.alarm(5)
            permitted = os.read(read_gate, 1)
            os.close(read_gate)
            os._exit(0 if permitted == b'R' and load(owner) == 314 else 9)
        os.close(read_gate)
        if owner <= 0 or worker <= 0 or slot.value != worker:
            os._exit(2)
        ptrace(0, 0)
        os.kill(os.getpid(), signal.SIGSTOP)
        result = join_drop(owner, ctypes.addressof(slot), 1, ctypes.addressof(status), 1)
        if result != owner or status.value != expected_error or slot.value != worker or load(owner) != 314:
            os._exit(3)
        # The worker remains blocked until the failed join has preserved both
        # PID and owner; release it only for the subsequent genuine wait.
        if os.write(write_gate, b'R') != 1:
            os._exit(6)
        os.close(write_gate)
        result = join_drop(owner, ctypes.addressof(slot), 1, ctypes.addressof(status), 1)
        os._exit(0 if result == 0 and status.value == 0 and slot.value == 0 else 4)
    except BaseException:
        os._exit(5)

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
                if regs.orig_rax == 61:
                    assert 0 < regs.rdi <= 0x7fffffff and regs.rsi != 0
                    assert regs.rdx == 0 and regs.r10 == 0
                    observed.append(regs.rdi)
                    if len(observed) == 1 or (mode == 'eintr_then_unwritten' and len(observed) == 2):
                        inject = True
                        wait_status = regs.rsi
                        regs.orig_rax = (1 << 64) - 1
                        ptrace(13, pid, ctypes.byref(regs))
            elif inject:
                if mode == 'echild':
                    regs.rax = (1 << 64) - errno.ECHILD
                elif mode == 'zero_pid':
                    regs.rax = 0  # impossible for a blocking exact wait
                elif mode == 'wrong_pid':
                    regs.rax = observed[0] + 1
                elif mode == 'eintr_then_unwritten' and len(observed) == 1:
                    # A faulty EINTR return writes a plausible success status.
                    # The retry must reset its private output sentinel.
                    if libc.ptrace(5, pid, ctypes.c_void_p(wait_status), ctypes.c_void_p(0)) == -1:
                        raise OSError(ctypes.get_errno(), 'PTRACE_POKEDATA')
                    regs.rax = (1 << 64) - errno.EINTR
                elif mode in ('exact_unwritten', 'eintr_then_unwritten'):
                    # Deliberately skip the syscall and leave its output
                    # untouched while spoofing the expected PID. The helper
                    # must retain the slot, not publish a successful join.
                    regs.rax = observed[0]
                else:
                    # Fake a nonterminal status without consuming the real
                    # child; the second call must still reap that same PID.
                    synthetic_status = 0x137f if mode == 'stopped' else 0xffff
                    if libc.ptrace(5, pid, ctypes.c_void_p(wait_status), ctypes.c_void_p(synthetic_status)) == -1:
                        raise OSError(ctypes.get_errno(), 'PTRACE_POKEDATA')
                    regs.rax = observed[0]
                ptrace(13, pid, ctypes.byref(regs))
                inject = False
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
    expected_calls = 3 if mode == 'eintr_then_unwritten' else 2
    assert len(observed) == expected_calls and all(p == observed[0] for p in observed), observed
    assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
finally:
    try:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
