"""Run the private group starter with real concurrent futex-mutex workers.

The worker is a test-only SysV machine-code callback calling the emitted
word helpers. The compiler does not yet produce or verify such callbacks.
"""
import ctypes
import errno
import mmap
import os
import signal
import struct
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
signal.signal(signal.SIGALRM, signal.SIG_DFL)
buffers = []
def code_address(code):
    if isinstance(code, str):
        code = bytes.fromhex(code)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    return ctypes.addressof(ctypes.c_char.from_buffer(buf))
def helper(text, argc):
    address = code_address(text)
    fn = ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(address)
    return fn, address

new, free, load, store, cas, wait, wake, run_joined = [helper(code, argc) for code, argc in
    zip(sys.argv[1:], [1, 1, 1, 2, 3, 2, 2, 4])]
code = bytearray()
labels = {}
patches = []
def emit(hex_text):
    code.extend(bytes.fromhex(hex_text))
def label(name):
    assert name not in labels
    labels[name] = len(code)
def branch(op, target):
    emit(op)
    patches.append((len(code), target))
    code.extend(b'\0' * 4)
def call(address):
    emit('48 b8')
    code.extend(struct.pack('<Q', address))
    emit('ff d0')

# Save owner and loop counter in callee-saved registers; stack aligned at calls.
emit('41 54 41 55 41 56 49 89 fc 41 bd c8 00 00 00')
# Bounded test children even if a regression makes the mutex fail to progress.
emit('bf 08 00 00 00 b8 25 00 00 00 0f 05')  # alarm(8)
label('retry')
emit('4c 89 e7 31 f6 ba 01 00 00 00')
call(cas[1])
emit('48 85 c0'); branch('0f 84', 'acquired')
emit('48 83 f8 01'); branch('0f 85', 'fail')
emit('4c 89 e7 be 01 00 00 00')
call(wait[1])
emit('48 85 c0'); branch('0f 84', 'retry')
emit('48 83 f8 f5'); branch('0f 84', 'retry')  # -EAGAIN
emit('48 83 f8 fc'); branch('0f 84', 'retry')  # -EINTR
branch('e9', 'fail')
label('acquired')
emit('49 8d 7c 24 08')  # counter at offset 8, after reserved gate
call(load[1])
emit('48 85 c0'); branch('0f 88', 'fail')
emit('48 8d 70 01 49 8d 7c 24 08')
call(store[1])
emit('48 85 c0'); branch('0f 85', 'fail')
emit('4c 89 e7 31 f6')
call(store[1])
emit('48 85 c0'); branch('0f 85', 'fail')
emit('4c 89 e7 be 01 00 00 00')
call(wake[1])
emit('48 85 c0'); branch('0f 88', 'fail')
emit('49 ff cd'); branch('0f 85', 'retry')
emit('31 c0'); branch('e9', 'finish')
label('fail'); emit('b8 01 00 00 00')
label('finish'); emit('41 5e 41 5d 41 5c c3')
for at, target in patches:
    code[at:at + 4] = struct.pack('<i', labels[target] - at - 4)
worker = code_address(code)
owner = new[0](0)
assert owner > 0
slots = (ctypes.c_longlong * 4)()
try:
    assert run_joined[0](ctypes.addressof(slots), 4, worker, owner) == 0
    assert list(slots) == [0, 0, 0, 0]
    assert load[0](owner) == 0 and load[0](owner + 8) == 800
finally:
    for pid in slots:
        if pid <= 0:
            continue
        try:
            reaped, _ = os.waitpid(pid, os.WNOHANG)
            if not reaped:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
        except (ProcessLookupError, ChildProcessError):
            pass
    assert free[0](owner) == 0
