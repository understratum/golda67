"""Real-process tests for the private fixed-worker start building block.

These callbacks are test machine code. A future compiler must prove callback
provenance, confinement and exclusive private PID-table ownership.
"""
import ctypes
import errno
import mmap
import os
import signal
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
buffers = []
def code_address(text):
    code = bytes.fromhex(text)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    return ctypes.addressof(ctypes.c_char.from_buffer(buf))
def helper(text, argc):
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(code_address(text))

new, free, load, start, join, join_drop, run_joined = [helper(code, argc) for code, argc in
    zip(sys.argv[1:], [1, 1, 1, 4, 2, 5, 4])]
# Test-only private counters start at offset 8, after the reserved startup
# gate at offset 4. Distinct indices test callback ABI marshalling.
# if index >= 4 return 1; else atomically increment counter[index] and total.
worker = code_address('4883fe04730cf0ff44b708f0ff471831c0c3b801000000c3')
fail_worker = code_address('b801000000c3')
owner = new(0)
assert owner > 0
slots = (ctypes.c_longlong * 4)()
ptr = ctypes.addressof(slots)
try:
    for table, count, callback, word in [
        (ptr, -1, worker, owner), (ptr, 65, worker, owner),
        (0, 1, worker, owner), (ptr + 1, 1, worker, owner),
        (ptr, 1, 0, owner), (ptr, 1, worker, 0), (ptr, 1, worker, owner + 4),
    ]:
        assert start(table, count, callback, word) == -errno.EINVAL
        assert list(slots) == [0, 0, 0, 0]
    # The group starter rejects unsuitable inherited SIGCHLD dispositions
    # before creating children. It cannot prevent later changes/reapers.
    signal.signal(signal.SIGCHLD, signal.SIG_IGN)
    try:
        assert start(ptr, 4, worker, owner) == -errno.EINVAL
        assert list(slots) == [0, 0, 0, 0] and load(owner + 24) == 0
    finally:
        signal.signal(signal.SIGCHLD, signal.SIG_DFL)
    # The whole table is validated before starting the first participant.
    slots[3] = 123
    assert start(ptr, 4, worker, owner) == -errno.EINVAL
    assert run_joined(ptr, 4, worker, owner) == -errno.EINVAL
    assert list(slots) == [0, 0, 0, 123] and load(owner + 24) == 0
    slots[3] = 0
    assert start(ptr, 0, worker, owner) == 0
    assert start(ptr, 4, worker, owner) == 0
    assert all(p > 0 for p in slots) and len(set(slots)) == 4
    assert join(ptr, 4) == 0 and list(slots) == [0, 0, 0, 0]
    assert [load(owner + 8 + 4 * i) for i in range(5)] == [1, 1, 1, 1, 4]
    assert run_joined(ptr, 4, worker, owner) == 0
    assert list(slots) == [0, 0, 0, 0]
    assert [load(owner + 8 + 4 * i) for i in range(5)] == [2, 2, 2, 2, 8]
    assert run_joined(ptr, 2, fail_worker, owner) == -errno.EIO
    assert list(slots) == [0, 0, 0, 0] and load(owner + 24) == 8

    # Nonzero callback results become abnormal child statuses. All children
    # are reaped, but join-and-drop retains the owner on the first error.
    assert start(ptr, 2, fail_worker, owner) == 0
    status = ctypes.c_longlong(99)
    assert join_drop(owner, ptr, 4, ctypes.addressof(status), 1) == owner
    assert status.value == -errno.EIO and list(slots) == [0, 0, 0, 0]
    assert load(owner + 24) == 8
    assert join_drop(owner, ptr, 4, ctypes.addressof(status), 1) == 0
    assert status.value == 0
    owner = 0
finally:
    for pid in slots:
        if pid <= 0:
            continue
        try:
            reaped, _ = os.waitpid(pid, os.WNOHANG)
            if reaped == 0:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
        except (ProcessLookupError, ChildProcessError):
            pass
    if owner:
        assert free(owner) == 0
