"""Synthetic skipped-syscall faults for private pidfd helpers.

These tests inject false results, not real kernel failures, and cannot prevent
an interceptor from forging a complete valid status or a matching pidfd.
"""
import ctypes
import errno
import fcntl
import mmap
import os
import signal
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
signal.alarm(12)
class Registers(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulonglong) for name in (
        'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi '
        'orig_rax rip cs eflags rsp ss fs_base gs ds es fs gs').split()]
libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.restype = ctypes.c_long

def ptrace(request, pid, addr=0, data=0):
    ctypes.set_errno(0)
    result = libc.ptrace(request, pid, ctypes.c_void_p(addr), ctypes.c_void_p(data))
    if result == -1 and ctypes.get_errno():
        raise OSError(ctypes.get_errno(), 'ptrace')
    return result

def regs_get(pid):
    result = Registers()
    ptrace(12, pid, data=ctypes.addressof(result))
    return result

def regs_put(pid, regs):
    ptrace(13, pid, data=ctypes.addressof(regs))

def poke(pid, address, value):
    ptrace(5, pid, addr=address, data=value)

buffers = []
def helper(text, argc):
    code = bytes.fromhex(text)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    addr = ctypes.addressof(ctypes.c_char.from_buffer(buf))
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(addr)

clone, join = helper(sys.argv[1], 2), helper(sys.argv[2], 2)
mode = sys.argv[3]
assert mode in ('clone_unwritten', 'clone_wide', 'clone_wide_fd', 'clone_error', 'wait_unwritten', 'wait_partial', 'wait_eintr_stale', 'wait_positive', 'wait_error', 'wait_wrong_pid', 'wait_bad_signo', 'wait_bad_code', 'wait_bad_status', 'wait_table_unwritten')
if mode.startswith('wait'):
    # Independently probe P_PIDFD availability; no helper fault may be treated
    # as a skip once this real kernel path is known to work.
    if not hasattr(os, 'pidfd_open'):
        print('SKIP pidfd_open unavailable', flush=True)
        sys.exit(77)
    probe = os.fork()
    if probe == 0:
        os._exit(0)
    fd = None
    try:
        fd = os.pidfd_open(probe, 0)
        event = os.waitid(getattr(os, 'P_PIDFD', 3), fd, os.WEXITED)
        assert event.si_pid == probe and event.si_code == os.CLD_EXITED
    except OSError as exc:
        os.waitpid(probe, 0)
        if exc.errno in (errno.ENOSYS, errno.EINVAL, errno.EPERM):
            print(f'SKIP P_PIDFD unavailable errno={exc.errno}', flush=True)
            sys.exit(77)
        raise
    finally:
        if fd is not None:
            os.close(fd)
traced = os.fork()
if traced == 0:
    child = None
    try:
        if mode.startswith('clone'):
            slots = (ctypes.c_longlong * 2)(0, -1)
            ptrace(0, 0)
            os.kill(os.getpid(), signal.SIGSTOP)
            result = clone(ctypes.addressof(slots), ctypes.addressof(slots) + 8)
            if mode in ('clone_unwritten', 'clone_wide', 'clone_wide_fd'):
                expected_pid = 777 if mode == 'clone_unwritten' else 1 << 31
                expected_fd = 7 if mode == 'clone_wide_fd' else -1
                valid = result == -errno.EIO and list(slots) == [expected_pid, expected_fd]
            else:
                valid = result == -errno.EAGAIN and list(slots) == [0, -1]
        else:
            reader, writer = os.pipe()
            child = os.fork()
            if child == 0:
                os.close(writer)
                os.read(reader, 1)  # held alive through the fabricated wait
                os._exit(0)
            os.close(reader)
            if not hasattr(os, 'pidfd_open'):
                os.write(writer, b'x'); os.close(writer); os.waitpid(child, 0); os._exit(77)
            try:
                fd = os.pidfd_open(child, 0)
            except OSError as exc:
                os.write(writer, b'x'); os.close(writer); os.waitpid(child, 0)
                os._exit(77 if exc.errno in (errno.ENOSYS, errno.EINVAL, errno.EPERM) else 2)
            ptrace(0, 0)
            os.kill(os.getpid(), signal.SIGSTOP)
            if mode == 'wait_table_unwritten':
                # The first wait is forged as success without siginfo; a real
                # second child must nevertheless be joined and both fds kept.
                later = os.fork()
                if later == 0:
                    os._exit(0)
                later_fd = os.pidfd_open(later, 0)
                table = (ctypes.c_longlong * 4)(child, fd, later, later_fd)
                join_all = helper(sys.argv[4], 2)
                result = join_all(ctypes.addressof(table), 2)
                valid = (result == -errno.EIO and list(table) == [child, fd, 0, later_fd]
                         and fcntl.fcntl(fd, fcntl.F_GETFD) >= 0
                         and fcntl.fcntl(later_fd, fcntl.F_GETFD) >= 0)
                os.close(later_fd)
            else:
                result = join(fd, child)
                valid = result == (-errno.ECHILD if mode == 'wait_error' else -errno.EIO)
            # A skipped/partial wait must not be accepted. The child is still
            # alive, and a later genuine wait on the same handle must reap it.
            os.write(writer, b'x'); os.close(writer)
            second = join(fd, child)
            os.close(fd)
            valid = valid and second == 0
            child = None
        os._exit(0 if valid else 3)
    except BaseException:
        if child:
            try:
                os.kill(child, signal.SIGKILL)
                os.waitpid(child, 0)
            except (ProcessLookupError, ChildProcessError):
                pass
        os._exit(4)

