"""Four real forked workers exercise a one-word futex mutex in a private scope.

This uses test-only machine code. It is not a verified Golda worker and does
not make the private complete-scope helper a public API.
"""
import ctypes
import mmap
import signal
import struct
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
signal.signal(signal.SIGALRM, signal.SIG_DFL)
buffers = []
def address(code):
    if isinstance(code, str):
        code = bytes.fromhex(code)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    return ctypes.addressof(ctypes.c_char.from_buffer(buf))
def helper(text, argc):
    ptr = address(text)
    return ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * argc))(ptr), ptr

execute, load, store, cas, wait, wake = [helper(code, argc) for code, argc in
    zip(sys.argv[1:], [4, 1, 2, 3, 2, 2])]
code, labels, patches = bytearray(), {}, []
def emit(text):
    code.extend(bytes.fromhex(text))
def label(name):
    assert name not in labels
    labels[name] = len(code)
def branch(op, name):
    emit(op)
    patches.append((len(code), name))
    code.extend(b'\0' * 4)
def call(ptr):
    emit('48 b8')
    code.extend(struct.pack('<Q', ptr))
    emit('ff d0')

# r12=shared word, r13=200 iterations, rbx=observed value. Three
# callee-saved pushes maintain SysV alignment at the helper calls.
emit('53 41 54 41 55 49 89 fc 41 bd c8 00 00 00')
emit('bf 08 00 00 00 b8 25 00 00 00 0f 05')  # alarm(8)
label('retry')
emit('4c 89 e7'); call(load[1])
emit('48 85 c0'); branch('0f 88', 'fail')
emit('48 89 c3 f7 c3 00 00 00 80'); branch('0f 85', 'wait')
# CAS old -> old|0x80000000 acquires the lock. The low 31 bits are the count.
emit('4c 89 e7 48 89 de 89 da 81 ca 00 00 00 80'); call(cas[1])
emit('48 39 d8'); branch('0f 85', 'retry')
# Under the lock, publish count+1 while clearing the high lock bit.
emit('4c 89 e7 48 8d 73 01'); call(store[1])
emit('48 85 c0'); branch('0f 85', 'fail')
emit('4c 89 e7 be 01 00 00 00'); call(wake[1])
emit('48 85 c0'); branch('0f 88', 'fail')
emit('49 ff cd'); branch('0f 85', 'retry')
emit('31 c0'); branch('e9', 'finish')
label('wait')
emit('4c 89 e7 48 89 de'); call(wait[1])
emit('48 85 c0'); branch('0f 84', 'retry')
emit('48 83 f8 f5'); branch('0f 84', 'retry')  # -EAGAIN
emit('48 83 f8 fc'); branch('0f 84', 'retry')  # -EINTR
label('fail'); emit('b8 01 00 00 00')
label('finish'); emit('41 5d 41 5c 5b c3')
for at, target in patches:
    code[at:at + 4] = struct.pack('<i', labels[target] - at - 4)
worker = address(code)
result = ctypes.c_longlong(-1)
assert execute[0](0, 4, worker, ctypes.addressof(result)) == 0
assert result.value == 800, result.value
