"""ptrace fault injection for the private pidfd complete-scope runtime.

The injected syscall does not run. All earlier clones, waitids, closes and
unmaps are real; the worker and output pointer are test-only trusted
capabilities. Injected close errors test the descriptor-cleanup contract:
a failed close retains its slot and must fail-stop the composition, never
return with a descriptor of unknown state.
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

def peek(pid, addr):
    ctypes.set_errno(0)
    result = libc.ptrace(2, pid, ctypes.c_void_p(addr), None)
    if result == -1 and ctypes.get_errno():
        raise OSError(ctypes.get_errno(), 'ptrace peek')
    return result & ((1 << 64) - 1)

buffers = []
def address(text):
    code = bytes.fromhex(text)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    return ctypes.addressof(ctypes.c_char.from_buffer(buf))

execute = ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * 4))(address(sys.argv[1]))
worker = address('f0ff0731c0c3')
mode = sys.argv[2]
fail_index = int(sys.argv[3]) if mode == 'start' else 1
MODES = ('map', 'start', 'join', 'double', 'eintr', 'unresolved', 'closefault',
         'unmap', 'sigpositive', 'sigerror', 'sigzero', 'sighandler', 'sigflags')
assert mode in MODES and 0 <= fail_index < 4
pid = os.fork()
if pid == 0:
    result = ctypes.c_longlong(-999)
    try:
        ptrace(0, 0)
        os.kill(os.getpid(), signal.SIGSTOP)
        status = execute(7, 4, worker, ctypes.addressof(result))
        if mode == 'map':
            valid = status == -errno.ENOMEM and result.value == -999
        elif mode == 'start':
            valid = status == -errno.EAGAIN and result.value == -999
        elif mode == 'eintr':
            valid = status == 0 and result.value == 11
        elif mode in ('sigpositive', 'sigerror', 'sigzero', 'sighandler', 'sigflags'):
            if mode == 'sigpositive':
                expected, expected_result = -errno.EINVAL, -999
            elif mode == 'sigerror':
                expected, expected_result = -errno.EINTR, -999
            elif mode == 'sigzero':
                # Synthetic success: the whole composition runs; each worker
                # increments owner[0] (initial 7) exactly once.
                expected, expected_result = 0, 11
            else:
                # sighandler/sigflags: partial output must be rejected.
                expected, expected_result = -errno.EINVAL, -999
            valid = status == expected and result.value == expected_result
        else:
            valid = False  # A failed join, unresolved record or close must never return.
        os._exit(0 if valid else 2)
    except BaseException:
        os._exit(3)

try:
    _, status = os.waitpid(pid, 0)
    assert os.WIFSTOPPED(status)
    ptrace(0x4200, pid, 0x1 | 0x100000)  # TRACESYSGOOD | EXITKILL
    ptrace(24, pid)  # SYSCALL
    entering, injected, map_entry, owner = True, None, False, None
    sig_output = None
    maps = clones = waits = unmaps = sigchecks = closes = 0
    before_unmap = None
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        sig = os.WSTOPSIG(status)
        if sig == (signal.SIGTRAP | 0x80):
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))  # GETREGS
            if entering:
                map_entry = (regs.orig_rax == 9 and regs.rdi == 0 and regs.rsi == 4096 and
                             regs.rdx == 3 and regs.r10 == 0x21)
                if map_entry:
                    maps += 1
                    if mode == 'map':
                        injected = errno.ENOMEM
                elif regs.orig_rax == 13 and regs.rdi == signal.SIGCHLD and regs.rsi == 0:
                    assert regs.rdx != 0 and regs.r10 == 8
                    sigchecks += 1
                    sig_output = regs.rdx
                    if mode in ('sigzero', 'sighandler', 'sigflags'):
                        injected = 0  # synthetic success; optional partial output is written below
                    elif mode == 'sigpositive':
                        injected = -1  # synthetic +1; output is not initialized
                    elif mode == 'sigerror':
                        injected = errno.EINTR
                elif regs.orig_rax == 56:  # clone(CLONE_PIDFD|SIGCHLD)
                    clones += 1
                    if mode in ('start', 'double') and clones == fail_index + 1:
                        injected = errno.EAGAIN
                    elif mode == 'unresolved' and clones == 2:
                        # Positive clone result without an fd write: the helper
                        # must record the PID as unresolved and fail-stop.
                        injected = -0x1234
                elif regs.orig_rax == 247:  # waitid(P_PIDFD, ...)
                    assert regs.rdi == 3 and regs.r10 == 4 and regs.rdx != 0
                    waits += 1
                    if mode in ('join', 'double') and waits == 1:
                        injected = errno.ECHILD
                    elif mode == 'eintr' and waits <= 3:
                        injected = errno.EINTR
                elif regs.orig_rax == 3:  # close
                    closes += 1
                    if mode == 'closefault' and closes == 1:
                        injected = errno.EBADF
                elif regs.orig_rax == 11 and owner is not None and regs.rdi == owner:
                    assert regs.rsi == 4096
                    unmaps += 1
                    before_unmap = peek(pid, owner) & 0xffffffff
                    # The private execute helper holds its caller output in
                    # callee-saved r14. The result must not be published even
                    # immediately before a real or injected cleanup syscall.
                    assert peek(pid, regs.r14) == ((1 << 64) - 999)
                    if mode == 'unmap':
                        injected = errno.EINTR
                elif regs.orig_rax == 231 and regs.rdi in (103, 104):
                    # Fail-stop must not have published a normal result either.
                    assert peek(pid, regs.r14) == ((1 << 64) - 999)
                if injected is not None:
                    regs.orig_rax = (1 << 64) - 1
                    ptrace(13, pid, ctypes.byref(regs))  # SETREGS
            else:
                if injected is not None:
                    if mode == 'sigzero':
                        # Synthetic full success: both inspected output qwords
                        # show an empty mask, so sigchld_safe proceeds.
                        for off in (0, 8):
                            result = libc.ptrace(5, pid, ctypes.c_void_p(sig_output + off), ctypes.c_void_p(0))
                            if result == -1:
                                raise OSError(ctypes.get_errno(), 'ptrace poke')
                    elif regs.orig_rax == (1 << 64) - 1 and mode in ('sighandler', 'sigflags'):
                        # POKEDATA only one inspected qword; the other must
                        # retain its unsafe sentinel. No kernel query ran.
                        result = libc.ptrace(5, pid, ctypes.c_void_p(sig_output + (8 if mode == 'sigflags' else 0)), ctypes.c_void_p(0))
                        if result == -1:
                            raise OSError(ctypes.get_errno(), 'ptrace poke')
                    regs.rax = (-injected) & ((1 << 64) - 1)
                    ptrace(13, pid, ctypes.byref(regs))
                    injected = None
                elif map_entry:
                    assert 0 < regs.rax < (1 << 63)
                    owner = regs.rax
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if sig in (signal.SIGSTOP, signal.SIGTRAP) else sig)
    assert maps == 1, (mode, maps)
    assert os.WIFEXITED(status), status
    code = os.WEXITSTATUS(status)
    if mode == 'map':
        assert code == 0 and clones == waits == closes == unmaps == 0
    elif mode == 'start':
        # waitid may be interrupted by a sibling's death and retried, so
        # wait attempts can exceed joins; close runs exactly once per
        # recorded descriptor and must match the recorded children.
        assert code == 0 and clones == fail_index + 1
        assert waits >= fail_index and unmaps == 1 and before_unmap == 7
        assert closes == fail_index, (closes, fail_index)
    elif mode == 'unmap':
        assert code == 104 and clones == 4 and waits >= 4
        assert unmaps == 1 and before_unmap == 11
    elif mode == 'eintr':
        assert code == 0 and clones == 4 and waits >= 7
        assert unmaps == 1 and before_unmap == 11
        assert closes >= 4, closes
    elif mode == 'unresolved':
        # The recorded unresolved PID (and any sibling retained pair) must
        # fail-stop before the owner is unmapped or output published.
        assert code == 103 and clones == 2 and unmaps == 0
    elif mode == 'closefault':
        # All children joined, but the failed close keeps its slot: the
        # composition must fail-stop instead of returning with an open or
        # unknown-state descriptor.
        assert code == 103 and clones == 4 and waits >= 4 and closes >= 1
        assert unmaps == 0
    elif mode in ('sigpositive', 'sigerror', 'sighandler', 'sigflags'):
        # sigchld_safe failed before any worker started: no clones, no joins,
        # no closes; the owner word must still be released with its initial
        # value intact (unmap observed before release, no result published).
        assert code == 0 and sigchecks == 1, (mode, code, sigchecks)
        assert clones == waits == closes == 0 and unmaps == 1, (mode, clones, waits, closes, unmaps)
        assert before_unmap == 7, (mode, before_unmap)
    elif mode == 'sigzero':
        # Synthetic sigchld success: the full composition must run to
        # completion and publish exactly the four increments.
        assert code == 0 and sigchecks == 1, (mode, code, sigchecks)
        assert clones == 4 and waits >= 4 and closes >= 4, (mode, clones, waits, closes)
        assert unmaps == 1 and before_unmap == 11, (mode, unmaps, before_unmap)
    else:
        assert code == 103 and waits >= 1 and unmaps == 0
        assert clones == (2 if mode == 'double' else 4)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    except (ProcessLookupError, ChildProcessError):
        pass
