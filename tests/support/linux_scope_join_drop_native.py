"""Test the internal join-before-drop composition with real child processes.

This fixture supplies exclusive PID slots and rules out untracked participants;
the helper alone does not establish those prerequisites in Golda programs.
"""
import ctypes
import errno
import mmap
import os
import signal
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
buffers = []
def helper(text, argc):
    code = bytes.fromhex(text)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(
        ctypes.addressof(ctypes.c_char.from_buffer(buf)))

new, load, free, fork, join_drop = [helper(code, argc) for code, argc in
    zip(sys.argv[1:], [1, 1, 1, 1, 5])]
status = ctypes.c_longlong(99)
status_ptr = ctypes.addressof(status)
slots = (ctypes.c_longlong * 1)()
owner = new(42)
assert owner > 0
read_gate, write_gate = os.pipe()
pid = fork(ctypes.addressof(slots))
if pid == 0:
    os.close(write_gate)
    signal.signal(signal.SIGALRM, signal.SIG_DFL)
    signal.alarm(8)
    permitted = os.read(read_gate, 1)
    os.close(read_gate)
    os._exit(0 if permitted == b'R' and load(owner) == 42 else 2)
os.close(read_gate)
assert pid > 0 and slots[0] == pid
try:
    # Invalid status must neither join nor consume the word.
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 0) == owner
    assert slots[0] == pid and status.value == 99 and load(owner) == 42
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, -1) == owner
    assert slots[0] == pid and status.value == 99
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr + 1, 1) == owner
    assert slots[0] == pid and status.value == 99
    assert join_drop(owner, ctypes.addressof(slots), 1, 0, 1) == owner
    # Invalid status paths above ran while the actual child was blocked and
    # still held its inherited mapping, not merely during an assumed delay.
    assert os.write(write_gate, b'R') == 1
    os.close(write_gate)
    write_gate = -1
    result = join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 1)
    assert result == 0 and status.value == 0 and slots[0] == 0
    owner = 0
finally:
    if write_gate >= 0:
        os.close(write_gate)
    if slots[0] > 0:
        try:
            os.kill(slots[0], signal.SIGKILL)
            os.waitpid(slots[0], 0)
        except (ProcessLookupError, ChildProcessError):
            pass
    if owner:
        assert free(owner) == 0

# An invalid/unresolved PID keeps the mapping and the PID slot intact.
owner = new(77)
assert owner > 0
try:
    for invalid_count in (-1, 65):
        assert join_drop(owner, ctypes.addressof(slots), invalid_count, status_ptr, 1) == owner
        assert status.value == -errno.EINVAL and load(owner) == 77
    assert join_drop(owner, 0, 1, status_ptr, 1) == owner
    assert status.value == -errno.EINVAL and load(owner) == 77
    slots[0] = -5
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 1) == owner
    assert status.value == -errno.EINVAL and slots[0] == -5 and load(owner) == 77
    slots[0] = 0
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 1) == 0
    assert status.value == 0
    owner = 0
finally:
    if owner:
        assert free(owner) == 0

# An externally reaped child yields ECHILD and must not authorize unmap.
owner = new(79)
pid = os.fork()
if pid == 0:
    os._exit(0)
os.waitpid(pid, 0)
slots[0] = pid
try:
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 1) == owner
    assert status.value == -errno.ECHILD and slots[0] == pid and load(owner) == 79
    # This fixture itself performed the exact reap, so it may clear the slot.
    slots[0] = 0
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 1) == 0
    owner = 0
finally:
    if owner:
        assert free(owner) == 0

# A ptrace stop is not termination. Keep both PID and mapping until continued
# and reaped. In particular, never unmap merely because wait4 returned a PID.
libc = ctypes.CDLL(None, use_errno=True)
libc.ptrace.restype = ctypes.c_long
owner = new(80)
pid = os.fork()
if pid == 0:
    if libc.ptrace(0, 0, None, None) != 0:
        os._exit(9)
    os.kill(os.getpid(), signal.SIGSTOP)
    os._exit(0 if load(owner) == 80 else 10)
slots[0] = pid
try:
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 1) == owner
    assert status.value == -errno.EIO and slots[0] == pid and load(owner) == 80
    assert libc.ptrace(7, pid, None, None) == 0  # PTRACE_CONT
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 1) == 0
    assert status.value == 0 and slots[0] == 0
    owner = 0
finally:
    if slots[0] > 0:
        try:
            os.kill(slots[0], signal.SIGKILL)
            os.waitpid(slots[0], 0)
        except (ProcessLookupError, ChildProcessError):
            pass
    if owner:
        assert free(owner) == 0

# A failed worker was reaped, but its error retains ownership. A later
# explicit retry with the now-empty table may unmap once the caller decides.
owner = new(88)
assert owner > 0
slots[0] = 0
pid = fork(ctypes.addressof(slots))
if pid == 0:
    os._exit(7)
assert pid > 0
try:
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 1) == owner
    assert status.value == -errno.EIO and slots[0] == 0 and load(owner) == 88
    assert join_drop(owner, ctypes.addressof(slots), 1, status_ptr, 1) == 0
    assert status.value == 0
    owner = 0
finally:
    if slots[0] > 0:
        try:
            os.kill(slots[0], signal.SIGKILL)
            os.waitpid(slots[0], 0)
        except (ProcessLookupError, ChildProcessError):
            pass
    if owner:
        assert free(owner) == 0
