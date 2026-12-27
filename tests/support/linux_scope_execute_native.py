"""Native test of the private, unexposed complete-scope composition.

The callback and output pointer are trusted by this harness; this does not
establish that the compiler can safely provide either one to user programs.
"""
import ctypes
import errno
import mmap
import os
import signal
import sys

signal.signal(signal.SIGCHLD, signal.SIG_DFL)
buffers = []
def address(text):
    code = bytes.fromhex(text)
    buf = mmap.mmap(-1, len(code), prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    buf.write(code)
    buffers.append(buf)
    return ctypes.addressof(ctypes.c_char.from_buffer(buf))

execute = ctypes.CFUNCTYPE(ctypes.c_longlong, *([ctypes.c_longlong] * 4))(address(sys.argv[1]))
worker = address('f0ff0731c0c3')  # lock inc dword [rdi]; return 0
abnormal = address('b801000000c3') # return 1; worker exits abnormally
result = ctypes.c_longlong(-999)
output = ctypes.addressof(result)

def call(initial, count, callback=worker):
    result.value = -999
    status = execute(initial, count, callback, output)
    return status, result.value

assert call(0xffffffff, 0) == (0, 0xffffffff)
assert call(7, 4) == (0, 11)
assert call(0, 16) == (0, 16)
assert call(0x100000000, 1) == (-errno.EINVAL, -999)
assert call(-1, 1) == (-errno.EINVAL, -999)
assert call(0, -1) == (-errno.EINVAL, -999)
assert call(0, 65) == (-errno.EINVAL, -999)
assert call(0, 1, 0) == (-errno.EINVAL, -999)
assert execute(0, 1, worker, 0) == -errno.EINVAL
assert execute(0, 1, worker, output + 1) == -errno.EINVAL
assert call(0, 2, abnormal) == (-errno.EIO, -999)

# Exact joins must not consume an unrelated, already-exited child.
other = os.fork()
if other == 0:
    os._exit(37)
assert call(0, 2) == (0, 2)
found, status = os.waitpid(other, 0)
assert found == other and os.WIFEXITED(status) and os.WEXITSTATUS(status) == 37

old = signal.signal(signal.SIGCHLD, signal.SIG_IGN)
try:
    assert call(0, 2) == (-errno.EINVAL, -999)
finally:
    signal.signal(signal.SIGCHLD, old)
