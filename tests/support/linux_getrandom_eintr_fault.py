"""Inject one controlled fake result into a traced x86-64 child's getrandom.

Test-only; nothing here runs against production. Modes:

* default — the first getrandom call is skipped and returns -EINTR. This
  checks the declared policy (getrandom never restarts a blocking entropy
  wait), not kernel side effects or real signal delivery.
* `--poke-bytes=N --return-n=M` — the first getrandom call is skipped; the
  first N bytes of the child's buffer are overwritten with the known
  pattern b[i] = i + 1 via POKEDATA, and the call "returns" M. This gives
  a deterministic partial result (M < len) or an anomalous count (M > len)
  for the facade to publish or reject. The injection exercises the
  facade's handling only — it does not reproduce kernel signal delivery,
  short reads, or any real kernel write path.
* `--count-only` — nothing is injected: the report only counts the
  getrandom syscalls that actually reached the kernel, which proves that
  locally rejected arguments and empty requests never issue one.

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
libc.ptrace.restype = ctypes.c_long


def ptrace(request, pid, data=0):
    result = libc.ptrace(request, pid, None, data)
    if result == -1:
        raise OSError(ctypes.get_errno(), 'ptrace')
    return result


def poke(pid, addr, word):
    result = libc.ptrace(5, pid, ctypes.c_void_p(addr), ctypes.c_ulonglong(word))
    if result == -1:
        raise OSError(ctypes.get_errno(), 'ptrace POKEDATA')


args = sys.argv[1:]
count_only = '--count-only' in args
args = [a for a in args if a != '--count-only']
poke_bytes = None
return_n = None
rest = []
for arg in args:
    if arg.startswith('--poke-bytes='):
        poke_bytes = int(arg.split('=', 1)[1])
    elif arg.startswith('--return-n='):
        return_n = int(arg.split('=', 1)[1])
    else:
        rest.append(arg)
args = rest
if poke_bytes is not None and return_n is None:
    raise SystemExit('--poke-bytes requires --return-n')
if count_only and poke_bytes is not None:
    raise SystemExit('--count-only cannot be combined with an injection mode')
report, executable = args
pid = os.fork()
if pid == 0:
    ptrace(0, 0)  # TRACEME
    os.kill(os.getpid(), signal.SIGSTOP)
    os.execv(executable, [executable])

# Golda's standalone executable has no libc startup. Start recording only
# after successful execve; ignore the tracing setup's Python syscalls.
counts = {'getrandom': 0}
injected = {name: 0 for name in counts}
by_number = {318: 'getrandom'}
active, entering, syscall, inject = False, True, -1, False
fake_return = None
observed = {'getrandom': []}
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
                fake_return = None
                name = by_number.get(syscall) if active else None
                if name is not None:
                    observed[name].append([regs.rdi, regs.rsi, regs.rdx, regs.r10, regs.r8])
                    counts[name] += 1
                    if not count_only and injected[name] == 0:
                        inject = True
                        injected[name] += 1
                        if poke_bytes is not None:
                            # Write the known pattern b[i] = i + 1 into the
                            # first poke_bytes of the caller's buffer, one
                            # aligned qword at a time.
                            for offset in range(0, poke_bytes, 8):
                                word = int.from_bytes(
                                    bytes(offset + k + 1 for k in range(min(8, poke_bytes - offset))),
                                    'little')
                                poke(pid, regs.rdi + offset, word)
                        if return_n is not None:
                            # Fake the syscall result: a reduced/anomalous
                            # count, or a negative errno such as -22 to
                            # simulate a kernel without a flag.
                            fake_return = return_n
                        regs.orig_rax = 0xffffffffffffffff
                        ptrace(13, pid, ctypes.byref(regs))  # SETREGS
            else:
                if syscall == 59 and ctypes.c_longlong(regs.rax).value == 0:
                    active = True
                if inject:
                    if fake_return is not None:
                        regs.rax = fake_return & 0xffffffffffffffff
                    else:
                        regs.rax = (-errno.EINTR) & 0xffffffffffffffff
                    ptrace(13, pid, ctypes.byref(regs))
            entering = not entering
            ptrace(24, pid)
        else:
            ptrace(24, pid, 0 if stopped == signal.SIGTRAP else stopped)
    code = os.waitstatus_to_exitcode(status)
    # Syscall ABI register checks: getrandom(buf=rdi, count=rsi, flags=rdx).
    # The flag word stays inside the closed set {0,1,2,3,4,5}: combinations
    # with both RANDOM and INSECURE (6, 7) are rejected locally and never
    # appear here, while3 (NONBLOCK|RANDOM) and 5 (NONBLOCK|INSECURE) are
    # valid and must. Every observed call in these tests requests32 bytes
    # (the empty-slice case issues no syscall at all), and a non-empty
    # request always has a non-null buffer.
    assert all(r[2] in (0, 1, 2, 3, 4, 5) for r in observed['getrandom'])
    assert all(r[1] == 32 for r in observed['getrandom'])
    assert all(r[0] > 0 for r in observed['getrandom'])
    with open(report, 'w', encoding='utf-8') as output:
        json.dump({'calls': counts, 'injected': injected, 'exit': code}, output)
    sys.exit(code if code >= 0 else 128 - code)
finally:
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
