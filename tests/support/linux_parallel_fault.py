"""Trace an emitted parallel binary and inject process/join failures.

The tracee's stdout/stderr are inherited. Diagnostics go to stderr and a JSON
report is written for the Rust test. This is test instrumentation, not a
runtime dependency.

Modes:
  none, mmap, fork, fork2, fork3, fork5, fork10,
  wait_eintr, wait_echild, wait_mismatch, wide, bad_exit,
  nonzero_exit, signaled

The live stopped-child case is implemented separately in
linux_parallel_live_stop.py; it uses a real kernel SIGSTOP, not a forged status.

Fork modes also synthesize an affinity mask with exactly the requested number
of workers. This keeps the tests independent of the host's CPU count. Wait
modes use four workers when possible. Synthetic wait statuses model a child
that has already been reaped; they do not model a live, stopped child. The
latter is covered only by the real-kernel harness in linux_parallel_live_stop.py.
"""
import ctypes
import errno
import json
import os
import signal
import sys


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


def poke(pid, address, value):
    """PTRACE_POKEDATA for an aligned qword in the tracee."""
    result = libc.ptrace(5, pid, ctypes.c_void_p(address), ctypes.c_void_p(value))
    if result == -1:
        raise OSError(ctypes.get_errno(), 'PTRACE_POKEDATA')


if len(sys.argv) not in (3, 4):
    raise SystemExit('usage: linux_parallel_fault.py MODE EXECUTABLE [REPORT]')
mode, executable = sys.argv[1:3]
report = sys.argv[3] if len(sys.argv) == 4 else '/tmp/golda_parallel_fault.json'
modes = (
    'none', 'fork', 'fork2', 'fork3', 'fork5', 'fork10', 'mmap',
    'wait_eintr', 'wait_echild', 'wait_mismatch', 'wide',
    'bad_exit', 'nonzero_exit', 'signaled',
)
assert mode in modes, mode

fork_fail = int(mode[4:]) if mode.startswith('fork') and mode[4:].isdigit() else (
    1 if mode == 'fork' else 0)
# A forkN mode needs N fork attempts. Other fault modes use a small fixed
# worker count so they exercise more than one exact join on any host.
worker_override = fork_fail if mode.startswith('fork') else (0 if mode == 'none' else 4)
status_modes = {'wide', 'bad_exit', 'nonzero_exit', 'signaled'}
# Every wait/status failure is a lost chunk and uses serial recovery.
fail_stop_modes = set()

pid = os.fork()
if pid == 0:
    ptrace(0, 0)  # PTRACE_TRACEME
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

counts = {'fork': 0, 'wait': 0, 'mmap': 0, 'affinity': 0}
injected = False
injection_pending = False
pending_error = 0
status_ptr = 0
status_pid = 0
status_done = False
mismatch_done = False
restart_pending = False
restart_key = None
entry_key = None
affinity_ptr = 0
current = -1

