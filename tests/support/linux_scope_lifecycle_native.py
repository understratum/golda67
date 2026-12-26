"""Exercise internal fork/word/join building blocks as one bounded scenario.

This deliberately coordinates children from Python and assumes exclusive PID
and mapping ownership. It is not evidence of compiler-enforced scoped safety.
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

sigcheck, fork, join_drop, new, free, load, store, cas, wait, wake = [
    helper(code, argc) for code, argc in zip(sys.argv[1:], [0, 1, 5, 1, 1, 1, 2, 3, 2, 2])]
assert sigcheck() == 0
words = [new(0) for _ in range(3)]  # start gate, ready count, shared count
assert all(w > 0 for w in words)
gate, ready, counter = words
slots = (ctypes.c_longlong * 4)()
ready_read, ready_write = os.pipe()
unrelated = os.fork()
if unrelated == 0:
    os._exit(23)
try:
    for i in range(4):
        pid = fork(ctypes.addressof(slots) + i * ctypes.sizeof(ctypes.c_longlong))
        if pid == 0:
            os.close(ready_read)
            signal.signal(signal.SIGALRM, signal.SIG_DFL)
            signal.alarm(10)
            while True:
                old = load(ready)
                if cas(ready, old, old + 1) == old:
                    break
            os.write(ready_write, b'R')
            os.close(ready_write)
            while load(gate) == 0:
                result = wait(gate, 0)
                if result not in (0, -errno.EAGAIN, -errno.EINTR):
                    os._exit(3)
            for _ in range(300):
                while True:
                    old = load(counter)
                    if cas(counter, old, old + 1) == old:
                        break
            os._exit(0)
        assert pid > 0 and slots[i] == pid
    os.close(ready_write)
    ready_write = -1
    # Each child signals only after its real shared CAS. A pipe read blocks
    # until readiness without sleep-polling; an alarm bounds failures.
    def timed_out(signum, frame):
        raise TimeoutError('workers did not become ready')
    previous_alarm = signal.signal(signal.SIGALRM, timed_out)
    signal.alarm(5)
    try:
        received = b''
        while len(received) < 4:
            chunk = os.read(ready_read, 4 - len(received))
            assert chunk, 'worker exited before signaling readiness'
            received += chunk
        assert received == b'RRRR' and load(ready) == 4
    finally:
        signal.alarm(0)
        signal.signal(signal.SIGALRM, previous_alarm)
    assert store(gate, 1) == 0
    assert 0 <= wake(gate, 4) <= 4
    status = ctypes.c_longlong(99)
    result = join_drop(gate, ctypes.addressof(slots), len(slots), ctypes.addressof(status), 1)
    if result == 0:
        words.remove(gate)
    assert result == 0 and status.value == 0
    assert list(slots) == [0, 0, 0, 0]
    assert load(counter) == 1200
    pid, status = os.waitpid(unrelated, 0)
    unrelated = 0
    assert pid > 0 and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 23
finally:
    os.close(ready_read)
    if ready_write >= 0:
        os.close(ready_write)
    # wait_all clears confirmed terminal children, including those reaped
    # before a later error. Never signal those stale PID values.
    for pid in [p for p in slots if p > 0] + ([unrelated] if unrelated else []):
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        try:
            os.waitpid(pid, 0)
        except ChildProcessError:
            pass
    for word in words:
        assert free(word) == 0
