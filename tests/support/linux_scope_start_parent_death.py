"""Kill a traced group starter mid-fork and observe its gated worker exit.

The test process is a child subreaper, so the orphan can be reaped exactly.
The PID table is shared only so this external observer can read the PID; real
callers must use a private, exclusive table. This checks one crash point and
is not a general parent/worker crash-recovery protocol.
"""
import ctypes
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
assert libc.prctl(36, 1, 0, 0, 0) == 0  # PR_SET_CHILD_SUBREAPER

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

new, free, load, start = [helper(code, argc) for code, argc in zip(sys.argv[1:], [1, 1, 1, 4])]
worker = code_address('f0ff0731c0c3')
owner = new(0)
assert owner > 0
table = mmap.mmap(-1, 32)
slots = (ctypes.c_longlong * 4).from_buffer(table)
pid = os.fork()
if pid == 0:
    try:
        ptrace(0, 0)
        os.kill(os.getpid(), signal.SIGSTOP)
        start(ctypes.addressof(slots), 4, worker, owner)
        os._exit(7)  # tracer must kill at second fork before return
    except BaseException:
        os._exit(8)

worker_pid = 0
worker_reaped = False
parent_reaped = False
try:
    _, status = os.waitpid(pid, 0)
    assert os.WIFSTOPPED(status)
    ptrace(0x4200, pid, 0x1 | 0x100000)
    ptrace(24, pid)
    entering, forks = True, 0
    while True:
        _, status = os.waitpid(pid, 0)
        assert os.WIFSTOPPED(status), status
        sig = os.WSTOPSIG(status)
        if sig == signal.SIGTRAP | 0x80:
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))
            if entering and regs.orig_rax == 57:
                forks += 1
                if forks == 2:
                    worker_pid = slots[0]
                    assert worker_pid > 0 and list(slots)[1:] == [0, 0, 0]
                    os.kill(pid, signal.SIGKILL)
                    _, status = os.waitpid(pid, 0)
                    parent_reaped = True
                    assert os.WIFSIGNALED(status) and os.WTERMSIG(status) == signal.SIGKILL
                    break
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
    # waitpid(parent) returned only after Linux reparented its children to this
    # subreaper. Block on the exact worker instead of sleep-polling; SIGALRM
    # bounds a broken gate and raises into the cleanup path.
    def timed_out(signum, frame):
        raise TimeoutError('worker did not exit after parent death')
    previous_alarm = signal.signal(signal.SIGALRM, timed_out)
    signal.alarm(5)
    try:
        reaped, status = os.waitpid(worker_pid, 0)
        worker_reaped = True
        assert reaped == worker_pid and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 1
    finally:
        signal.alarm(0)
        signal.signal(signal.SIGALRM, previous_alarm)
    assert load(owner) == 0  # callback never started
finally:
    if not parent_reaped:
        try:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
        except (ProcessLookupError, ChildProcessError):
            pass
    if worker_pid and not worker_reaped:
        try:
            reaped, _ = os.waitpid(worker_pid, os.WNOHANG)
            if not reaped:
                os.kill(worker_pid, signal.SIGKILL)
                os.waitpid(worker_pid, 0)
        except (ProcessLookupError, ChildProcessError):
            pass
    assert free(owner) == 0