try:
    _, status = os.waitpid(pid, 0)
    assert os.WIFSTOPPED(status)
    ptrace(0x4200, pid, 0x1 | 0x100000)  # TRACESYSGOOD | EXITKILL
    ptrace(24, pid)  # PTRACE_SYSCALL
    entering = True
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        sig = os.WSTOPSIG(status)
        if sig != (signal.SIGTRAP | 0x80):
            # In particular, do not mistake exec's plain SIGTRAP for a
            # syscall-entry stop.
            ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
            continue

        regs = Registers()
        ptrace(12, pid, ctypes.byref(regs))  # PTRACE_GETREGS
        signed_rax = ctypes.c_longlong(regs.rax).value

        if entering:
            if restart_pending:
                same_operation = (
                    (regs.orig_rax, regs.rip, regs.rdi, regs.rsi, regs.rdx,
                     regs.r10, regs.r8, regs.r9)
                    == restart_key
                )
                if signed_rax == -errno.ENOSYS and same_operation:
                    # The kernel's restarted syscall entry is the same
                    # operation, not another fork/wait for the runtime to see.
                    restart_pending = False
                    current = regs.orig_rax
                    entry_key = restart_key
                    entering = False
                    ptrace(24, pid)
                    continue
                if signed_rax != -errno.ENOSYS:
                    # Some kernels can report another restart exit before the
                    # restarted entry. Keep waiting for the entry in that case.
                    entering = True
                    ptrace(24, pid)
                    continue
                # A signal handler can execute other syscalls (notably
                # rt_sigreturn) before the original operation restarts. Process
                # those normally, but retain restart_pending for the matching
                # original entry below.

            current = regs.orig_rax
            entry_key = (regs.orig_rax, regs.rip, regs.rdi, regs.rsi, regs.rdx,
                         regs.r10, regs.r8, regs.r9)
            injection_pending = False
            pending_error = 0
            if current == 57:  # fork
                counts['fork'] += 1
                if fork_fail and counts['fork'] == fork_fail:
                    injection_pending = True
                    pending_error = errno.EAGAIN
            elif current == 61:  # wait4
                counts['wait'] += 1
                status_ptr = regs.rsi
                status_pid = regs.rdi
                if mode == 'wait_eintr' and not injected:
                    injection_pending = True
                    pending_error = errno.EINTR
                elif mode == 'wait_echild' and not injected:
                    injection_pending = True
                    pending_error = errno.ECHILD
            elif current == 9:  # mmap
                counts['mmap'] += 1
                if mode == 'mmap' and not injected:
                    injection_pending = True
                    pending_error = errno.ENOMEM
            elif current == 204:  # sched_getaffinity
                counts['affinity'] += 1
                affinity_ptr = regs.rdx

            if injection_pending:
                # Cancel the syscall at entry. This is essential for fork and
                # mmap: changing only the exit value would leak a real child
                # or mapping while making the runtime believe it failed.
                regs.orig_rax = (1 << 64) - 1
                ptrace(13, pid, ctypes.byref(regs))  # PTRACE_SETREGS
            entering = False
            ptrace(24, pid)
            continue

        # Syscall exit. An injected errno takes precedence over a synthetic
        # restart result: the syscall was cancelled at entry, so there is no
        # kernel operation to restart.
        if injection_pending:
            regs.rax = (-pending_error) & ((1 << 64) - 1)
            ptrace(13, pid, ctypes.byref(regs))
            injected = True
            injection_pending = False
            entering = True
            ptrace(24, pid)
            continue

        if -526 <= signed_rax <= -512:
            # ERESTART*: the kernel will re-enter the same syscall. Do not
            # count or inject that intermediate exit as a completed wait.
            if not restart_pending:
                restart_key = entry_key
            restart_pending = True
            entering = True
            ptrace(24, pid)
            continue

        if (mode == 'wait_mismatch' and current == 61 and not mismatch_done
                and signed_rax == status_pid and status_pid > 0):
            # A positive but wrong PID makes __rt_scope_wait_exact return
            # -EIO. The real child has been reaped, while the runtime must
            # still fail closed rather than treating this as a clean join.
            regs.rax = (status_pid + 1) & ((1 << 64) - 1)
            ptrace(13, pid, ctypes.byref(regs))
            mismatch_done = True
            injected = True

        if (mode in status_modes and current == 61 and not status_done
                and signed_rax == status_pid and status_pid > 0):
            assert status_ptr, 'wait4 did not provide a status pointer'
            value = {
                'wide': 0x10000,         # outside the 16-bit wait-status ABI
                'bad_exit': 0x180,       # exited with invalid low-byte flags
                'nonzero_exit': 0x100,   # terminal exit code 1: recoverable
                'signaled': 9,           # terminal signal 9: recoverable
            }[mode]
            poke(pid, status_ptr, value)
            status_done = True
            injected = True

        if current == 204 and affinity_ptr and worker_override and signed_rax > 0:
            # The helper scans the number of bytes returned by the syscall.
            # Replace the first qword with the requested CPU mask and report
            # the same eight-byte mask length used on this x86-64 host.
            poke(pid, affinity_ptr, (1 << worker_override) - 1)
            regs.rax = 8
            ptrace(13, pid, ctypes.byref(regs))

        entering = True
        ptrace(24, pid)

    code = os.waitstatus_to_exitcode(status)
    stats = {'calls': counts, 'injected': injected, 'exit': code}
    with open(report, 'w', encoding='utf-8') as output:
        json.dump(stats, output)
    expected = 103 if mode in fail_stop_modes else 0
    assert code == expected, (mode, code, stats)
    if mode != 'none':
        assert injected, (mode, stats)
    if mode == 'none':
        pass
    elif mode == 'fork':
        assert counts['fork'] == 1 and counts['wait'] == 0, stats
    elif mode.startswith('fork'):
        assert counts['fork'] == fork_fail and counts['wait'] >= fork_fail - 1, stats
    elif mode == 'mmap':
        assert counts['mmap'] == 1 and counts['fork'] == 0, stats
    elif mode == 'wait_eintr':
        assert counts['wait'] == counts['fork'] + 1, stats
    else:
        assert counts['wait'] >= 1, stats
    print('TRACE', mode, stats, file=sys.stderr, flush=True)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    try:
        os.waitpid(pid, 0)
    except ChildProcessError:
        pass
