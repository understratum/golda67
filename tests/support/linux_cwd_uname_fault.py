"""Inject one substituted result into each selected process-context syscall.

Test-only ptrace harness for the process-context wrappers. The first
watched call (getcwd/uname) is skipped and its result is replaced:

* default (no `--inject`, or `--inject eintr`): returns -EINTR with no
  write, checking the declared retry policy (both queries retry);
* `--inject poke:<hex>:<rax>`: writes the hex-decoded bytes into the
  syscall output buffer (the wrapper's private staging buffer, reached
  through the rdi register the kernel would use) and returns `<rax>`
  as the syscall result - this substitutes a partial/erroneous/malformed
  kernel outcome without executing the kernel call.

With `--count-only` nothing is injected: the report only counts the
syscalls that actually reached the kernel, which proves that locally
rejected buffers never issue one.

Proof boundaries of ptrace injection: it demonstrates how the WRAPPER
behaves given a substituted syscall result (bytes + count/errno), i.e.
staging, validation and untouched-buffer guarantees on error paths. It
does not demonstrate that the Linux kernel ever produces such results -
real kernel semantics are covered separately by the roundtrip tests and
by the capability-gated namespace/chroot test. Conversely, the injection
does not depend on kernel policy (seccomp/userns) because it never
executes the syscall at all.

The caller supplies report and program paths; stdin/stdout/stderr are
inherited. No production dependency.
"""
import ctypes
import errno
import json
import os
import signal
import sys


class Registers(ctypes.Structure):
    _fields_ = [(name, ctypes.c_ulonglong) for name in (
        'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi '
        'orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs').split()]


libc = ctypes.CDLL(None, use_errno=True)
# Declare the full64-bit signature: without argtypes ctypes would pass
# the POKE data as a32-bit c_int and truncate marker words.
libc.ptrace.argtypes = [
    ctypes.c_ulong, ctypes.c_ulong, ctypes.c_void_p, ctypes.c_void_p]
libc.ptrace.restype = ctypes.c_long


def ptrace(request, pid, data=0):
    result = libc.ptrace(request, pid, None, data)
    if result == -1:
        raise OSError(ctypes.get_errno(), 'ptrace')
    return result


def poke_bytes(pid, addr, data):
    """Write *data* at *addr* through POKEDATA, splicing whole words so
    that unaligned stack buffers keep their surrounding bytes."""
    end = addr + len(data)
    cur = addr & ~7
    while cur < end:
        ctypes.set_errno(0)
        word = libc.ptrace(2, pid, ctypes.c_void_p(cur), None)  # PEEKDATA
        if word == -1 and ctypes.get_errno() != 0:
            raise OSError(ctypes.get_errno(), 'peek')
        buf = bytearray((word & 0xffffffffffffffff).to_bytes(8, 'little'))
        lo, hi = max(addr, cur), min(end, cur + 8)
        buf[lo - cur:hi - cur] = data[lo - addr:hi - addr]
        new_word = int.from_bytes(bytes(buf), 'little')
        if libc.ptrace(5, pid, ctypes.c_void_p(cur), new_word) == -1:  # POKEDATA
            raise OSError(ctypes.get_errno(), 'poke')
        cur += 8


def parse_inject(spec):
    """None/'eintr' -> ('eintr', None, None);
    'poke:<hex>:<rax>' -> ('poke', bytes, int)."""
    if spec is None or spec == 'eintr':
        return 'eintr', None, None
    if spec.startswith('poke:'):
        hexpart, raxpart = spec[len('poke:'):].rsplit(':', 1)
        return 'poke', bytes.fromhex(hexpart), int(raxpart, 0)
    raise SystemExit(f'unknown --inject spec: {spec!r}')


args = sys.argv[1:]
count_only = '--count-only' in args
args = [a for a in args if a != '--count-only']
inject_spec = None
if '--inject' in args:
    idx = args.index('--inject')
    inject_spec = args[idx + 1]
    del args[idx:idx + 2]
report, executable = args
inject_mode, poke_data, poke_rax = parse_inject(inject_spec)
pid = os.fork()
if pid == 0:
    ptrace(0, 0)  # TRACEME
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

# Golda's standalone executable has no libc startup. Start recording only
# after successful execve; ignore the tracing setup's Python syscalls.
counts = {'getcwd': 0, 'uname': 0}
injected = {name: 0 for name in counts}
by_number = {79: 'getcwd', 63: 'uname'}
active, entering, syscall, inject = False, True, -1, False
inject_target = 0
observed = {'getcwd': [], 'uname': []}
try:
    _, status = os.waitpid(pid, 0)
    if not os.WIFSTOPPED(status):
        raise RuntimeError('child failed to enter tracing stop')
    ptrace(0x4200, pid, 0x1 | 0x100000)  # TRACESYSGOOD | EXITKILL
    ptrace(24, pid)  # SYSCALL
    while True:
        _, status = os.waitpid(pid, 0)
        if os.WIFEXITED(status) or os.WIFSIGNALED(status):
            break
        stopped = os.WSTOPSIG(status)
        if stopped == signal.SIGTRAP | 0x80:
            regs = Registers()
            ptrace(12, pid, ctypes.byref(regs))  # GETREGS
            if entering:
                syscall = regs.orig_rax
                inject = False
                name = by_number.get(syscall) if active else None
                if name is not None:
                    observed[name].append([regs.rdi, regs.rsi])
                    counts[name] += 1
                    if not count_only and injected[name] == 0:
                        inject = True
                        injected[name] += 1
                        inject_target = regs.rdi
                        regs.orig_rax = 0xffffffffffffffff
                        ptrace(13, pid, ctypes.byref(regs))  # SETREGS
            else:
                if syscall == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
                if inject:
                    if inject_mode == 'poke':
                        poke_bytes(pid, inject_target, poke_data)
                        regs.rax = poke_rax & 0xffffffffffffffff
                    else:
                        regs.rax = (-errno.EINTR) & 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if stopped == signal.SIGTRAP else stopped)
    code = os.waitstatus_to_exitcode(status)
    # Syscall ABI register checks: getcwd(buf, capacity) and uname(buf) —
    # both take the caller buffer in rdi and the capacity in rsi. The local
    # policy keeps capacity in [2, PATH_MAX] for getcwd and >= 390 for
    # uname, so those bounds are what the kernel observes.
    assert all(r[0] > 0 for r in observed['getcwd'])
    assert all(2 <= r[1] <= 4096 for r in observed['getcwd'])
    assert all(r[0] > 0 for r in observed['uname'])
    assert all(r[1] >= 390 for r in observed['uname'])
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({
            'calls': counts,
            'injected': injected,
            'inject': {
                'mode': inject_mode,
                'bytes': len(poke_data) if poke_data is not None else 0,
                'rax': poke_rax,
            },
            'exit': code,
        }, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