try:
    _, status = os.waitpid(traced, 0)
    if os.WIFEXITED(status) and os.WEXITSTATUS(status) == 77:
        print('SKIP pidfd_open unavailable', flush=True)
        sys.exit(77)
    assert os.WIFSTOPPED(status), status
    ptrace(0x4200, traced, data=0x1 | 0x100000)
    ptrace(24, traced)
    entering, active, injections = True, False, 0
    while True:
        _, status = os.waitpid(traced, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        assert os.WIFSTOPPED(status), status
        sig = os.WSTOPSIG(status)
        if sig == (signal.SIGTRAP | 0x80):
            regs = regs_get(traced)
            if entering:
                matches = ((mode.startswith('clone') and regs.orig_rax == 56 and regs.rdi == 0x1011)
                           or (mode.startswith('wait') and regs.orig_rax == 247 and regs.rdi == 3))
                if matches and mode.startswith('clone'):
                    assert regs.rsi == 0 and regs.rdx != 0 and regs.r10 == 0 and regs.r8 == 0
                if matches and mode.startswith('wait'):
                    assert regs.rsi < (1 << 31) and regs.rdx != 0 and regs.r10 == 4 and regs.r8 == 0
                limit = 2 if mode == 'wait_eintr_stale' else 1
                if matches and injections < limit:
                    active = True
                    injections += 1
                    if mode == 'clone_wide_fd':
                        # Fake a wide PID with a nonnegative fd to ensure the
                        # unresolved result preserves both recorded resources.
                        poke(traced, regs.rdx, 7)
                    elif mode == 'wait_partial':
                        # Only si_signo is written; other sentinels must reject.
                        poke(traced, regs.rdx, 17)
                    elif mode in ('wait_wrong_pid', 'wait_bad_signo', 'wait_bad_code', 'wait_bad_status'):
                        poke(traced, regs.rdx, 0 if mode == 'wait_bad_signo' else 17)
                        poke(traced, regs.rdx + 8, 2 if mode == 'wait_bad_code' else 1)
                        pid = (regs.r12 & 0xffffffff) + (1 if mode == 'wait_wrong_pid' else 0)
                        poke(traced, regs.rdx + 16, pid)
                        poke(traced, regs.rdx + 24, 42 if mode == 'wait_bad_status' else 0)
                    elif mode == 'wait_eintr_stale' and injections == 1:
                        # A fully fake success record is written with EINTR;
                        # the next attempt must reset every inspected field.
                        poke(traced, regs.rdx, 17)
                        poke(traced, regs.rdx + 8, 1)
                        poke(traced, regs.rdx + 16, regs.r12 & 0xffffffff)
                        poke(traced, regs.rdx + 24, 0)
                    regs.orig_rax = (1 << 64) - 1
                    regs_put(traced, regs)
            elif active:
                if mode == 'clone_unwritten': value = 777
                elif mode in ('clone_wide', 'clone_wide_fd'): value = 1 << 31
                elif mode == 'clone_error': value = -errno.EAGAIN
                elif mode == 'wait_positive': value = 1
                elif mode == 'wait_error': value = -errno.ECHILD
                elif mode == 'wait_eintr_stale' and injections == 1: value = -errno.EINTR
                else: value = 0
                regs.rax = value & ((1 << 64) - 1)
                regs_put(traced, regs)
                active = False
            entering = not entering
            ptrace(24, traced)
        else:
            ptrace(24, traced, data=0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
    assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, (mode, status)
    assert injections == (2 if mode == 'wait_eintr_stale' else 1), (mode, injections)
finally:
    try:
        os.kill(traced, signal.SIGKILL)
        os.waitpid(traced, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
