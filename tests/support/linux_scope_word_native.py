"""Exercise internal Linux x86-64 shared-word helpers across real fork.

This is runtime-building-block evidence only; no source API or compiler
ownership/provenance guarantee is implied. The compiler emits these bytes.
"""
import ctypes
import errno
import mmap
import os
import signal
import sys
import time

# Each isolated test owns its children regardless of inherited SIGCHLD.
signal.signal(signal.SIGCHLD, signal.SIG_DFL)

buffers = []
def func(hex_code, *args):
    code = bytes.fromhex(hex_code)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    address = ctypes.addressof(ctypes.c_char.from_buffer(buf))
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * len(args)))(address)

new = func(sys.argv[1], 0)
free = func(sys.argv[2], 0)
load = func(sys.argv[3], 0)
store = func(sys.argv[4], 0, 0)
wait = func(sys.argv[5], 0, 0)
wake = func(sys.argv[6], 0, 0)
cas = func(sys.argv[7], 0, 0, 0)
create = func(sys.argv[8], 0, 0, 0)
drop = func(sys.argv[9], 0, 0, 0)

status = ctypes.c_longlong(77)
status_ptr = ctypes.addressof(status)
assert create(3, status_ptr, 0) == 0 and status.value == 77
assert create(3, status_ptr, -1) == 0 and status.value == 77
assert create(3, 0, 1) == 0
assert create(3, status_ptr + 1, 1) == 0 and status.value == 77
assert create(-1, status_ptr, 1) == 0 and status.value == -errno.EINVAL
assert create(1 << 32, status_ptr, 1) == 0 and status.value == -errno.EINVAL
checked = create(0xfedcba98, status_ptr, 1)
assert checked > 0 and status.value == 0 and load(checked) == 0xfedcba98
status.value = 77
assert drop(checked, status_ptr, 0) == checked and status.value == 77
assert drop(checked, status_ptr, -1) == checked and status.value == 77
assert drop(checked, status_ptr + 1, 1) == checked and status.value == 77
assert load(checked) == 0xfedcba98
assert drop(checked, status_ptr, 1) == 0 and status.value == 0
status.value = 77
assert drop(0, status_ptr, 1) == 0 and status.value == 0
assert drop(1, status_ptr, 1) == 1 and status.value == -errno.EINVAL

assert new(-1) == -errno.EINVAL
assert new(1 << 32) == -errno.EINVAL
assert free(0) == -errno.EINVAL
for fn in (load,):
    assert fn(0) == -errno.EINVAL
for fn in (store, wait, wake):
    assert fn(0, 0) == -errno.EINVAL

word = new(0xffffffff)
assert word > 0 and word % 4096 == 0, word
try:
    assert load(word) == 0xffffffff
    assert cas(word, 0xffffffff, 17) == 0xffffffff and load(word) == 17
    assert cas(word, 99, 42) == 17 and load(word) == 17
    assert cas(word, -1, 0) == -errno.EINVAL
    assert cas(word, 17, 1 << 32) == -errno.EINVAL
    assert store(word, -1) == -errno.EINVAL
    assert store(word, 1 << 32) == -errno.EINVAL
    assert wait(word, 1 << 32) == -errno.EINVAL
    assert wake(word, 1 << 31) == -errno.EINVAL
    assert load(word + 1) == -errno.EINVAL
    assert store(word, 0) == 0 and load(word) == 0
    assert wait(word, 1) == -errno.EAGAIN
    assert wake(word, 0) == 0

    # Observe the same word after fork, then arrange a genuine FUTEX_WAKE
    # while the child is blocked in FUTEX_WAIT. Repeated wake calls also
    # tolerate the child not having entered the kernel yet.
    pid = os.fork()
    if pid == 0:
        try:
            signal.signal(signal.SIGALRM, signal.SIG_DFL)
            signal.alarm(8)
            if load(word) != 0:
                os._exit(2)
            result = wait(word, 0)
            os._exit(0 if result == 0 else 3)
        except BaseException:
            os._exit(4)
    deadline = time.monotonic() + 5
    try:
        while True:
            count = wake(word, 1)
            assert count >= 0, count
            if count == 1:
                break
            assert time.monotonic() < deadline, 'child did not enter futex wait'
            time.sleep(0.001)
        got, status = os.waitpid(pid, 0)
        assert got == pid and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
    except BaseException:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
        raise

    # A real signal interrupts WAIT. The helper propagates EINTR rather than
    # retrying an indefinitely blocking operation behind the caller's back.
    pid = os.fork()
    if pid == 0:
        try:
            signal.signal(signal.SIGALRM, lambda sig, frame: None)
            signal.siginterrupt(signal.SIGALRM, True)
            signal.setitimer(signal.ITIMER_REAL, 0.05)
            os._exit(0 if wait(word, 0) == -errno.EINTR else 6)
        except BaseException:
            os._exit(7)
    _, status = os.waitpid(pid, 0)
    assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status

    # A child's sequentially consistent store is visible in the parent.
    pid = os.fork()
    if pid == 0:
        os._exit(0 if store(word, 0xfedcba98) == 0 else 5)
    _, status = os.waitpid(pid, 0)
    assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0
    assert load(word) == 0xfedcba98

    # Actual concurrent read-modify-write on the same shared word. This is a
    # runtime atomicity test, not evidence for optimizer/SIR ordering.
    assert store(word, 0) == 0
    children = []
    for _ in range(2):
        pid = os.fork()
        if pid == 0:
            signal.signal(signal.SIGALRM, signal.SIG_DFL)
            signal.alarm(8)
            for _ in range(500):
                while True:
                    old = load(word)
                    if cas(word, old, old + 1) == old:
                        break
            os._exit(0)
        children.append(pid)
    for pid in children:
        _, status = os.waitpid(pid, 0)
        assert os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0, status
    assert load(word) == 1000

    # Contended futex mutex with four real process participants: a waiter
    # always rechecks the predicate, and EAGAIN/EINTR/spurious wake are normal.
    # The second mapping is an atomic counter guarded by the first word.
    counter = new(0)
    assert counter > 0
    try:
        assert store(word, 0) == 0
        children = []
        for _ in range(4):
            pid = os.fork()
            if pid == 0:
                signal.signal(signal.SIGALRM, signal.SIG_DFL)
                signal.alarm(10)
                for _ in range(200):
                    while cas(word, 0, 1) != 0:
                        result = wait(word, 1)
                        if result not in (0, -errno.EAGAIN, -errno.EINTR):
                            os._exit(8)
                    value = load(counter)
                    if store(counter, value + 1) != 0:
                        os._exit(9)
                    if store(word, 0) != 0 or wake(word, 1) < 0:
                        os._exit(10)
                os._exit(0)
            children.append(pid)
        results = [os.waitpid(pid, 0)[1] for pid in children]
        assert all(os.WIFEXITED(status) and os.WEXITSTATUS(status) == 0 for status in results), results
        assert load(counter) == 800
    finally:
        assert free(counter) == 0
finally:
    assert free(word) == 0
