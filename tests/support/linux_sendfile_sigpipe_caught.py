"""Caught SIGPIPE whose handler returns: kernel-level sendfile contract.

Reproduces, in an isolated forked child, what a caught SIGPIPE handler
that returns produces for sendfile(2) into a pipe with no readers:

* the handler for signal 13 actually runs (marker file written), and
* the syscall then returns errno 32 EPIPE instead of terminating.

Only the forked child changes its signal disposition; the caller (the
test runner) never touches its own signals. The child performs the raw
syscall itself because Golda's static ET_EXEC image exposes no
disposition API — the wrapper-level caught contract is covered by the
ptrace `--suppress-signal` mode in linux_alloc_time_fault.py, which
leaves the tracee's disposition untouched as well.

Usage: linux_sendfile_sigpipe_caught.py <marker> <source-file>
Exit 0 = handler ran and EPIPE surfaced; anything else is a failure.
"""
import ctypes
import errno
import os
import signal
import sys

if len(sys.argv) != 3:
    raise SystemExit('usage: linux_sendfile_sigpipe_caught.py marker source')
marker_path, source_path = sys.argv[1], sys.argv[2]

libc = ctypes.CDLL(None, use_errno=True)
SYS_SENDFILE = 40

pid = os.fork()
if pid == 0:
    # Child-only disposition: the runner's own SIGPIPE state is unchanged.
    def handler(signum, frame):
        with open(marker_path, 'w', encoding='ascii') as marker:
            marker.write('caught-13')
        # Returning resumes the interrupted path; sendfile must surface
        # EPIPE rather than die.

    signal.signal(signal.SIGPIPE, handler)

    read_end, write_end = os.pipe()
    os.close(read_end)  # broken pipe: no readers remain
    src = os.open(source_path, os.O_RDONLY)
    offset = ctypes.c_int64(0)
    ctypes.set_errno(0)
    ret = libc.syscall(SYS_SENDFILE, write_end, src,
                        ctypes.byref(offset), ctypes.c_size_t(4))
    err = ctypes.get_errno()
    # The Python-level handler runs at the next bytecode boundary, before
    # the checks below.
    handler_ran = os.path.exists(marker_path)
    ok = ret == -1 and err == errno.EPIPE and handler_ran
    os._exit(0 if ok else 1)

_, status = os.waitpid(pid, 0)
if not os.WIFEXITED(status):
    print(f'child died unexpectedly: status={status}', file=sys.stderr)
    sys.exit(1)
if os.WEXITSTATUS(status) != 0:
    print('child reported: handler did not run with errno EPIPE '
          f'(status={status})', file=sys.stderr)
    sys.exit(1)
if not os.path.exists(marker_path):
    print('marker missing after successful child', file=sys.stderr)
    sys.exit(1)
print('caught handler ran; sendfile returned EPIPE')
